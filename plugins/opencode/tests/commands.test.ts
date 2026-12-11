/**
 * T-032: in-client command tests — registerCaeCommands against the stub
 * controller (operator mode): registration, routing, formatting, and honest
 * failure reporting. Output must go through forms only (never model
 * prompts).
 */
import test from "node:test"
import assert from "node:assert"
import fs from "node:fs"

import { registerCaeCommands, type CommandDefinitionLike, type ResultFormInput } from "../src/commands.ts"
import { StubController } from "./stub-controller.ts"
import { tempProject, writeControllerFile } from "./helpers.ts"

interface Recorder {
  added: CommandDefinitionLike[]
  forms: Array<{ sessionID: string; text: string }>
  logs: string[]
  cliCalls: string[][]
  startSessions: string[]
  disposeCount: number
}

function makeDeps(opts: {
  target?: { port: number; token: string } | null
  failForm?: boolean
}): { deps: Parameters<typeof registerCaeCommands>[0]; rec: Recorder } {
  const rec: Recorder = {
    added: [], forms: [], logs: [], cliCalls: [], startSessions: [], disposeCount: 0,
  }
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
      form: {
        create: async (input: ResultFormInput) => {
          if (opts.failForm === true) throw new Error("simulated form failure")
          rec.forms.push({ sessionID: input.sessionID, text: input.fields[0].description })
          return {}
        },
      },
    },
    getTarget: () => opts.target ?? null,
    runCli: async (args: string[]) => {
      rec.cliCalls.push(args)
      return "CLI output"
    },
    prepareStart: async (sessionID: string) => {
      rec.startSessions.push(sessionID)
    },
    log: (msg: string) => {
      rec.logs.push(msg)
    },
  }
  return { deps, rec }
}

async function runCmd(rec: Recorder, name: string, sessionID = "sess-run", text = ""): Promise<void> {
  const def = rec.added.find((d) => d.name === name)
  assert.ok(def !== undefined, `command /${name} registered`)
  await def.execute({ sessionID, prompt: { text }, delivery: "steer" })
}

test("registers the public CAE commands with descriptions", async () => {
  const { deps, rec } = makeDeps({ target: null })
  const reg = await registerCaeCommands(deps)
  assert.deepEqual(
    rec.added.map((d) => d.name).sort(),
    ["cae-cancel-switch", "cae-clients", "cae-doctor", "cae-halt", "cae-init",
      "cae-logs", "cae-models", "cae-start", "cae-status", "cae-stop", "cae-switch"],
  )
  for (const def of rec.added) {
    assert.ok(typeof def.description === "string" && def.description.length > 0)
  }
  await reg.dispose()
  assert.equal(rec.disposeCount, 1, "dispose removes the registration")
})

test("init, start and informational commands call the CLI in the invoking session", async () => {
  const { deps, rec } = makeDeps({})
  await registerCaeCommands(deps)
  for (const name of ["init", "start", "models", "cancel-switch", "clients", "doctor"]) {
    await runCmd(rec, `cae-${name}`, "session-B")
  }
  assert.deepEqual(rec.cliCalls, [
    ["init"], ["start"], ["models"], ["cancel-switch"], ["clients"], ["doctor"],
  ])
  assert.deepEqual(rec.startSessions, ["session-B"])
  assert.ok(rec.forms.every((form) => form.sessionID === "session-B"))
})

test("switch and logs validate arguments and pass them without a shell", async () => {
  const { deps, rec } = makeDeps({})
  await registerCaeCommands(deps)
  await runCmd(rec, "cae-switch", "s", "model-a")
  await runCmd(rec, "cae-logs", "s", "--limit 5 --after-seq 3")
  await runCmd(rec, "cae-switch", "s", "model-a; echo bad")
  await runCmd(rec, "cae-logs", "s", "--limit nope")
  assert.deepEqual(rec.cliCalls, [["switch", "model-a"], ["logs", "--limit", "5", "--after-seq", "3"]])
  assert.match(rec.forms[2]!.text, /Usage/)
  assert.match(rec.forms[3]!.text, /Usage/)
})

test("a failed session binding does not start CAE", async () => {
  const { deps, rec } = makeDeps({})
  deps.prepareStart = async () => { throw new Error("session unavailable") }
  await registerCaeCommands(deps)
  await runCmd(rec, "cae-start")
  assert.deepEqual(rec.cliCalls, [])
  assert.match(rec.forms[0]!.text, /session unavailable/)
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
    assert.equal(rec.forms.length, 1)
    assert.equal(rec.forms[0]!.sessionID, "sess-A", "output to the invoking session")
    const text = rec.forms[0]!.text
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
    assert.equal(rec.forms.length, 1)
    assert.match(
      rec.forms[0]!.text,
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
    assert.match(rec.forms[0]!.text, /CAE HALT — state: HALTED; interrupted: yes; halted/)

    // interrupted: null -> "n/a"; unconfirmed operations listed.
    stub.responders.set("ctl.halt", () => ({
      result: {
        state: "HALTED",
        interrupted: null,
        active_operations: ["session execution (interrupt failed)"],
        detail: "halted with discrepancies",
      },
    }))
    rec.forms.length = 0
    await runCmd(rec, "cae-halt")
    const text = rec.forms[0]!.text
    assert.match(text, /interrupted: n\/a/)
    assert.match(text, /unconfirmed operations: session execution \(interrupt failed\)/)
    assert.match(text, /halted with discrepancies/)
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("no controller running -> status uses the CLI's persisted-state behavior", async () => {
  const { deps, rec } = makeDeps({ target: null })
  await registerCaeCommands(deps)
  await runCmd(rec, "cae-status")
  assert.equal(rec.forms.length, 1)
  assert.deepEqual(rec.cliCalls, [["status"]])
  assert.match(rec.forms[0]!.text, /CLI output/)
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
      rec.forms[0]!.text,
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
    assert.match(rec.forms[0]!.text, /CAE halt failed: ctl\.auth failed: invalid token/)
    assert.equal(stub.calls("ctl.halt").length, 0, "method never sent after auth failure")
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})

test("a failing form post is logged, never thrown to the caller", async () => {
  const stub = new StubController()
  await stub.listen()
  const projectDir = tempProject("cae-cmd-")
  writeControllerFile(projectDir, stub.port, stub.token)
  const { deps, rec } = makeDeps({
    target: { port: stub.port, token: stub.token },
    failForm: true,
  })
  try {
    await registerCaeCommands(deps)
    await runCmd(rec, "cae-status")
    assert.ok(
      rec.logs.some((l) => l.includes("could not post command output")),
      "form failure logged",
    )
    assert.equal(rec.forms.length, 0)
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
    assert.match(rec.forms[0]!.text, /CAE status/)
    assert.match(rec.forms[0]!.text, /State: \?/, "missing state shown as ?")
    assert.match(rec.forms[0]!.text, /Client: none connected/)
  } finally {
    await stub.close()
    fs.rmSync(projectDir, { recursive: true, force: true })
  }
})