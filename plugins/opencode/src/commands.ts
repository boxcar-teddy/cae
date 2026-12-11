/**
 * User control commands run without the model. Results use session forms,
 * not synthetic messages, which would be admitted as input on a future turn.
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

export interface ResultFormInput {
  sessionID: string
  title: string
  fields: [{ key: string; type: "boolean"; title: string; description: string; default: boolean }]
}

export interface ResultFormSenderLike {
  form: { create(input: ResultFormInput): Promise<unknown> }
}

export interface CaeCommandDeps {
  /** `ctx.command` — command registration domain. */
  command: CommandRegistrarLike
  /** `ctx.session` — used to display a result form in the invoking session. */
  session: ResultFormSenderLike
  /** Fresh controller target from `.cae/controller.json`, or null. */
  getTarget(): CtlTarget | null
  runCli(args: string[]): Promise<string>
  prepareStart(sessionID: string): Promise<void>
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
 * Register the CAE slash commands. Returns the registration
 * (dispose removes the commands; OpenCode also disposes registrations when
 * the plugin unloads).
 */
export async function registerCaeCommands(
  deps: CaeCommandDeps,
): Promise<{ dispose(): Promise<void> }> {
  const { command, session, getTarget, runCli, prepareStart, log } = deps
  let starting = false

  async function show(sessionID: string, text: string): Promise<void> {
    try {
      await session.form.create({
        sessionID,
        title: "CAE command result",
        fields: [{ key: "ack", type: "boolean", title: "Dismiss", description: text, default: true }],
      })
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
      await runCliCommand(sessionID, [method.slice(4)])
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

  async function runCliCommand(sessionID: string, args: string[]): Promise<void> {
    try {
      await show(sessionID, await runCli(args))
    } catch (err) {
      const msg = errMessage(err)
      log(`cae ${args[0]} failed: ${msg}`)
      await show(sessionID, `CAE ${args[0]} failed: ${msg}`)
    }
  }

  function argumentText(prompt: unknown): string {
    if (prompt === null || typeof prompt !== "object") return ""
    const text = (prompt as { text?: unknown }).text
    return typeof text === "string" ? text.trim() : ""
  }

  return command.transform((editor) => {
    editor.add({
      name: "cae-init",
      description: "Initialize CAE for this project",
      execute: async ({ sessionID }) => runCliCommand(sessionID, ["init"]),
    })
    editor.add({
      name: "cae-start",
      description: "Start CAE in this session",
      execute: async ({ sessionID }) => {
        if (starting) {
          await show(sessionID, "CAE start is already in progress.")
          return
        }
        starting = true
        try {
          await prepareStart(sessionID)
          await runCliCommand(sessionID, ["start"])
        } catch (err) {
          const msg = errMessage(err)
          log(`cae start failed: ${msg}`)
          await show(sessionID, `CAE start failed: ${msg}`)
        } finally {
          starting = false
        }
      },
    })
    for (const [name, description] of [
      ["models", "List CAE models"],
      ["cancel-switch", "Cancel a pending CAE model switch"],
      ["clients", "List CAE clients"],
      ["doctor", "Diagnose CAE"],
    ] as const) {
      editor.add({
        name: `cae-${name}`,
        description,
        execute: async ({ sessionID }) => runCliCommand(sessionID, [name]),
      })
    }
    editor.add({
      name: "cae-switch",
      description: "Queue a model switch: /cae-switch <alias>",
      execute: async ({ sessionID, prompt }) => {
        const alias = argumentText(prompt)
        if (alias === "" || /\s/.test(alias) || alias.startsWith("-")) {
          await show(sessionID, "Usage: /cae-switch <alias>")
          return
        }
        await runCliCommand(sessionID, ["switch", alias])
      },
    })
    editor.add({
      name: "cae-logs",
      description: "Show CAE events: /cae-logs [--limit N] [--after-seq N]",
      execute: async ({ sessionID, prompt }) => {
        const text = argumentText(prompt)
        const args = text === "" ? [] : text.split(/\s+/)
        if (args.length % 2 !== 0 || args.some((arg, i) =>
          i % 2 === 0 ? !["--limit", "--after-seq"].includes(arg) : !/^\d+$/.test(arg),
        )) {
          await show(sessionID, "Usage: /cae-logs [--limit N] [--after-seq N]")
          return
        }
        await runCliCommand(sessionID, ["logs", ...args])
      },
    })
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