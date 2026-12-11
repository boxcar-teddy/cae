/**
 * In-client CAE commands (T-031): /cae-status, /cae-stop, /cae-halt.
 *
 * These are user control commands that route DIRECTLY to the controller —
 * never through the model. The controller restricts `ctl.*` commands to
 * connections with the Operator role, which `ctl.auth` grants with the
 * controller token; the plugin already holds that token (it reads
 * `.cae/controller.json` for its client connection), so each command opens a
 * short-lived operator connection (operator.ts), authenticates, issues the
 * single `ctl.*` request, and closes.
 *
 * Output is surfaced with `ctx.session.synthetic` — a control-only session
 * message that does NOT trigger model execution (verified against the
 * OpenCode plugin docs: synthetic messages never run prompt admission or the
 * model). Command output therefore never becomes model input.
 *
 * Command names are bare (OpenCode renders the leading `/`); invoked as
 * /cae-status, /cae-stop, /cae-halt.
 */
import { ctlRequest, type CtlTarget } from "./operator.ts"
import type { CtlAckResult, CtlHaltResult, CtlStatusResult } from "./protocol.ts"

// Structural mirrors of the OpenCode plugin API pieces these commands need,
// so this module stays runnable/testable outside the OpenCode runtime.

export interface CommandDefinitionLike {
  name: string
  description?: string
  execute(input: { sessionID: string; prompt?: unknown; delivery?: string }): Promise<void>
}

export interface CommandRegistrarLike {
  transform(
    callback: (editor: { add(definition: CommandDefinitionLike): void }) => void,
  ): Promise<{ dispose(): Promise<void> }>
}

export interface SyntheticSenderLike {
  synthetic(input: { sessionID: string; text: string }): Promise<unknown>
}

export interface CaeCommandDeps {
  /** `ctx.command` — command registration domain. */
  command: CommandRegistrarLike
  /** `ctx.session` — used only for `synthetic` (control-only output). */
  session: SyntheticSenderLike
  /** Fresh controller target from `.cae/controller.json`, or null. */
  getTarget(): CtlTarget | null
  log(msg: string): void
}

function errMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

// Timeouts: the controller's halt path waits up to cancel_timeout_ms (10s
// default) for the client cancel before responding, so halt gets a larger
// window than the read-only status/stop.
const TIMEOUT_STATUS_MS = 10_000
const TIMEOUT_STOP_MS = 10_000
const TIMEOUT_HALT_MS = 25_000

// --- result formatting (defensive: every field optional) -------------------

function formatStatus(result: unknown): string {
  const s = (result ?? {}) as CtlStatusResult
  const lines: string[] = ["CAE status"]
  lines.push(`State: ${s.state ?? "?"}${s.state_reason ? ` — ${s.state_reason}` : ""}`)
  if (typeof s.tasks_done === "number" && typeof s.tasks_total === "number") {
    lines.push(`Tasks: ${s.tasks_done}/${s.tasks_total} complete`)
  }
  if (typeof s.current_task === "string" && s.current_task !== "") {
    lines.push(`Current task: ${s.current_task}`)
  }
  if (typeof s.next_task === "string" && s.next_task !== "") {
    lines.push(`Next task: ${s.next_task}`)
  }
  if (typeof s.last_completed_task === "string" && s.last_completed_task !== "") {
    lines.push(`Last completed: ${s.last_completed_task}`)
  }
  lines.push(
    `Continuations: ${s.continuation_count ?? 0} | ` +
      `failures: ${s.failure_count ?? 0} | ` +
      `no-progress: ${s.no_progress_count ?? 0}`,
  )
  lines.push(
    s.client !== null && s.client !== undefined
      ? `Client: connected (${s.client.client_id ?? "?"})`
      : "Client: none connected",
  )
  const flags: string[] = []
  if (s.stop_requested === true) flags.push("stop requested")
  if (s.halt_requested === true) flags.push("halt requested")
  if (flags.length > 0) lines.push(`Flags: ${flags.join(", ")}`)
  if (Array.isArray(s.blockers) && s.blockers.length > 0) {
    const reasons = s.blockers
      .map((b) => (typeof b === "string" ? b : (b.reason ?? "")))
      .filter((r) => r !== "")
    if (reasons.length > 0) lines.push(`Blockers: ${reasons.join("; ")}`)
  }
  return lines.join("\n")
}

function formatAck(result: unknown): string {
  const r = (result ?? {}) as CtlAckResult
  return `CAE STOP acknowledged — state: ${r.state ?? "?"}; ${r.detail ?? ""}`
}

function formatHalt(result: unknown): string {
  const r = (result ?? {}) as CtlHaltResult
  const interrupted =
    r.interrupted === true ? "yes" : r.interrupted === false ? "no" : "n/a (nothing active or no client)"
  const ops =
    Array.isArray(r.active_operations) && r.active_operations.length > 0
      ? `; unconfirmed operations: ${r.active_operations.join(", ")}`
      : ""
  return `CAE HALT — state: ${r.state ?? "?"}; interrupted: ${interrupted}${ops}; ${r.detail ?? ""}`
}

// --- registration -----------------------------------------------------------

/**
 * Register /cae-status, /cae-stop and /cae-halt. Returns the registration
 * (dispose removes the commands; OpenCode also disposes registrations when
 * the plugin unloads).
 */
export async function registerCaeCommands(
  deps: CaeCommandDeps,
): Promise<{ dispose(): Promise<void> }> {
  const { command, session, getTarget, log } = deps

  /** Post control-only output into the session the command ran in. */
  async function show(sessionID: string, text: string): Promise<void> {
    try {
      await session.synthetic({ sessionID, text })
    } catch (err) {
      log(`could not post command output to session: ${errMessage(err)}`)
    }
  }

  async function runCtl(
    sessionID: string,
    method: "ctl.status" | "ctl.stop" | "ctl.halt",
    format: (result: unknown) => string,
    timeoutMs: number,
  ): Promise<void> {
    const target = getTarget()
    if (target === null) {
      await show(
        sessionID,
        "CAE: no controller is running for this project. Start one with `cae start`.",
      )
      return
    }
    try {
      const result = await ctlRequest(target, method, {}, timeoutMs)
      await show(sessionID, format(result))
    } catch (err) {
      const msg = errMessage(err)
      log(`${method} failed: ${msg}`)
      await show(sessionID, `CAE ${method.slice(4)} failed: ${msg}`)
    }
  }

  return command.transform((editor) => {
    editor.add({
      name: "cae-status",
      description: "Show CAE execution status (controller state, tasks, next task)",
      execute: async ({ sessionID }) => {
        await runCtl(sessionID, "ctl.status", formatStatus, TIMEOUT_STATUS_MS)
      },
    })
    editor.add({
      name: "cae-stop",
      description: "CAE STOP: finish the current turn, then stop dispatching new work",
      execute: async ({ sessionID }) => {
        await runCtl(sessionID, "ctl.stop", formatAck, TIMEOUT_STOP_MS)
      },
    })
    editor.add({
      name: "cae-halt",
      description: "CAE HALT: cancel active execution immediately and stop",
      execute: async ({ sessionID }) => {
        await runCtl(sessionID, "ctl.halt", formatHalt, TIMEOUT_HALT_MS)
      },
    })
  })
}