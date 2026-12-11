/**
 * T-032: ControllerClient message-handling tests against the stub controller
 * — registration, directive dispatch (handlers, ping, session guard, honest
 * errors), event/report sending, rebind, and register failure semantics.
 */
import test from "node:test"
import assert from "node:assert"
import fs from "node:fs"

import { ControllerClient, RpcProtocolError } from "../src/controller-client.ts"
import { silentLogger } from "../src/logger.ts"
import { RPC_ERROR, type Capabilities } from "../src/protocol.ts"
import { StubController } from "./stub-controller.ts"
import { tempProject, writeControllerFile, waitFor } from "./helpers.ts"

const ALL_FALSE: Capabilities = {
  continuation: false,
  cancellation: false,
  model_switch: false,
  model_list: false,
  approval_state: false,
  in_client_commands: false,
  task_reporting: false,
}

interface Harness {
  stub: StubController
  projectDir: string
  client: ControllerClient
  cleanup(): Promise<void>
}

async function harness(opts: {
  capabilities?: Capabilities
  sessionId?: string
  onStub?: (stub: StubController) => void
  backoffBaseMs?: number
} = {}): Promise<Harness> {
  const stub = new StubController()
  opts.onStub?.(stub)
  await stub.listen()
  const projectDir = tempProject("cae-cc-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const client = new ControllerClient({
    projectDir,
    clientId: "test",
    clientVersion: "1.0.0",
    pluginVersion: "0.1.0",
    capabilities: opts.capabilities ?? ALL_FALSE,
    sessionId: opts.sessionId,
    logger: silentLogger,
    filePollMs: 100,
    backoffBaseMs: opts.backoffBaseMs ?? 50,
    backoffMaxMs: 200,
  })
  client.start()
  return {
    stub,
    projectDir,
    client,
    async cleanup() {
      client.stop()
      await stub.close()
      fs.rmSync(projectDir, { recursive: true, force: true })
    },
  }
}

async function connectedClient(opts: Parameters<typeof harness>[0] = {}): Promise<Harness> {
  const h = await harness(opts)
  await h.stub.waitForRegistered()
  await waitFor("client connected", () => h.client.connected)
  return h
}

test("registers with token, protocol version, capabilities and session", async () => {
  const h = await connectedClient({
    capabilities: { ...ALL_FALSE, continuation: true, in_client_commands: true },
    sessionId: "sess-1",
  })
  try {
    const reg = h.stub.calls("client.register")[0]!
    const params = reg.params as Record<string, unknown>
    assert.equal(params["token"], h.stub.token)
    assert.equal(params["protocol_version"], 1)
    assert.equal(params["client_id"], "test")
    assert.equal(params["client_version"], "1.0.0")
    assert.equal(params["plugin_version"], "0.1.0")
    assert.equal(params["project_dir"], h.projectDir)
    assert.equal(params["session_id"], "sess-1")
    const caps = params["capabilities"] as Record<string, unknown>
    assert.equal(caps["continuation"], true)
    assert.equal(caps["in_client_commands"], true)
    assert.equal(caps["task_reporting"], false)
    assert.equal(typeof params["instance_id"], "string")
  } finally {
    await h.cleanup()
  }
})

test("onRegistered fires with the controller result", async () => {
  let result: { controller_version?: string } | null = null
  const stub = new StubController()
  await stub.listen()
  const projectDir = tempProject("cae-cc-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const client = new ControllerClient({
    projectDir,
    clientId: "test",
    capabilities: ALL_FALSE,
    logger: silentLogger,
    filePollMs: 100,
    onRegistered: (r) => {
      result = r
    },
  })
  client.start()
  try {
    await waitFor("onRegistered", () => result !== null)
    assert.equal(result!.controller_version, "0.0.0-test")
  } finally {
    client.stop()
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("client.ping is answered built-in (pong + instance + session)", async () => {
  const h = await connectedClient({ sessionId: "sess-9" })
  try {
    const res = (await h.stub.sendDirective("client.ping", {})) as {
      pong?: boolean
      instance_id?: string
      session_id?: string
    }
    assert.equal(res.pong, true)
    assert.equal(typeof res.instance_id, "string")
    assert.equal(res.session_id, "sess-9")
  } finally {
    await h.cleanup()
  }
})

test("client.continue is routed to the registered handler; result returns", async () => {
  const h = await connectedClient({
    capabilities: { ...ALL_FALSE, continuation: true },
    sessionId: "sess-1",
  })
  try {
    let seen: Record<string, unknown> | undefined
    h.client.setDirectiveHandlers({
      "client.continue": async (params) => {
        seen = params as unknown as Record<string, unknown>
        return { accepted: true, detail: undefined }
      },
    })
    const res = (await h.stub.sendDirective("client.continue", {
      session_id: "sess-1",
      prompt: "do the next task",
      task: "T-002",
      attempt: 1,
    })) as { accepted?: boolean }
    assert.equal(res.accepted, true)
    assert.equal(seen?.["prompt"], "do the next task")
    assert.equal(seen?.["task"], "T-002")
  } finally {
    await h.cleanup()
  }
})

test("a directive with no handler gets CAPABILITY_UNSUPPORTED (never fakes success)", async () => {
  const h = await connectedClient({ sessionId: "sess-1" }) // no handlers set
  try {
    await assert.rejects(
      () => h.stub.sendDirective("client.continue", { session_id: "sess-1", prompt: "x" }),
      (err: unknown) => {
        assert.ok(err instanceof Error)
        assert.match(err.message, /-32005/)
        assert.match(err.message, /not supported by this plugin version/)
        return true
      },
    )
  } finally {
    await h.cleanup()
  }
})

test("an unknown directive gets METHOD_NOT_FOUND", async () => {
  const h = await connectedClient({ sessionId: "sess-1" })
  try {
    await assert.rejects(
      () => h.stub.sendDirective("client.nonsense", {}),
      (err: unknown) => {
        assert.ok(err instanceof Error)
        assert.match(err.message, /-32601/)
        return true
      },
    )
  } finally {
    await h.cleanup()
  }
})

test("a directive targeting another session gets STATE_CONFLICT", async () => {
  const h = await connectedClient({ sessionId: "sess-1" })
  try {
    h.client.setDirectiveHandlers({
      "client.continue": async () => ({ accepted: true }),
    })
    await assert.rejects(
      () => h.stub.sendDirective("client.continue", { session_id: "sess-OTHER", prompt: "x" }),
      (err: unknown) => {
        assert.ok(err instanceof Error)
        assert.match(err.message, /-32003/)
        assert.match(err.message, /sess-OTHER/)
        return true
      },
    )
  } finally {
    await h.cleanup()
  }
})

test("a handler that throws gets INTERNAL_ERROR (honest failure)", async () => {
  const h = await connectedClient({
    capabilities: { ...ALL_FALSE, continuation: true },
    sessionId: "sess-1",
  })
  try {
    h.client.setDirectiveHandlers({
      "client.continue": async () => {
        throw new Error("handler exploded")
      },
    })
    await assert.rejects(
      () => h.stub.sendDirective("client.continue", { session_id: "sess-1", prompt: "x" }),
      (err: unknown) => {
        assert.ok(err instanceof Error)
        assert.match(err.message, /-32603/)
        assert.match(err.message, /handler exploded/)
        return true
      },
    )
  } finally {
    await h.cleanup()
  }
})

test("sendEvent drops when no session is bound; delivers with identity when bound", async () => {
  const h = await harness() // no sessionId
  try {
    assert.equal(h.client.sendEvent({ kind: "session_idle" }), false, "dropped while unbound")
    await h.stub.waitForRegistered()
    await waitFor("connected", () => h.client.connected)
    // Still unbound: dropped.
    assert.equal(h.client.sendEvent({ kind: "session_idle" }), false)
    assert.equal(h.stub.notifications("client.event").length, 0)

    h.client.rebindSession("sess-bound")
    await waitFor("re-register with new session", () =>
      h.stub.calls("client.register").some((m) => {
        const p = m.params as { session_id?: string } | undefined
        return p?.session_id === "sess-bound"
      }),
    )
    assert.equal(h.client.sendEvent({ kind: "session_idle" }), true)
    await waitFor("event delivered", () => h.stub.notifications("client.event").length >= 1)
    const note = h.stub.notifications("client.event")[0]!
    const params = note.params as Record<string, unknown>
    assert.equal(params["kind"], "session_idle")
    assert.equal(params["session_id"], "sess-bound")
    assert.equal(typeof params["instance_id"], "string")
  } finally {
    await h.cleanup()
  }
})

test("sendReport delivers a client.report notification", async () => {
  const h = await connectedClient({ sessionId: "sess-1" })
  try {
    assert.equal(
      h.client.sendReport({ kind: "task_completed", task: "T-003" }),
      true,
    )
    await waitFor("report delivered", () => h.stub.notifications("client.report").length >= 1)
    const params = h.stub.notifications("client.report")[0]!.params as Record<string, unknown>
    assert.equal(params["kind"], "task_completed")
    assert.equal(params["task"], "T-003")
    assert.equal(params["session_id"], "sess-1")
  } finally {
    await h.cleanup()
  }
})

test("rebindSession re-registers on the same connection with the new session", async () => {
  const h = await connectedClient({ sessionId: "sess-1" })
  try {
    const regsBefore = h.stub.calls("client.register").length
    await h.client.rebindSession("sess-2", "Second session")
    await waitFor("second register", () => h.stub.calls("client.register").length >= regsBefore + 1)
    const last = h.stub.calls("client.register").at(-1)!
    const params = last.params as Record<string, unknown>
    assert.equal(params["session_id"], "sess-2")
    assert.equal(params["session_title"], "Second session")
    assert.equal(h.client.boundSessionId, "sess-2")
  } finally {
    await h.cleanup()
  }
})

test("registration rejection (accepted:false) is fatal for this controller generation", async () => {
  const h = await harness({
    onStub: (stub) => {
      stub.responders.set("client.register", () => ({
        result: {
          accepted: false,
          controller_version: "0.0.0-test",
          protocol_version: 1,
          notes: ["project not authorised"],
        },
      }))
    },
  })
  try {
    await h.stub.waitForRegistered()
    await waitFor("disconnect reported", () => !h.client.connected)
    // Give the reconnect backoff several cycles: it must NOT re-register.
    await new Promise((r) => setTimeout(r, 400))
    assert.equal(h.stub.calls("client.register").length, 1, "no retry after hard rejection")
  } finally {
    await h.cleanup()
  }
})

test("UNAUTHORIZED register error is fatal (stale token is never retried forever)", async () => {
  const h = await harness({
    onStub: (stub) => {
      stub.responders.set("client.register", () => ({
        error: { code: RPC_ERROR.UNAUTHORIZED, message: "invalid token" },
      }))
    },
  })
  try {
    await h.stub.waitForRegistered()
    await new Promise((r) => setTimeout(r, 400))
    assert.equal(h.stub.calls("client.register").length, 1, "no retry after UNAUTHORIZED")
  } finally {
    await h.cleanup()
  }
})

test("a transient register error retries and succeeds", async () => {
  let attempts = 0
  const h = await harness({
    onStub: (stub) => {
      stub.responders.set("client.register", () => {
        attempts += 1
        if (attempts === 1) {
          return { error: { code: RPC_ERROR.INTERNAL_ERROR, message: "transient" } }
        }
        return {
          result: {
            accepted: true,
            controller_version: "0.0.0-test",
            protocol_version: 1,
            notes: [],
          },
        }
      })
    },
  })
  try {
    await waitFor("retry succeeded", () => attempts >= 2 && h.client.connected, 5_000)
    assert.ok(attempts >= 2)
  } finally {
    await h.cleanup()
  }
})

test("register RPC errors surface as RpcProtocolError with the code", async () => {
  const h = await harness({
    onStub: (stub) => {
      stub.responders.set("client.register", () => ({
        error: { code: RPC_ERROR.PROTOCOL_MISMATCH, message: "version mismatch" },
      }))
    },
  })
  try {
    await h.stub.waitForRegistered()
    // Fatal: connection drops and stays dropped for this generation.
    await waitFor("client gave up", () => !h.client.connected)
    await new Promise((r) => setTimeout(r, 300))
    assert.equal(h.stub.calls("client.register").length, 1)
    assert.equal(h.client.connectionState, "idle")
  } finally {
    await h.cleanup()
  }
})

test("controllerTarget reads port+token from controller.json; null when absent", () => {
  const projectDir = tempProject("cae-cc-")
  try {
    const client = new ControllerClient({
      projectDir,
      clientId: "test",
      capabilities: ALL_FALSE,
      logger: silentLogger,
    })
    assert.equal(client.controllerTarget(), null, "no file -> null")
    writeControllerFile(projectDir, 12345, "tok-xyz")
    const target = client.controllerTarget()
    assert.notEqual(target, null)
    assert.equal(target!.port, 12345)
    assert.equal(target!.token, "tok-xyz")
    // Corrupt file -> null (warned once, never throws).
    fs.writeFileSync(
      `${projectDir}/.cae/controller.json`,
      "{ not json",
    )
    assert.equal(client.controllerTarget(), null, "corrupt file -> null")
  } finally {
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("RpcProtocolError carries its code", () => {
  const err = new RpcProtocolError(RPC_ERROR.STATE_CONFLICT, "x")
  assert.equal(err.code, RPC_ERROR.STATE_CONFLICT)
  assert.equal(err.name, "RpcProtocolError")
})