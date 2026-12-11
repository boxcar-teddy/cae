/**
 * Mapping from OpenCode server bus events to CAE `ClientEvent`s.
 *
 * Deliberately free of any `@opencode/*` import so it stays a pure, unit
 * -testable function over plain data (the OpenCode event envelope is
 * `{ id, created, metadata?, type, durable?, location?, data }`; we read
 * only `type` and `data`). Event type strings and `data` shapes were verified
 * against `@opencode/schema` 2.5.1 (session-event / session-status-event /
 * permission) and docs/opencode-integration-notes.md.
 *
 * T-027 forwards: session.idle, session.execution.{started,succeeded,failed,
 * interrupted}, session.model.selected, permission.{asked,replied}, and a
 * curated set of activity signals (step/tool lifecycle). High-frequency
 * per-token events (text/reasoning/step deltas, tool input deltas) are
 * intentionally NOT subscribed — they would flood the controller without
 * adding stall-detection value.
 */
import type { ClientEvent } from "./protocol.ts"

/** Loose envelope for an OpenCode bus event (only the fields we use). */
export interface OpenCodeEventLike {
  readonly type: string
  readonly data?: unknown
  readonly created?: number
}

/**
 * Event types the plugin subscribes to. `session.created` is included for
 * lazy session binding (it maps to no CAE event — index.ts handles it); the
 * rest map to CAE events. Exact strings verified against @opencode/schema.
 */
export const SUBSCRIBE_TYPES = [
  "session.created",
  "session.idle",
  "session.execution.started",
  "session.execution.succeeded",
  "session.execution.failed",
  "session.execution.interrupted",
  "session.model.selected",
  "permission.asked",
  "permission.replied",
  "session.step.started",
  "session.step.ended",
  "session.tool.called",
  "session.tool.success",
  "session.tool.failed",
] as const

/** `data` as a record, defensively (never throws, never null). */
function dataOf(ev: OpenCodeEventLike): Record<string, unknown> {
  return ev.data !== null && typeof ev.data === "object"
    ? (ev.data as Record<string, unknown>)
    : {}
}

/** The session an event belongs to, if it names one. */
export function eventSessionId(ev: OpenCodeEventLike): string | undefined {
  const sid = dataOf(ev)["sessionID"]
  return typeof sid === "string" ? sid : undefined
}

/**
 * Map an OpenCode event to a CAE ClientEvent, or null to ignore it.
 *
 * `sessionId` is the session this plugin is bound to: events for any other
 * session (or naming none) are ignored, so a multi-session server never leaks
 * one session's activity into another's CAE run. `pendingApprovals` is the
 * caller's current pending-approval count for the bound session (the OpenCode
 * permission events do not carry a count, so the caller tracks it).
 */
export function mapEvent(
  ev: OpenCodeEventLike,
  sessionId: string,
  pendingApprovals: number,
): ClientEvent | null {
  const sid = eventSessionId(ev)
  if (sid === undefined || sid !== sessionId) return null

  switch (ev.type) {
    case "session.idle":
      return { kind: "session_idle" }
    case "session.execution.started":
      return { kind: "execution_started" }
    case "session.execution.succeeded":
      return { kind: "execution_succeeded" }
    case "session.execution.failed": {
      const err = dataOf(ev)["error"]
      const message =
        err !== null && typeof err === "object" && typeof (err as Record<string, unknown>)["message"] === "string"
          ? ((err as Record<string, unknown>)["message"] as string)
          : undefined
      return { kind: "execution_failed", error: message ?? null }
    }
    case "session.execution.interrupted":
      return { kind: "execution_interrupted" }
    case "session.model.selected": {
      const model = dataOf(ev)["model"]
      if (model !== null && typeof model === "object") {
        const m = model as Record<string, unknown>
        if (typeof m["providerID"] === "string" && typeof m["id"] === "string") {
          return { kind: "model_selected", provider_id: m["providerID"], model_id: m["id"] }
        }
      }
      return null
    }
    case "permission.asked":
      return { kind: "permission_asked", pending: pendingApprovals }
    case "permission.replied":
      return { kind: "permission_resolved", pending: pendingApprovals }
    case "session.step.started":
    case "session.step.ended":
    case "session.tool.called":
    case "session.tool.success":
    case "session.tool.failed":
      return { kind: "session_activity" }
    default:
      // session.created and anything unmapped: no CAE event.
      return null
  }
}