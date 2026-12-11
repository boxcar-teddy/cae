/**
 * T-032: in-client command tests — registerCaeCommands against the stub
 * controller (operator mode): registration, routing, formatting, and honest
 * failure reporting. Output must go through synthetic only (never model
 * prompts).
 */
import test from "node:test"
import assert from "node:assert"
import fs from "node:fs"

import { registerCaeCommands, type CommandDefinitionLike } from "../src/commands.ts"
import { StubController } from "./stub-controller.ts"
import { tempProject, writeControllerFile } from "./helpers.ts"

interface Recorder {
  added: CommandDefinitionLike[]
  synthetics: Array<{ sessionID: string; text: string }>
  logs: string[]
  disposeCount: number
}

function makeDeps(opts: {
  target?: { port: number; token: string } | null
  failSynthetic?: boolean
}): { deps: Parameters<typeof registerCaeCommands>[0]; rec: Recorder } {
  const rec: Recorder = { added: [], synthetics: [], logs: [], disposeCount: 0 }
  const deps = {
    command: {
      transform: async (
        cb: (editor: { add(def: CommandDefinitionLike): void }) => void,
      ): Promise<{ dispose(): Promise<void> }> => {
        cb({ add: (def) => rec.added.push(def) })
        return {
          dispose: async () => {
            rec.disposeCount += 1
          },
        }
      },
    },
    session: {
      synthetic: async (input: { sessionID: string; text: string }) => {
        if (opts.failSynthetic === true) throw new Error("simulated synthetic failure")
        rec.synthetics.push({ sessionID: input.sessionID, text: input.text })
        return {}
      },
    },
    getTarget: () => opts.target ?? null,
    log: (msg: string) => {
      rec.logs.push(msg)
    },
  }
  return { deps, rec }
}

async function runCmd(rec: Recorder, name: string, sessionID = "sess-run"): Promise<void> {
  const def = rec.added.find((d) => d.name === name)
  assert.ok(def !== undefined, `command /${name} registered`)
  await def.execute({ sessionID, prompt: { text: "" }, delivery: "steer" })
}

test("registers cae-status, cae-stop and cae-halt with descriptions", async () => {
  const { deps, rec } = makeDeps({ target: null })
  const reg = await registerCaeCommands(deps)
  assert.deepEqual(
    rec.added.map((d) => d.name).sort(),
    ["cae-halt", "cae-status", "cae-stop"],
  )
  for (const def of rec.added) {
    assert.ok(typeof def.description === "string" && def.description.length > 0)
  }
  await reg.dispose()
  assert.equal(rec.disposeCount, 1, "dispose removes the registration")
})

test("/cae-status routes to ctl.status and formats the result", async () => {
  const stub = new StubController()
  await stub.listen()
  const projectDir = tempProject("cae-cmd-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const { deps, rec } = makeDeps({ target: { port: stub.port, token: stub.token } })
  try {
    await registerCaeCommands(deps)
    await runCmd(rec, "cae-status", "sess-A")
    assert.equal(rec.synthetics.length, 1)
    assert.equal(rec.synthetics[0]!.sessionID, "sess-A", "output to the invoking session")
    const text = rec.synthetics[0]!.text
    assert.match(text, /CAE status/)
    assert.match(text, /State: RUNNING — working T-007/)
    assert.match(text, /Tasks: 3\/10 complete/)
    assert.match(text, /Next task: T-008 Ship it/)
    assert.match(text, /Client: connected \(opencode\)/)
    // Authenticated operator path on the wire.
    assert.equal(stub.calls("ctl.auth").length, 1)
    assert.equal(stub.calls("ctl.status").length, 1)
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("/cae-stop reports the controller ack", async () => {
  const stub = new StubController()
  await stub.listen()
  const projectDir = tempProject("cae-cmd-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const { deps, rec } = makeDeps({ target: { port: stub.port, token: stub.token } })
  try {
    await registerCaeCommands(deps)
    await runCmd(rec, "cae-stop")
    assert.equal(rec.synthetics.length, 1)
    assert.match(
      rec.synthetics[0]!.text,
      /CAE STOP acknowledged — state: STOPPING; stopping after current turn completes/,
    )
    assert.equal(stub.calls("ctl.stop").length, 1)
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("/cae-halt formats the halt result (interrupted variants)", async () => {
  const stub = new StubController()
  await stub.listen()
  const projectDir = tempProject("cae-cmd-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const { deps, rec } = makeDeps({ target: { port: stub.port, token: stub.token } })
  try {
    await registerCaeCommands(deps)
    await runCmd(rec, "cae-halt")
    assert.match(rec.synthetics[0]!.text, /CAE HALT — state: HALTED; interrupted: yes; halted/)

    // interrupted: null -> "n/a"; unconfirmed operations listed.
    stub.responders.set("ctl.halt", () => ({
      result: {
        state: "HALTED",
        interrupted: null,
        active_operations: ["session execution (interrupt failed)"],
        detail: "halted with discrepancies",
      },
    }))
    rec.synthetics.length = 0
    await runCmd(rec, "cae-halt")
    const text = rec.synthetics[0]!.text
    assert.match(text, /interrupted: n\/a/)
    assert.match(text, /unconfirmed operations: session execution \(interrupt failed\)/)
    assert.match(text, /halted with discrepancies/)
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("no controller running -> honest message, no connection attempt", async () => {
  const { deps, rec } = makeDeps({ target: null })
  await registerCaeCommands(deps)
  await runCmd(rec, "cae-status")
  assert.equal(rec.synthetics.length, 1)
  assert.match(rec.synthetics[0]!.text, /no controller is running for this project/)
  assert.match(rec.synthetics[0]!.text, /cae start/)
})

test("controller RPC errors are surfaced, not swallowed", async () => {
  const stub = new StubController()
  stub.responders.set("ctl.status", () => ({
    error: { code: -32003, message: "STATE_CONFLICT simulated" },
  }))
  await stub.listen()
  const projectDir = tempProject("cae-cmd-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const { deps, rec } = makeDeps({ target: { port: stub.port, token: stub.token } })
  try {
    await registerCaeCommands(deps)
    await runCmd(rec, "cae-status")
    assert.match(
      rec.synthetics[0]!.text,
      /CAE status failed: ctl\.status failed: STATE_CONFLICT simulated/,
    )
    assert.ok(rec.logs.some((l) => l.includes("ctl.status failed")), "failure logged")
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("auth failure is surfaced honestly", async () => {
  const stub = new StubController()
  await stub.listen()
  const projectDir = tempProject("cae-cmd-")
  writeControllerFile(projectDir, stub.port, "the-real-token")
  const { deps, rec } = makeDeps({ target: { port: stub.port, token: "stale-token" } })
  try {
    await registerCaeCommands(deps)
    await runCmd(rec, "cae-halt")
    assert.match(rec.synthetics[0]!.text, /CAE halt failed: ctl\.auth failed: invalid token/)
    assert.equal(stub.calls("ctl.halt").length, 0, "method never sent after auth failure")
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("a failing synthetic post is logged, never thrown to the caller", async () => {
  const stub = new StubController()
  await stub.listen()
  const projectDir = tempProject("cae-cmd-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const { deps, rec } = makeDeps({
    target: { port: stub.port, token: stub.token },
    failSynthetic: true,
  })
  try {
    await registerCaeCommands(deps)
    await runCmd(rec, "cae-status") // must resolve despite the synthetic failure
    assert.ok(
      rec.logs.some((l) => l.includes("could not post command output")),
      "synthetic failure logged",
    )
    assert.equal(rec.synthetics.length, 0)
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("the target is re-read per command (controller restart picked up)", async () => {
  const stub = new StubController()
  await stub.listen()
  const projectDir = tempProject("cae-cmd-")
  writeControllerFile(projectDir, stub.port, stub.token)
  let reads = 0
  const { deps, rec } = makeDeps({ target: null })
  deps.getTarget = () => {
    reads += 1
    return { port: stub.port, token: stub.token }
  }
  try {
    await registerCaeCommands(deps)
    await runCmd(rec, "cae-status")
    await runCmd(rec, "cae-stop")
    assert.equal(reads, 2, "each command reads the target fresh")
    assert.equal(stub.calls("ctl.status").length, 1)
    assert.equal(stub.calls("ctl.stop").length, 1)
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("a malformed (non-object) status result still produces readable output", async () => {
  const stub = new StubController()
  stub.responders.set("ctl.status", () => ({ result: null }))
  await stub.listen()
  const projectDir = tempProject("cae-cmd-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const { deps, rec } = makeDeps({ target: { port: stub.port, token: stub.token } })
  try {
    await registerCaeCommands(deps)
    await runCmd(rec, "cae-status")
    assert.match(rec.synthetics[0]!.text, /CAE status/)
    assert.match(rec.synthetics[0]!.text, /State: \?/, "missing state shown as ?")
    assert.match(rec.synthetics[0]!.text, /Client: none connected/)
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})