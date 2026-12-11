/**
 * CAE (Continuous Autonomous Execution) — OpenCode client plugin.
 *
 * The server part of the plugin: it runs inside the OpenCode server and
 * connects the session to the project's CAE controller (design: the
 * repository's docs/opencode-integration-notes.md and specification/).
 *
 * T-027 adds event forwarding and session identity:
 *  - binds exactly one OpenCode session (auto: active, else most recent;
 *    explicit override via plugin config `sessionId`), binding lazily because
 *    the session may not exist when the plugin loads, and re-binding (which
 *    re-registers with the controller) when it changes;
 *  - forwards OpenCode session events to the controller as CAE events,
 *    filtered to the bound session (session.idle, execution.*, permissions,
 *    model selection, curated activity);
 *  - reports the session's current state right after registering.
 *
 * T-028 adds continuation execution: `client.continue` directives submit the
 * controller's prompt into the bound session via `ctx.session.prompt`, behind
 * the duplicate-continuation guard (no double prompt, no interrupting a busy
 * session).
 *
 * T-029 adds cancellation: `client.cancel` directives interrupt active
 * execution via `ctx.session.interrupt`, with honest result reporting (if the
 * interrupt cannot be confirmed, the discrepancy is reported as an unconfirmed
 * operation rather than silently swallowed).
 *
 * Still absent (later tasks): model switching (T-030), /cae-* commands
 * (T-031).
 */
import { Plugin } from "@opencode/plugin"

import { PLUGIN_CAPABILITIES } from "./capabilities.ts"
import { ControllerClient } from "./controller-client.ts"
import { ContinuationGuard, rejectionReason } from "./continuation.ts"
import type { CancelResult } from "./protocol.ts"
import {
  eventSessionId,
  mapEvent,
  SUBSCRIBE_TYPES,
  type OpenCodeEventLike,
} from "./opencode-events.ts"
import { pickCaeSession, toSummaries, type SessionSummary } from "./session-binder.ts"
import { PLUGIN_VERSION } from "./version.ts"

/** Pull the session array out of whatever shape ctx.session.list returns. */
function extractList(result: unknown): unknown {
  if (Array.isArray(result)) return result
  if (result !== null && typeof result === "object") {
    const r = result as Record<string, unknown>
    for (const key of ["data", "sessions", "items"] as const) {
      if (Array.isArray(r[key])) return r[key]
    }
  }
  return []
}

/** Explicit session override from plugin config (opencode.json `plugins` options). */
function readOverride(options: Record<string, unknown>): string | null {
  const v = options["sessionId"]
  return typeof v === "string" && v !== "" ? v : null
}

function errMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

export default Plugin.define({
  id: "cae",
  async setup(ctx) {
    const projectDir = ctx.location.project.canonical
    const log = (msg: string) => console.log(`[cae] ${msg}`)
    log(
      `plugin v${PLUGIN_VERSION} loaded (OpenCode ${ctx.app.version}) for ${projectDir}`,
    )

    // --- plugin state -------------------------------------------------------
    let boundSessionId: string | undefined
    let boundSessionTitle: string | undefined
    let pendingApprovals = 0
    let sessions: SessionSummary[] = []
    let binding = false // guards against concurrent re-bind attempts
    const overrideSession = readOverride(ctx.options as Record<string, unknown>)
    const guard = new ContinuationGuard()

    // --- controller client --------------------------------------------------
    const client = new ControllerClient({
      projectDir,
      clientId: "opencode",
      clientVersion: ctx.app.version,
      pluginVersion: PLUGIN_VERSION,
      capabilities: PLUGIN_CAPABILITIES,
      onRegistered: (result) => {
        log(
          `connected to controller v${result.controller_version}` +
            (result.notes.length > 0 ? ` — ${result.notes.join("; ")}` : ""),
        )
        reportSessionState()
      },
      onDisconnected: (reason) => log(`controller connection lost: ${reason}`),
    })

    // --- session binding ----------------------------------------------------
    async function refreshSessions(): Promise<void> {
      try {
        const list = await ctx.session.list({ directory: projectDir })
        sessions = toSummaries(extractList(list))
      } catch (err) {
        log(`session list failed: ${err instanceof Error ? err.message : String(err)}`)
      }
    }

    async function tryBind(): Promise<void> {
      const picked = pickCaeSession(sessions, overrideSession)
      if (picked === null || picked === boundSessionId) return
      boundSessionId = picked
      const summary = sessions.find((s) => s.id === picked)
      boundSessionTitle = summary?.title
      if (overrideSession !== null && !sessions.some((s) => s.id === overrideSession)) {
        log(
          `warning: configured session ${overrideSession} is not in the current ` +
            "project session list; binding to it anyway (it may appear later)",
        )
      }
      log(
        `bound CAE to session ${picked}` +
          (boundSessionTitle !== undefined ? ` ("${boundSessionTitle}")` : "") +
          (summary !== undefined && !summary.busy ? " [idle]" : " [busy]"),
      )
      // Seed the continuation guard with the session's current busy state so a
      // continuation is never submitted into a session that is already working.
      guard.seedBusy(summary?.busy === true)
      await client.rebindSession(picked, boundSessionTitle)
    }

    /**
     * Re-evaluate the binding, at most one at a time. Only meaningful while
     * unbound: once a session is bound CAE stays on it (the config override is
     * the explicit way to move to another session), so this is never called
     * per-turn and never yanks CAE onto a different session mid-run.
     */
    async function rebindIfNeeded(): Promise<void> {
      if (binding || boundSessionId !== undefined) return
      binding = true
      try {
        await refreshSessions()
        await tryBind()
      } finally {
        binding = false
      }
    }

    /** Report the bound session's current state once we are registered. */
    function reportSessionState(): void {
      if (boundSessionId === undefined) return
      const summary = sessions.find((s) => s.id === boundSessionId)
      // Busy → execution_started; otherwise session_idle (the controller's
      // own register-time evaluate dedupes, so this is a safe baseline). Note:
      // this is a report to the controller only — it does NOT feed the guard,
      // because `sessions` is a bind-time snapshot and this runs on every
      // reconnect; the guard is driven by bind-time seeding + the live stream.
      if (summary?.busy === true) client.sendEvent({ kind: "execution_started" })
      else client.sendEvent({ kind: "session_idle" })
    }

    // --- event forwarding ---------------------------------------------------
    const abort = new AbortController()

    function handleEvent(ev: OpenCodeEventLike): void {
      const type = ev.type
      const sid = eventSessionId(ev)

      // Lazy binding: while unbound, a session appearing or starting work is
      // the signal to (re)evaluate. Once bound we stay bound — no per-turn
      // re-listing, no mid-run session switching.
      if (
        boundSessionId === undefined &&
        (type === "session.created" || type === "session.execution.started")
      ) {
        void rebindIfNeeded().catch((err) =>
          log(`re-bind failed: ${err instanceof Error ? err.message : String(err)}`),
        )
      }

      // Forwarding applies only to the bound session.
      if (boundSessionId === undefined) return
      if (sid === undefined || sid !== boundSessionId) return

      // Track the pending-approval count (OpenCode permission events carry no
      // count); update before mapping so the reported number is current.
      if (type === "permission.asked") pendingApprovals += 1
      else if (type === "permission.replied") {
        pendingApprovals = Math.max(0, pendingApprovals - 1)
      }

      const mapped = mapEvent(ev, boundSessionId, pendingApprovals)
      if (mapped !== null) {
        // Drive the continuation guard from the live stream (execution starts
        // clear a pending submit; terminal events end the turn; idle clears
        // busy). Other kinds are ignored by the guard.
        guard.onEvent(mapped.kind)
        client.sendEvent(mapped)
      }
    }

    function startEventLoop(): void {
      const stream = ctx.event.subscribe({
        types: SUBSCRIBE_TYPES,
        signal: abort.signal,
      })
      void (async () => {
        try {
          for await (const ev of stream) {
            handleEvent(ev as OpenCodeEventLike)
          }
        } catch (err) {
          if (!abort.signal.aborted) {
            log(`event subscription ended: ${err instanceof Error ? err.message : String(err)}`)
          }
        }
      })()
    }

    // --- continuation execution (T-028) -------------------------------------
    // The controller sends `client.continue` with the full prompt text it
    // built (build_continuation_prompt); we submit it into the bound session
    // via ctx.session.prompt, behind the duplicate-continuation guard. The
    // client's dispatch loop has already rejected directives targeting any
    // other session (STATE_CONFLICT), so params.session_id is the bound one.
    client.setDirectiveHandlers({
      "client.continue": async (params) => {
        if (boundSessionId === undefined) {
          return { accepted: false, detail: "no session bound yet" }
        }
        const decision = guard.tryBegin(Date.now())
        if (!decision.ok) {
          const reason = rejectionReason(decision.rejection ?? "already-in-flight")
          log(`continuation rejected: ${reason}`)
          return { accepted: false, detail: reason }
        }
        try {
          await ctx.session.prompt({ sessionID: boundSessionId, text: params.prompt })
          log(
            `continuation submitted (task ${params.task ?? "?"}, attempt ${params.attempt})`,
          )
          return { accepted: true }
        } catch (err) {
          // Submission failed: clear the in-flight mark so a retry is allowed.
          guard.markFailed()
          const msg = err instanceof Error ? err.message : String(err)
          log(`continuation failed to submit: ${msg}`)
          return { accepted: false, detail: msg }
        }
      },
      "client.cancel": async (params) => {
        if (boundSessionId === undefined) {
          return {
            interrupted: false,
            active_operations: [],
            note: "no session bound; nothing to cancel",
          }
        }
        log(`cancellation requested (reason: ${params.reason})`)
        // OpenCode semantics (verified): interrupt stops the session's active
        // execution; interrupted=false means nothing was running. `resume` is
        // deliberately not set — a CAE halt must not resume afterwards.
        // Limitation: the plugin context does not expose the session inbox,
        // so a message submitted but not yet started cannot be cancelled
        // explicitly; if the guard tracks active work while OpenCode reports
        // nothing running, that discrepancy is reported as an unconfirmed
        // operation instead of being silently swallowed.
        try {
          const res = await ctx.session.interrupt({ sessionID: boundSessionId })
          const interrupted = res.interrupted === true
          if (interrupted) {
            // Safety net for the guard; the execution.interrupted and idle
            // events that follow will re-sync it anyway.
            guard.onEvent("execution_interrupted")
          }
          const result: CancelResult = { interrupted, active_operations: [] }
          if (!interrupted && (guard.isBusy || guard.isInFlight)) {
            result.active_operations = ["session work (interrupt reported nothing running)"]
            result.note =
              "OpenCode reported nothing was running, but the plugin was tracking " +
              "active work; a submitted continuation may not have started yet"
          } else if (!interrupted) {
            result.note = "nothing was running"
          }
          log(
            `cancellation result: interrupted=${interrupted}` +
              (result.active_operations.length > 0
                ? `, unconfirmed: ${result.active_operations.join(", ")}`
                : "") +
              (result.note !== undefined ? ` (${result.note})` : ""),
          )
          return result
        } catch (err) {
          const msg = errMessage(err)
          log(`cancellation failed: ${msg}`)
          return {
            interrupted: false,
            active_operations:
              guard.isBusy || guard.isInFlight ? ["session execution (interrupt failed)"] : [],
            note: `interrupt failed: ${msg}`,
          }
        }
      },
    })

    // --- kick off -----------------------------------------------------------
    // Bind before starting the client so the first registration already
    // carries the session id (rebindSession before connect just stores it).
    await refreshSessions()
    await tryBind()
    client.start()
    startEventLoop()

    return () => {
      abort.abort()
      client.stop()
      log(`plugin v${PLUGIN_VERSION} unloaded`)
    }
  },
})