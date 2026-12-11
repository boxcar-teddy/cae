/**
 * T-032: OpenCode event mapping unit tests — the pure mapper that turns
 * OpenCode bus events into CAE client events (message handling).
 */
import test from "node:test"
import assert from "node:assert"

import {
  eventSessionId,
  mapEvent,
  SUBSCRIBE_TYPES,
  type OpenCodeEventLike,
} from "../src/opencode-events.ts"

const ev = (type: string, data?: unknown): OpenCodeEventLike => ({ type, data })

test("eventSessionId reads data.sessionID defensively", () => {
  assert.equal(eventSessionId(ev("session.idle", { sessionID: "s1" })), "s1")
  assert.equal(eventSessionId(ev("session.idle", { sessionID: 42 })), undefined)
  assert.equal(eventSessionId(ev("session.idle")), undefined)
  assert.equal(eventSessionId(ev("session.idle", null)), undefined)
})

test("session.idle maps to session_idle for the bound session", () => {
  assert.deepEqual(mapEvent(ev("session.idle", { sessionID: "s1" }), "s1", 0), {
    kind: "session_idle",
  })
})

test("events for other sessions (or none) are ignored — no cross-session leakage", () => {
  assert.equal(mapEvent(ev("session.idle", { sessionID: "s2" }), "s1", 0), null)
  assert.equal(mapEvent(ev("session.idle"), "s1", 0), null)
})

test("execution lifecycle events map 1:1", () => {
  assert.deepEqual(mapEvent(ev("session.execution.started", { sessionID: "s1" }), "s1", 0), {
    kind: "execution_started",
  })
  assert.deepEqual(mapEvent(ev("session.execution.succeeded", { sessionID: "s1" }), "s1", 0), {
    kind: "execution_succeeded",
  })
  assert.deepEqual(
    mapEvent(ev("session.execution.interrupted", { sessionID: "s1" }), "s1", 0),
    { kind: "execution_interrupted" },
  )
})

test("execution.failed carries the error message when present", () => {
  assert.deepEqual(
    mapEvent(ev("session.execution.failed", { sessionID: "s1", error: { message: "boom" } }), "s1", 0),
    { kind: "execution_failed", error: "boom" },
  )
  assert.deepEqual(
    mapEvent(ev("session.execution.failed", { sessionID: "s1" }), "s1", 0),
    { kind: "execution_failed", error: null },
    "missing error -> null, not a crash",
  )
  assert.deepEqual(
    mapEvent(ev("session.execution.failed", { sessionID: "s1", error: "not-an-object" }), "s1", 0),
    { kind: "execution_failed", error: null },
  )
})

test("model.selected maps providerID+id; malformed model is ignored", () => {
  assert.deepEqual(
    mapEvent(
      ev("session.model.selected", { sessionID: "s1", model: { providerID: "ai-box", id: "m1" } }),
      "s1",
      0,
    ),
    { kind: "model_selected", provider_id: "ai-box", model_id: "m1" },
  )
  assert.equal(
    mapEvent(ev("session.model.selected", { sessionID: "s1", model: { id: "m1" } }), "s1", 0),
    null,
    "missing providerID -> ignored",
  )
  assert.equal(mapEvent(ev("session.model.selected", { sessionID: "s1" }), "s1", 0), null)
})

test("permission events carry the caller-tracked pending count", () => {
  assert.deepEqual(mapEvent(ev("permission.asked", { sessionID: "s1" }), "s1", 2), {
    kind: "permission_asked",
    pending: 2,
  })
  assert.deepEqual(mapEvent(ev("permission.replied", { sessionID: "s1" }), "s1", 1), {
    kind: "permission_resolved",
    pending: 1,
  })
})

test("curated activity signals map to session_activity", () => {
  for (const type of [
    "session.step.started",
    "session.step.ended",
    "session.tool.called",
    "session.tool.success",
    "session.tool.failed",
  ]) {
    assert.deepEqual(mapEvent(ev(type, { sessionID: "s1" }), "s1", 0), { kind: "session_activity" })
  }
})

test("session.created and unknown types map to null", () => {
  assert.equal(mapEvent(ev("session.created", { sessionID: "s1" }), "s1", 0), null)
  assert.equal(mapEvent(ev("file.edited", { sessionID: "s1" }), "s1", 0), null)
})

test("every mapped event type is in SUBSCRIBE_TYPES (subscription covers the mapper)", () => {
  const mapped = [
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
    "session.created",
  ]
  const subscribed = new Set<string>(SUBSCRIBE_TYPES)
  for (const type of mapped) {
    assert.ok(subscribed.has(type), `${type} must be subscribed`)
  }
  // High-frequency per-token events must NOT be subscribed (controller flood).
  for (const banned of [
    "message.part.updated",
    "session.text.delta",
    "session.step.delta",
    "message.updated",
  ]) {
    assert.ok(!subscribed.has(banned), `${banned} must not be subscribed`)
  }
})