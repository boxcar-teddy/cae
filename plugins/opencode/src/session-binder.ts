/**
 * Choosing which OpenCode session CAE serves.
 *
 * The controller will not dispatch continuations unless the plugin registered
 * with a concrete `session_id` (cae-core `dispatch_continue`: "client has no
 * session id"), and the plugin runs server-side where it can see every session
 * in the project. Decision (2026-12-11, user): auto-bind to the project's
 * active session, else the most recently updated one, with an explicit
 * override and prominent logging; binding is lazy because the session may not
 * exist when the plugin loads.
 *
 * `pickCaeSession` is pure (testable); `toSummary` maps an SDK session object
 * defensively, since the generated client's exact field types are not stable
 * across SDK versions and we must not crash the plugin on an unexpected shape.
 */

/** Minimal session info the binder needs. */
export interface SessionSummary {
  id: string
  title?: string
  /** Epoch-ms of the last update, if the SDK exposed it. */
  updatedAt?: number
  /** Best-effort: does this session look currently busy/running? */
  busy: boolean
}

/**
 * Pick the session CAE should serve.
 *
 * 1. An explicit override (plugin config `sessionId`) is authoritative — it is
 *    returned even if not (yet) in the list, so a user-designated session is
 *    honored; the caller logs when it is not currently listed.
 * 2. Otherwise a busy session (the one doing the work); if several are busy,
 *    the most recently updated.
 * 3. Otherwise the most recently updated session.
 * 4. null when there are no sessions at all (bind later, when one appears).
 */
export function pickCaeSession(
  sessions: SessionSummary[],
  override?: string | null,
): string | null {
  if (override !== undefined && override !== null && override !== "") {
    return override
  }
  if (sessions.length === 0) return null
  const busy = sessions.filter((s) => s.busy)
  const pool = busy.length > 0 ? busy : sessions
  return newest(pool).id
}

function newest(sessions: SessionSummary[]): SessionSummary {
  let best = sessions[0] as SessionSummary
  for (const s of sessions) {
    if ((s.updatedAt ?? 0) > (best.updatedAt ?? 0)) best = s
  }
  return best
}

/**
 * Map one raw SDK session object to a SessionSummary, or null if it does not
 * look like a session. Defensive about `time` sub-fields: they are epoch-ms
 * numbers on the wire but the generated types vary, so every read is guarded.
 *
 * Busy heuristic: `time.busy` set and not superseded by a later `time.idle`
 * (a session that went idle after its last busy mark is not running). When
 * neither is present we cannot tell and report not-busy.
 */
export function toSummary(raw: unknown): SessionSummary | null {
  if (raw === null || typeof raw !== "object") return null
  const r = raw as Record<string, unknown>
  const id = typeof r["id"] === "string" ? (r["id"] as string) : undefined
  if (id === undefined || id === "") return null
  const title = typeof r["title"] === "string" ? (r["title"] as string) : undefined

  let updatedAt: number | undefined
  let busy = false
  const time = r["time"]
  if (time !== null && typeof time === "object") {
    const t = time as Record<string, unknown>
    if (typeof t["updated"] === "number") updatedAt = t["updated"] as number
    if (typeof t["busy"] === "number") {
      const idleAt = typeof t["idle"] === "number" ? (t["idle"] as number) : undefined
      busy = idleAt === undefined ? true : (t["busy"] as number) > idleAt
    }
  }
  return { id, title, updatedAt, busy }
}

/** Map a list of raw SDK session objects, dropping anything unrecognised. */
export function toSummaries(rawList: unknown): SessionSummary[] {
  if (!Array.isArray(rawList)) return []
  const out: SessionSummary[] = []
  for (const item of rawList) {
    const s = toSummary(item)
    if (s !== null) out.push(s)
  }
  return out
}