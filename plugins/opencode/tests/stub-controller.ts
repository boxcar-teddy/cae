/**
 * Stub TCP controller for plugin tests (not a test file).
 *
 * Speaks the CAE wire protocol (newline-delimited JSON-RPC 2.0) and serves
 * BOTH sides the plugin uses:
 *  - the client connection (`client.register`, directive dispatch, event /
 *    report notifications), and
 *  - one-shot operator connections (`ctl.auth` + `ctl.*`).
 *
 * Per-method responders can be installed to shape replies (accept/reject,
 * RPC errors, silence for timeout tests).
 */
import net from "node:net"
import assert from "node:assert"

export interface StubMsg {
  jsonrpc?: string
  id?: number | null
  method?: string
  params?: Record<string, unknown>
  result?: unknown
  error?: { code?: number; message?: string }
}

export interface StubReply {
  result?: unknown
  error?: { code: number; message: string }
}

/** Return a reply, or null to stay silent (timeout tests). */
export type StubResponder = (msg: StubMsg) => StubReply | null

/** A plausible ctl.status result for formatting tests. */
export const FAKE_STATUS = {
  state: "RUNNING",
  state_reason: "working T-007",
  state_since: "2026-12-11T00:00:00Z",
  stop_requested: false,
  halt_requested: false,
  client: { client_id: "opencode", session_id: "sess-X" },
  active_model: { provider_id: "ai-box", model_id: "Qwen4-35B-A3B" },
  current_task: "T-007 Build the widget",
  last_completed_task: "T-006 Parse tasks",
  tasks_total: 10,
  tasks_done: 3,
  next_task: "T-008 Ship it",
  pending_commands: [],
  blockers: [],
  last_activity: "2026-12-11T00:00:01Z",
  last_state_update: "2026-12-11T00:00:02Z",
  continuation_count: 5,
  no_progress_count: 0,
  failure_count: 0,
  started_at: "2026-12-10T23:00:00Z",
}

interface DirectiveWaiter {
  resolve: (v: unknown) => void
  reject: (e: Error) => void
  timer: NodeJS.Timeout
}

export interface StubControllerOptions {
  token?: string
  /** Write junk bytes on every new connection (wire-tolerance tests). */
  junkOnConnect?: boolean
  /** Destroy the connection immediately (closed-before-response tests). */
  closeOnConnect?: boolean
}

export class StubController {
  readonly server: net.Server
  port = 0
  readonly token: string
  readonly received: StubMsg[] = []
  /** Per-method reply overrides; consulted before the defaults. */
  readonly responders = new Map<string, StubResponder>()
  private readonly opts: StubControllerOptions
  private sockets: net.Socket[] = []
  private openCount = 0
  private nextDirectiveId = 1000
  private readonly pendingDirectives = new Map<number, DirectiveWaiter>()

  constructor(opts: StubControllerOptions = {}) {
    this.opts = opts
    this.token = opts.token ?? "stub-token"
    this.server = net.createServer((socket) => {
      this.sockets.push(socket)
      this.openCount += 1
      socket.on("close", () => {
        this.openCount = Math.max(0, this.openCount - 1)
      })
      if (this.opts.closeOnConnect) {
        socket.on("connect", () => socket.destroy())
        socket.destroy()
        return
      }
      if (this.opts.junkOnConnect) {
        socket.write("not json at all\n{broken\n")
      }
      let buffer = ""
      socket.setEncoding("utf8")
      socket.on("data", (chunk: string) => {
        buffer += chunk
        let idx = buffer.indexOf("\n")
        while (idx >= 0) {
          const line = buffer.slice(0, idx).trim()
          buffer = buffer.slice(idx + 1)
          idx = buffer.indexOf("\n")
          if (line === "") continue
          let msg: StubMsg
          try {
            msg = JSON.parse(line) as StubMsg
          } catch {
            continue // junk: ignored, like the real controller's lenient parser
          }
          this.received.push(msg)
          this.dispatchReply(socket, msg)
        }
      })
      socket.on("error", () => {})
    })
  }

  private dispatchReply(socket: net.Socket, msg: StubMsg): void {
    // Responses to directives we sent carry an id and no method.
    if (typeof msg.id === "number" && msg.method === undefined) {
      const id = msg.id
      const waiter = this.pendingDirectives.get(id)
      if (waiter !== undefined) {
        this.pendingDirectives.delete(id)
        clearTimeout(waiter.timer)
        if (msg.error !== undefined) {
          waiter.reject(new Error(`${msg.error.code}: ${msg.error.message ?? "error"}`))
        } else {
          waiter.resolve(msg.result)
        }
      }
      return
    }
    const method = msg.method ?? ""
    const responder = this.responders.get(method)
    const reply = responder !== undefined ? responder(msg) : this.defaultReply(method, msg)
    if (reply === null) return // silent on purpose
    const payload =
      reply.error !== undefined
        ? { jsonrpc: "2.0", id: msg.id, error: reply.error }
        : { jsonrpc: "2.0", id: msg.id, result: reply.result }
    socket.write(JSON.stringify(payload) + "\n")
  }

  private defaultReply(method: string, msg: StubMsg): StubReply | null {
    switch (method) {
      case "client.register":
        return {
          result: {
            accepted: true,
            controller_version: "0.0.0-test",
            protocol_version: 1,
            notes: [],
          },
        }
      case "ctl.auth": {
        const params = msg.params as { token?: string } | undefined
        if (params?.token === this.token) {
          return {
            result: { authorized: true, controller_version: "0.0.0-test", protocol_version: 1 },
          }
        }
        return { error: { code: -32001, message: "invalid token" } }
      }
      case "ctl.status":
        return { result: FAKE_STATUS }
      case "ctl.stop":
        return { result: { state: "STOPPING", detail: "stopping after current turn completes" } }
      case "ctl.halt":
        return {
          result: { state: "HALTED", interrupted: true, active_operations: [], detail: "halted" },
        }
      default:
        return { error: { code: -32601, message: `not found: ${method}` } }
    }
  }

  async listen(): Promise<number> {
    await new Promise<void>((r) => this.server.listen(0, "127.0.0.1", r))
    const addr = this.server.address()
    assert.ok(addr && typeof addr === "object")
    this.port = addr.port
    return this.port
  }

  async close(): Promise<void> {
    for (const w of this.pendingDirectives.values()) {
      clearTimeout(w.timer)
      w.reject(new Error("stub controller closed"))
    }
    this.pendingDirectives.clear()
    for (const s of this.sockets) s.destroy()
    this.sockets = []
    await new Promise<void>((r) => this.server.close(() => r()))
  }

  /** Every received message with the given method (requests and notifications). */
  calls(method: string): StubMsg[] {
    return this.received.filter((m) => m.method === method)
  }

  /** Currently open connections (drops as sockets close). */
  get openSockets(): number {
    return this.openCount
  }

  /** Notifications (no id) with the given method, e.g. client.event. */
  notifications(method: string): StubMsg[] {
    return this.received.filter((m) => m.method === method && m.id === undefined)
  }

  async waitForRegistered(): Promise<void> {
    const deadline = Date.now() + 5_000
    while (Date.now() < deadline) {
      if (this.calls("client.register").length >= 1 && this.sockets.length >= 1) return
      await new Promise((r) => setTimeout(r, 15))
    }
    throw new Error("timed out waiting for client.register")
  }

  /** Send a directive on the most recent connection and await its response. */
  sendDirective(method: string, params: Record<string, unknown>, timeoutMs = 5_000): Promise<unknown> {
    const socket = this.sockets[this.sockets.length - 1]
    assert.ok(socket !== undefined, "no socket connected to send a directive")
    const id = this.nextDirectiveId++
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pendingDirectives.delete(id)
        reject(new Error(`stub: no response to ${method} within ${timeoutMs}ms`))
      }, timeoutMs)
      this.pendingDirectives.set(id, { resolve, reject, timer })
      socket.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n")
    })
  }
}