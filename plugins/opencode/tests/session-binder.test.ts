/**
 * T-032: session binder unit tests — pickCaeSession / toSummary / toSummaries
 * (defensive mapping of raw SDK session objects).
 */
import test from "node:test"
import assert from "node:assert"

import { pickCaeSession, toSummary, toSummaries, type SessionSummary } from "../src/session-binder.ts"

const s = (id: string, updatedAt?: number, busy = false): SessionSummary => ({
  id,
  updatedAt,
  busy,
})

test("an explicit override is authoritative, even when not listed", () => {
  assert.equal(pickCaeSession([s("a", 1), s("b", 2)], "override-x"), "override-x")
})

test("empty override is ignored", () => {
  assert.equal(pickCaeSession([s("a", 1)], ""), "a")
  assert.equal(pickCaeSession([s("a", 1)], null), "a")
  assert.equal(pickCaeSession([s("a", 1)], undefined), "a")
})

test("a busy session wins over idle ones", () => {
  assert.equal(pickCaeSession([s("idle-new", 200), s("busy-old", 100, true)]), "busy-old")
})

test("several busy sessions: the most recently updated wins", () => {
  assert.equal(pickCaeSession([s("b1", 100, true), s("b2", 300, true), s("b3", 200, true)]), "b2")
})

test("no busy session: the most recently updated wins", () => {
  assert.equal(pickCaeSession([s("a", 100), s("b", 300), s("c", 200)]), "b")
})

test("no sessions at all -> null (bind later)", () => {
  assert.equal(pickCaeSession([]), null)
  assert.equal(pickCaeSession([], "x"), "x", "override still wins with an empty list")
})

test("missing updatedAt sorts as oldest, never crashes", () => {
  assert.equal(pickCaeSession([s("no-time"), s("with-time", 5)]), "with-time")
  assert.equal(pickCaeSession([s("no-time")]), "no-time")
})

test("toSummary maps a well-formed session", () => {
  const sum = toSummary({ id: "s1", title: "Hello", time: { updated: 42, busy: 10, idle: 5 } })
  assert.notEqual(sum, null)
  assert.equal(sum!.id, "s1")
  assert.equal(sum!.title, "Hello")
  assert.equal(sum!.updatedAt, 42)
  assert.equal(sum!.busy, true, "busy mark newer than idle mark -> busy")
})

test("toSummary busy heuristic", () => {
  // busy without idle: cannot have gone idle since -> busy
  assert.equal(toSummary({ id: "a", time: { busy: 10 } })!.busy, true)
  // idle newer than busy -> not busy
  assert.equal(toSummary({ id: "a", time: { busy: 10, idle: 20 } })!.busy, false)
  // busy newer than idle -> busy
  assert.equal(toSummary({ id: "a", time: { busy: 20, idle: 10 } })!.busy, true)
  // neither -> unknown, reported not-busy
  assert.equal(toSummary({ id: "a", time: {} })!.busy, false)
  assert.equal(toSummary({ id: "a" })!.busy, false)
})

test("toSummary rejects anything that is not a session", () => {
  assert.equal(toSummary(null), null)
  assert.equal(toSummary("s1"), null)
  assert.equal(toSummary({}), null, "no id")
  assert.equal(toSummary({ id: "" }), null, "empty id")
  assert.equal(toSummary({ id: 42 }), null, "non-string id")
})

test("toSummary tolerates malformed time fields", () => {
  const sum = toSummary({ id: "a", time: { updated: "42", busy: "10" } })
  assert.notEqual(sum, null)
  assert.equal(sum!.updatedAt, undefined, "non-number updated ignored")
  assert.equal(sum!.busy, false, "non-number busy ignored")
  assert.equal(toSummary({ id: "a", time: "not-an-object" })!.busy, false)
})

test("toSummaries drops unrecognised entries and tolerates non-arrays", () => {
  assert.deepEqual(toSummaries("nope"), [])
  assert.deepEqual(toSummaries(null), [])
  const out = toSummaries([
    { id: "ok", time: { updated: 1 } },
    { notAModel: true },
    { id: "ok2" },
    42,
  ])
  assert.equal(out.length, 2)
  assert.deepEqual(
    out.map((x) => x.id),
    ["ok", "ok2"],
  )
})