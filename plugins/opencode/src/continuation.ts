/**
 * The duplicate-continuation guard (T-028).
 *
 * The controller already avoids re-dispatching while `continuation_in_flight`
 * is set, but the plugin is the last line of defence before it submits a prompt
 * into a live OpenCode session. Two hazards it prevents:
 *
 *  1. **Double prompt** — a second `client.continue` arriving while one is
 *     already submitted but `execution.started` has not been observed yet
 *     (reconnect races, controller re-dispatch after a watchdog failure).
 *  2. **Interrupting the user** — a continuation landing while the session is
 *     actively executing (the controller dispatched on a stale idle, e.g. after
 *     a reconnect reset its busy flag). Prompting a busy session would queue a
 *     CAE turn on top of whatever the user is doing.
 *
 * State is driven by the bound session's CAE events (fed via `onEvent`) plus a
 * bind-time busy seed. `tryBegin` performs the check-and-mark in one
 * synchronous step so two directives cannot both pass before either marks.
 *
 * A pending continuation that never sees `execution.started` is expired after
 * `pendingTimeoutMs` — a safety net so one lost event cannot wedge CAE forever.
 * The default (45s) sits above the controller's 30s directive-timeout watchdog,
 * so a truly-lost turn is failed controller-side before the plugin stops
 * blocking a retry. Real `execution.started` normally arrives in <2s, which
 * clears pending immediately.
 */

export type ContinueRejection = "already-in-flight" | "session-busy"

export interface ContinueCheck {
  ok: boolean
  rejection?: ContinueRejection
}

/** CAE event kinds that change the guard's state. */
type GuardEventKind =
  | "execution_started"
  | "execution_succeeded"
  | "execution_failed"
  | "execution_interrupted"
  | "session_idle"

const DEFAULT_PENDING_TIMEOUT_MS = 45_000

export class ContinuationGuard {
  private busy = false
  private pending = false
  private pendingAt = 0
  private readonly pendingTimeoutMs: number

  constructor(pendingTimeoutMs: number = DEFAULT_PENDING_TIMEOUT_MS) {
    this.pendingTimeoutMs = pendingTimeoutMs
  }

  /** Seed busy state at bind time (from the session-list snapshot). */
  seedBusy(busy: boolean): void {
    this.busy = busy
    this.pending = false
  }

  /**
   * Feed a bound-session CAE event. `execution_started` confirms the turn and
   * clears pending; terminal events end the turn; `session_idle` clears busy
   * but deliberately keeps pending (a submitted prompt can be in flight while
   * the session is momentarily idle, and we must not re-prompt then).
   */
  onEvent(kind: string): void {
    switch (kind as GuardEventKind) {
      case "execution_started":
        this.busy = true
        this.pending = false
        break
      case "execution_succeeded":
      case "execution_failed":
      case "execution_interrupted":
        this.busy = false
        this.pending = false
        break
      case "session_idle":
        this.busy = false
        break
      default:
        break
    }
  }

  /**
   * Check-and-mark atomically (synchronous, so concurrent directives cannot
   * both pass). Returns the decision; on `ok` the continuation is marked
   * in-flight until `execution_started` / a terminal event / the timeout.
   */
  tryBegin(now: number): ContinueCheck {
    const decision = this.check(now)
    if (decision.ok) this.markSubmitted(now)
    return decision
  }

  /** Whether a new continuation may be submitted right now. */
  check(now: number): ContinueCheck {
    if (this.pending && now - this.pendingAt > this.pendingTimeoutMs) {
      this.pending = false // expired: the start event was lost; allow a retry
    }
    if (this.pending) return { ok: false, rejection: "already-in-flight" }
    if (this.busy) return { ok: false, rejection: "session-busy" }
    return { ok: true }
  }

  /** Record that a continuation prompt was submitted (awaiting start). */
  markSubmitted(now: number): void {
    this.pending = true
    this.pendingAt = now
  }

  /** Record that submission failed (clears the in-flight mark). */
  markFailed(): void {
    this.pending = false
  }

  get isBusy(): boolean {
    return this.busy
  }

  get isInFlight(): boolean {
    return this.pending
  }
}

/** Human-readable reason for a rejection (for logs and the directive detail). */
export function rejectionReason(rejection: ContinueRejection): string {
  return rejection === "already-in-flight"
    ? "a continuation is already in flight"
    : "the session is busy"
}