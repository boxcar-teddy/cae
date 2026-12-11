/**
 * T-032: one-shot operator RPC (ctlRequest) tests against the stub controller
 * — auth, success, RPC errors, timeouts, and connection failures.
 */
import test from "node:test"
import assert from "node:assert"

import { ctlRequest } from "../src/operator.ts"
import { StubController } from "./stub-controller.ts"

test("ctl.auth then ctl.status returns the result", async () => {
  const stub = new StubController()
  await stub.listen()
  try {
    const result = (await ctlRequest({ port: stub.port, token: stub.token }, "ctl.status")) as {
      state?: string
    }
    assert.equal(result.state, "RUNNING")
    // The stub saw an authenticated operator request.
    assert.equal(stub.calls("ctl.auth").length, 1)
    assert.equal(stub.calls("ctl.status").length, 1)
    const auth = stub.calls("ctl.auth")[0]!.params as { token?: string }
    assert.equal(auth.token, stub.token)
  } finally {
    await stub.close()
  }
})

test("wrong token rejects with an auth failure", async () => {
  const stub = new StubController()
  await stub.listen()
  try {
    await assert.rejects(
      () => ctlRequest({ port: stub.port, token: "wrong" }, "ctl.status"),
      /ctl\.auth failed: invalid token/,
    )
    // The command method was never sent (auth failed first).
    assert.equal(stub.calls("ctl.status").length, 0)
  } finally {
    await stub.close()
  }
})

test("an RPC error on the method rejects with the method name", async () => {
  const stub = new StubController()
  stub.responders.set("ctl.status", () => ({
    error: { code: -32003, message: "STATE_CONFLICT simulated" },
  }))
  await stub.listen()
  try {
    await assert.rejects(
      () => ctlRequest({ port: stub.port, token: stub.token }, "ctl.status"),
      /ctl\.status failed: STATE_CONFLICT simulated/,
    )
  } finally {
    await stub.close()
  }
})

test("a silent controller times out the request", async () => {
  const stub = new StubController()
  stub.responders.set("ctl.status", () => null) // accept, never answer
  await stub.listen()
  try {
    await assert.rejects(
      () => ctlRequest({ port: stub.port, token: stub.token }, "ctl.status", {}, 150),
      /timed out after 150ms: ctl\.status/,
    )
  } finally {
    await stub.close()
  }
})

test("junk on the wire is ignored; a valid response still settles", async () => {
  const stub = new StubController({ junkOnConnect: true })
  await stub.listen()
  try {
    const result = (await ctlRequest({ port: stub.port, token: stub.token }, "ctl.stop")) as {
      state?: string
    }
    assert.equal(result.state, "STOPPING")
  } finally {
    await stub.close()
  }
})

test("a connection dropped before any response rejects", async () => {
  const stub = new StubController({ closeOnConnect: true })
  await stub.listen()
  try {
    await assert.rejects(
      () => ctlRequest({ port: stub.port, token: stub.token }, "ctl.halt"),
      /ctl\.halt|ECONNRESET|closed/i,
    )
  } finally {
    await stub.close()
  }
})

test("connection refused rejects (nothing listening)", async () => {
  // Reserve a port, then release it so nothing is listening.
  const stub = new StubController()
  await stub.listen()
  const port = stub.port
  await stub.close()
  await assert.rejects(
    () => ctlRequest({ port, token: "x" }, "ctl.status", {}, 2_000),
    /ECONNREFUSED|connect/i,
  )
})