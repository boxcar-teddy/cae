/**
 * T-032: ContinuationGuard unit tests — the duplicate-continuation guard's
 * check-and-mark semantics, event-driven state, and pending expiry.
 */
import test from "node:test"
import assert from "node:assert"

import { ContinuationGuard, rejectionReason } from "../src/continuation.ts"

test("fresh guard allows a continuation and marks it in flight", () => {
  const g = new ContinuationGuard()
  const d1 = g.tryBegin(1_000)
  assert.equal(d1.ok, true)
  assert.equal(d1.rejection, undefined)
  assert.equal(g.isInFlight, true, "marked in flight after tryBegin")
  assert.equal(g.isBusy, false, "not busy until execution starts")

  const d2 = g.tryBegin(1_010)
  assert.equal(d2.ok, false)
  assert.equal(d2.rejection, "already-in-flight", "second directive is rejected")
})

test("check() does not mark; tryBegin() does", () => {
  const g = new ContinuationGuard()
  assert.equal(g.check(0).ok, true)
  assert.equal(g.check(1).ok, true, "check alone never marks")
  assert.equal(g.isInFlight, false)
  assert.equal(g.tryBegin(2).ok, true)
  assert.equal(g.isInFlight, true)
})

test("execution_started confirms the turn: pending clears, busy sets", () => {
  const g = new ContinuationGuard()
  g.tryBegin(1_000)
  g.onEvent("execution_started")
  assert.equal(g.isInFlight, false, "pending cleared by the start event")
  assert.equal(g.isBusy, true)
  const d = g.tryBegin(1_100)
  assert.equal(d.ok, false)
  assert.equal(d.rejection, "session-busy", "busy session rejects with session-busy")
})

test("terminal events clear busy and pending", () => {
  for (const kind of ["execution_succeeded", "execution_failed", "execution_interrupted"]) {
    const g = new ContinuationGuard()
    g.seedBusy(true)
    g.onEvent(kind)
    assert.equal(g.isBusy, false, `${kind} clears busy`)
    assert.equal(g.isInFlight, false, `${kind} clears pending`)
    assert.equal(g.tryBegin(0).ok, true, `${kind} allows the next continuation`)
  }
})

test("session_idle clears busy but deliberately keeps pending", () => {
  const g = new ContinuationGuard()
  g.tryBegin(1_000) // submitted, start event not seen yet
  g.onEvent("session_idle") // e.g. a stale idle between submit and start
  assert.equal(g.isBusy, false)
  assert.equal(g.isInFlight, true, "idle must NOT clear pending (no re-prompt)")
  const d = g.tryBegin(1_100)
  assert.equal(d.ok, false)
  assert.equal(d.rejection, "already-in-flight")
})

test("seedBusy(true) rejects continuations; seedBusy(false) also clears pending", () => {
  const g = new ContinuationGuard()
  g.tryBegin(0)
  g.seedBusy(true)
  assert.equal(g.isInFlight, false, "seed resets pending")
  assert.equal(g.isBusy, true)
  const d = g.tryBegin(10)
  assert.equal(d.ok, false)
  assert.equal(d.rejection, "session-busy")

  g.seedBusy(false)
  assert.equal(g.tryBegin(20).ok, true, "idle seed allows a continuation")
})

test("markFailed clears the in-flight mark so a retry is allowed", () => {
  const g = new ContinuationGuard()
  g.tryBegin(1_000)
  g.markFailed()
  assert.equal(g.isInFlight, false)
  assert.equal(g.tryBegin(1_010).ok, true, "retry allowed after submission failure")
})

test("busy wins over pending only when pending is absent", () => {
  const g = new ContinuationGuard()
  g.seedBusy(true)
  const d = g.tryBegin(0)
  assert.equal(d.rejection, "session-busy")
})

test("a pending continuation expires after pendingTimeoutMs (lost start event)", async () => {
  const g = new ContinuationGuard(50) // short expiry for the test
  g.tryBegin(1_000)
  assert.equal(g.tryBegin(1_020).ok, false, "still in flight before expiry")
  await new Promise((r) => setTimeout(r, 70))
  const d = g.tryBegin(Date.now())
  assert.equal(d.ok, true, "expired pending allows a retry")
  assert.equal(g.isInFlight, true, "the retry is marked in flight")
})

test("execution_started clears pending immediately (no expiry wait needed)", () => {
  const g = new ContinuationGuard(50)
  g.tryBegin(1_000)
  g.onEvent("execution_started") // confirms: pending cleared, busy set
  assert.equal(g.isInFlight, false)
  assert.equal(g.isBusy, true)
})

test("unknown event kinds are ignored", () => {
  const g = new ContinuationGuard()
  g.seedBusy(false)
  g.tryBegin(0)
  g.onEvent("permission_asked")
  g.onEvent("session_activity")
  g.onEvent("model_selected")
  assert.equal(g.isInFlight, true, "unrelated events do not clear pending")
})

test("rejectionReason maps rejections to human-readable text", () => {
  assert.match(rejectionReason("already-in-flight"), /already in flight/)
  assert.match(rejectionReason("session-busy"), /busy/)
})