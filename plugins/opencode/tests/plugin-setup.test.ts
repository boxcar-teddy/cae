/**
 * T-032: setup-level integration tests — the real plugin setup() against the
 * fake OpenCode context and the stub controller: capability registration,
 * session binding, continuation guard through the directive path, event-driven
 * guard updates, /cae-status wiring, and clean unload.
 */
import test from "node:test"
import assert from "node:assert"
import fs from "node:fs"

import { PLUGIN_CAPABILITIES } from "../src/capabilities.ts"
import { StubController } from "./stub-controller.ts"
import { makeEventChannel, makeFakeCtx } from "./fake-opencode.ts"
import { sleep, tempProject, writeControllerFile, waitFor } from "./helpers.ts"

type SetupFn = (ctx: unknown) => Promise<() => void>

async function loadSetup(): Promise<SetupFn> {
  const mod = (await import("../src/index.ts")) as {
    default: { setup: unknown }
  }
  return mod.default.setup as unknown as SetupFn
}

interface Harness {
  stub: StubController
  projectDir: string
  fake: ReturnType<typeof makeFakeCtx>
  channel: ReturnType<typeof makeEventChannel>
  cleanup: () => void
}

async function setupHarness(
  sessions?: Array<{ id: string; time?: { updated?: number; busy?: number } }>,
): Promise<Harness> {
  const stub = new StubController()
  await stub.listen()
  const projectDir = tempProject("cae-setup-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const channel = makeEventChannel()
  const fake = makeFakeCtx({ projectDir, channel, sessions })
  const setup = await loadSetup()
  const teardown = await setup(fake.ctx)
  return {
    stub,
    projectDir,
    fake,
    channel,
    cleanup() {
      channel.close()
      teardown()
    },
  }
}

function teardownAll(h: Harness): void {
  h.cleanup()
  fs.rmSync(h.projectDir, { recursive: true, force: true })
}

test("setup registers with the declared capabilities and binds the session", async () => {
  const h = await setupHarness()
  try {
    await h.stub.waitForRegistered()
    const reg = h.stub.calls("client.register")[0]!
    const params = reg.params as Record<string, unknown>
    assert.equal(params["session_id"], "sess-X", "bound session carried in registration")
    const caps = params["capabilities"] as Record<string, unknown>
    assert.equal(caps["continuation"], PLUGIN_CAPABILITIES.continuation)
    assert.equal(caps["cancellation"], PLUGIN_CAPABILITIES.cancellation)
    assert.equal(caps["in_client_commands"], true, "T-031 capability declared")
    assert.equal(caps["task_reporting"], PLUGIN_CAPABILITIES.task_reporting)
    // Commands registered through the setup wiring.
    assert.deepEqual(
      h.fake.added.map((d) => d.name).sort(),
      ["cae-cancel-switch", "cae-clients", "cae-doctor", "cae-halt", "cae-init",
        "cae-logs", "cae-models", "cae-start", "cae-status", "cae-stop", "cae-switch"],
    )
  } finally {
    teardownAll(h)
    await h.stub.close()
  }
})

test("/cae-start refuses to move a live controller to another session", async () => {
  const h = await setupHarness([
    { id: "sess-X", time: { updated: 100 } },
    { id: "sess-Y", time: { updated: 50 } },
  ])
  try {
    await h.stub.waitForRegistered()
    const def = h.fake.added.find((d) => d.name === "cae-start")
    assert.ok(def !== undefined)
    await def.execute({ sessionID: "sess-Y", prompt: { text: "" } })
    assert.match(h.fake.forms[0]!.text, /already bound to another session/)
    assert.equal(h.stub.calls("client.register").length, 1)
    assert.equal(h.stub.calls("ctl.start").length, 0)
  } finally {
    teardownAll(h)
    await h.stub.close()
  }
})

test("/cae-start refuses when another client owns the live controller", async () => {
  const h = await setupHarness()
  try {
    await h.stub.waitForRegistered()
    const def = h.fake.added.find((d) => d.name === "cae-start")
    assert.ok(def !== undefined)
    await def.execute({ sessionID: "sess-X", prompt: { text: "" } })
    assert.match(h.fake.forms[0]!.text, /bound to another client or session/)
    assert.equal(h.stub.calls("ctl.start").length, 0)
  } finally {
    teardownAll(h)
    await h.stub.close()
  }
})

test("continuations flow through the guard: accept, then in-flight and busy rejections", async () => {
  const h = await setupHarness()
  try {
    await h.stub.waitForRegistered()

    // First continuation: accepted, prompt submitted.
    const first = (await h.stub.sendDirective("client.continue", {
      session_id: "sess-X",
      prompt: "CAE continuation prompt",
      task: "T-002",
      attempt: 1,
    })) as { accepted?: boolean }
    assert.equal(first.accepted, true)
    assert.equal(h.fake.promptCalls.length, 1)
    assert.equal(h.fake.promptCalls[0]!.text, "CAE continuation prompt")

    // Second while the first is in flight: rejected, NO second prompt.
    const second = (await h.stub.sendDirective("client.continue", {
      session_id: "sess-X",
      prompt: "duplicate?",
      task: "T-002",
      attempt: 1,
    })) as { accepted?: boolean; detail?: string }
    assert.equal(second.accepted, false)
    assert.match(second.detail ?? "", /already in flight/)
    assert.equal(h.fake.promptCalls.length, 1, "no duplicate prompt submitted")

    // execution_started confirms the turn -> session now busy.
    h.channel.push({ type: "session.execution.started", data: { sessionID: "sess-X" } })
    await sleep(150) // let the event loop process the forwarded event
    const third = (await h.stub.sendDirective("client.continue", {
      session_id: "sess-X",
      prompt: "while busy?",
      task: "T-003",
      attempt: 1,
    })) as { accepted?: boolean; detail?: string }
    assert.equal(third.accepted, false)
    assert.match(third.detail ?? "", /busy/)
    assert.equal(h.fake.promptCalls.length, 1, "no prompt into a busy session")

    // Terminal event frees the session again.
    h.channel.push({ type: "session.execution.succeeded", data: { sessionID: "sess-X" } })
    await sleep(150)
    const fourth = (await h.stub.sendDirective("client.continue", {
      session_id: "sess-X",
      prompt: "next task",
      task: "T-003",
      attempt: 1,
    })) as { accepted?: boolean }
    assert.equal(fourth.accepted, true)
    assert.equal(h.fake.promptCalls.length, 2)
  } finally {
    teardownAll(h)
    await h.stub.close()
  }
})

test("events for other sessions never reach the controller", async () => {
  const h = await setupHarness()
  try {
    await h.stub.waitForRegistered()
    // The post-registration state report sends exactly one event (session
    // idle); wait for it, then use that count as the baseline.
    await waitFor("post-register state report", () => h.stub.notifications("client.event").length >= 1)
    const baseline = h.stub.notifications("client.event").length
    h.channel.push({ type: "session.idle", data: { sessionID: "sess-OTHER" } })
    h.channel.push({ type: "session.execution.started", data: { sessionID: "sess-OTHER" } })
    await sleep(150)
    assert.equal(
      h.stub.notifications("client.event").length,
      baseline,
      "other-session events are not forwarded",
    )
    // The bound session's events ARE forwarded.
    h.channel.push({ type: "session.idle", data: { sessionID: "sess-X" } })
    await waitFor("idle forwarded", () => h.stub.notifications("client.event").length >= baseline + 1)
    const params = h.stub.notifications("client.event").at(-1)!.params as Record<string, unknown>
    assert.equal(params["kind"], "session_idle")
    assert.equal(params["session_id"], "sess-X")
  } finally {
    teardownAll(h)
    await h.stub.close()
  }
})

test("/cae-status works through the setup wiring (operator connection + form)", async () => {
  const h = await setupHarness()
  try {
    await h.stub.waitForRegistered()
    const def = h.fake.added.find((d) => d.name === "cae-status")
    assert.ok(def !== undefined)
    await def.execute({ sessionID: "sess-X", prompt: { text: "" }, delivery: "steer" })
    assert.equal(h.fake.forms.length, 1)
    assert.match(h.fake.forms[0]!.text, /State: RUNNING/)
    assert.match(h.fake.forms[0]!.text, /Tasks: 3\/10 complete/)
    assert.equal(h.stub.calls("ctl.auth").length, 1)
    assert.equal(h.stub.calls("ctl.status").length, 1)
    assert.equal(h.fake.promptCalls.length, 0, "control commands never prompt the model")
  } finally {
    teardownAll(h)
    await h.stub.close()
  }
})

test("a continuation for another session is rejected before the guard runs", async () => {
  const h = await setupHarness()
  try {
    await h.stub.waitForRegistered()
    // The client's dispatch loop guards session identity; the stub simulates a
    // misrouted directive by checking the plugin's own STATE_CONFLICT reply.
    await assert.rejects(
      () =>
        h.stub.sendDirective("client.continue", {
          session_id: "sess-OTHER",
          prompt: "x",
          attempt: 1,
        }),
      (err: unknown) => {
        assert.ok(err instanceof Error)
        assert.match(err.message, /-32003/, "STATE_CONFLICT for a foreign session")
        return true
      },
    )
    assert.equal(h.fake.promptCalls.length, 0)
  } finally {
    teardownAll(h)
    await h.stub.close()
  }
})

test("unload stops the controller client cleanly", async () => {
  const h = await setupHarness()
  try {
    await h.stub.waitForRegistered()
    h.cleanup()
    await waitFor("socket closed after unload", () => h.stub.openSockets === 0)
  } finally {
    fs.rmSync(h.projectDir, { recursive: true, force: true })
    await h.stub.close()
  }
})