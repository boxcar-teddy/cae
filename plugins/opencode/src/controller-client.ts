/**
 * ControllerClient — the plugin side of the CAE wire protocol.
 *
 * Mirrors the transport in `crates/cae-core/src/gateway.rs`: JSON-RPC 2.0,
 * newline-delimited, over a localhost TCP socket. Address and token come
 * from the project's `.cae/controller.json` (written by the live
 * controller while it runs, removed when it settles/exits).
 *
 * Responsibilities (T-026):
 *  - connect with timeout; register with token auth (`client.register`)
 *  - reconnect with exponential backoff (equal jitter, capped) on loss
 *  - watch `.cae/controller.json` for controller start/stop/restart:
 *    a changed file (pid + started_at) resets backoff; a hard register
 *    failure (bad token, protocol mismatch) stops retries until the file
 *    changes — a stale token is never retried forever
 *  - directive dispatch loop: incoming `client.continue` / `client.cancel`
 *    / `client.selectModel` / `client.listModels` / `client.getStatus`
 *    requests are routed to handlers registered via `setDirectiveHandlers`;
 *    `client.ping` (the protocol's heartbeat) is answered built-in;
 *    unsupported directives get an honest CAPABILITY_UNSUPPORTED error
 *  - event/report sending (`client.event` / `client.report` notifications)
 *
 * Deliberately NOT here (later tasks): session identity binding (T-027),
 * executing continuations (T-028), cancellation (T-029), model switching
 * (T-030), in-client commands (T-031).
 */
import net from "node:net"
import fs from "node:fs"
import path from "node:path"
import { randomUUID } from "node:crypto"

import { PROTOCOL_VERSION, RPC_ERROR } from "./protocol.ts"
import type {
  CancelParams,
  CancelResult,
  Capabilities,
  ClientEvent,
  ClientReport,
  ContinueParams,
  ContinueResult,
  ControllerInfo,
  EventParams,
  ListModelsResult,
  PingResult,
  RegisterParams,
  RegisterResult,
  RemoteStatus,
  ReportParams,
  RpcError,
  SelectModelParams,
  SelectModelResult,
} from "./protocol.ts"
import { consoleLogger, type Logger } from "./logger.ts"

const DEFAULTS = {
  connectTimeoutMs: 5_000,
  registerTimeoutMs: 10_000,
  filePollMs: 5_000,
  backoffBaseMs: 1_000,
  backoffMaxMs: 30_000,
} as const

/** A JSON-RPC error response, carrying its application code. */
export class RpcProtocolError extends Error {
  readonly code: number

  constructor(code: number, message: string) {
    super(message)
    this.name = "RpcProtocolError"
    this.code = code
  }
}

export interface ControllerClientOptions {
  /** Project root containing `.cae/` (canonical OpenCode project dir). */
  projectDir: string
  /** Plugin family, e.g. "opencode". */
  clientId: string
  clientVersion?: string
  pluginVersion?: string
  /** Unique per plugin instance; generated when omitted. */
  instanceId?: string
  capabilities: Capabilities
  /** Session this plugin serves, once known (T-027 binds it). */
  sessionId?: string
  sessionTitle?: string
  logger?: Logger
  onRegistered?: (result: RegisterResult) => void
  onDisconnected?: (reason: string) => void
  // Tunables (mostly for tests).
  connectTimeoutMs?: number
  registerTimeoutMs?: number
  filePollMs?: number
  backoffBaseMs?: number
  backoffMaxMs?: number
}

/**
 * Handlers for controller directives. A directive with no registered
 * handler is answered with CAPABILITY_UNSUPPORTED — the plugin never
 * pretends to have done something it did not.
 */
export interface DirectiveHandlers {
  "client.continue"?: (params: ContinueParams) => ContinueResult | Promise<ContinueResult>
  "client.cancel"?: (params: CancelParams) => CancelResult | Promise<CancelResult>
  "client.selectModel"?: (
    params: SelectModelParams,
  ) => SelectModelResult | Promise<SelectModelResult>
  "client.listModels"?: (
    params?: Record<string, unknown>,
  ) => ListModelsResult | Promise<ListModelsResult>
  "client.getStatus"?: () => RemoteStatus | Promise<RemoteStatus>
}

interface PendingRequest {
  resolve: (value: unknown) => void
  reject: (reason: Error) => void
  timer: NodeJS.Timeout
}

type ConnState = "idle" | "connecting" | "connected" | "fatal"

function errMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err)
}

function fileKeyOf(info: ControllerInfo): string {
  return `${info.pid}:${info.started_at}`
}

export class ControllerClient {
  private readonly opts: ControllerClientOptions
  private readonly log: Logger
  private readonly instanceId: string
  private readonly connectTimeoutMs: number
  private readonly registerTimeoutMs: number
  private readonly filePollMs: number
  private readonly backoffBaseMs: number
  private readonly backoffMaxMs: number

  private socket: net.Socket | null = null
  private buffer = ""
  private nextId = 1
  private readonly pending = new Map<number, PendingRequest>()
  private handlers: DirectiveHandlers = {}

  private state: ConnState = "idle"
  private stopped = false
  private sessionId: string | undefined
  private sessionTitle: string | undefined

  private pollTimer: NodeJS.Timeout | null = null
  private retryTimer: NodeJS.Timeout | null = null
  private backoffAttempt = 0
  /** pid:started_at of the controller file generation we last acted on. */
  private fileKey: string | null = null
  /** Generation whose register failed permanently (bad token/mismatch). */
  private fatalKey: string | null = null
  private corruptWarned = false
  /** Most recent controller.json we connected with (for session rebinds). */
  private lastInfo: ControllerInfo | null = null

  constructor(options: ControllerClientOptions) {
    this.opts = options
    this.log = options.logger ?? consoleLogger
    this.instanceId = options.instanceId ?? randomUUID()
    this.connectTimeoutMs = options.connectTimeoutMs ?? DEFAULTS.connectTimeoutMs
    this.registerTimeoutMs = options.registerTimeoutMs ?? DEFAULTS.registerTimeoutMs
    this.filePollMs = options.filePollMs ?? DEFAULTS.filePollMs
    this.backoffBaseMs = options.backoffBaseMs ?? DEFAULTS.backoffBaseMs
    this.backoffMaxMs = options.backoffMaxMs ?? DEFAULTS.backoffMaxMs
    this.sessionId = options.sessionId
    this.sessionTitle = options.sessionTitle
  }

  // -- public surface ---------------------------------------------------------

  get connected(): boolean {
    return this.state === "connected" && this.socket !== null
  }

  get connectionState(): ConnState {
    return this.state
  }

  /** The session this client is bound to, once registration supplies one. */
  get boundSessionId(): string | undefined {
    return this.sessionId
  }

  get clientInstanceId(): string {
    return this.instanceId
  }

  /** Begin watching for the controller and connecting. Idempotent-ish. */
  start(): void {
    if (this.stopped || this.pollTimer) return
    this.log.info(
      `controller client starting for ${this.opts.projectDir} (instance ${this.instanceId.slice(0, 8)}…)`,
    )
    const timer = setInterval(() => this.onPollTick(), this.filePollMs)
    timer.unref?.()
    this.pollTimer = timer
    this.onPollTick()
  }

  /** Stop watching, disconnect, and reject anything in flight. */
  stop(): void {
    this.stopped = true
    if (this.pollTimer) {
      clearInterval(this.pollTimer)
      this.pollTimer = null
    }
    if (this.retryTimer) {
      clearTimeout(this.retryTimer)
      this.retryTimer = null
    }
    const socket = this.socket
    this.socket = null
    this.state = "idle"
    if (socket) {
      socket.removeAllListeners("data")
      socket.destroy()
    }
    this.rejectAllPending("plugin shutting down")
    this.log.info("controller client stopped")
  }

  /** Replace the directive handler set (T-028..T-031 register real ones). */
  setDirectiveHandlers(handlers: DirectiveHandlers): void {
    this.handlers = handlers
  }

  /**
   * Bind (or rebind) the session this client serves. The session may only be
   * discovered after the controller connection is up (the plugin loads before
   * the user has a session), so this re-sends `client.register` on the same
   * connection with the new session_id — the controller replaces the binding
   * for this instance. If not connected yet, the id is stored and used by the
   * next registration. No-op when the binding is unchanged.
   */
  async rebindSession(sessionId: string, sessionTitle?: string): Promise<void> {
    const changed = this.sessionId !== sessionId || this.sessionTitle !== sessionTitle
    this.sessionId = sessionId
    this.sessionTitle = sessionTitle
    if (!changed) return
    this.log.info(`session binding set to ${sessionId}`)
    const socket = this.socket
    const info = this.lastInfo
    if (socket && info && this.state === "connected" && !this.stopped) {
      await this.register(socket, info)
    }
  }

  /**
   * Send a session event as a `client.event` notification. Returns false
   * (event dropped) when not connected or no session is bound yet — events
   * without session identity are meaningless to the controller.
   */
  sendEvent(event: ClientEvent): boolean {
    if (this.sessionId === undefined) {
      this.log.warn(`dropped event (no session bound yet): ${event.kind}`)
      return false
    }
    const socket = this.socket
    if (!socket || this.state !== "connected") return false
    const params: EventParams = {
      ...event,
      instance_id: this.instanceId,
      session_id: this.sessionId,
    }
    return this.writeLine(socket, { jsonrpc: "2.0", method: "client.event", params })
  }

  /** Send a task report as a `client.report` notification (T-027 wires it). */
  sendReport(report: ClientReport): boolean {
    if (this.sessionId === undefined) {
      this.log.warn(`dropped report (no session bound yet): ${report.kind}`)
      return false
    }
    const socket = this.socket
    if (!socket || this.state !== "connected") return false
    const params: ReportParams = {
      ...report,
      instance_id: this.instanceId,
      session_id: this.sessionId,
    }
    return this.writeLine(socket, { jsonrpc: "2.0", method: "client.report", params })
  }

  // -- controller.json watching -------------------------------------------------

  private onPollTick(): void {
    if (this.stopped || this.socket) return
    const info = this.readControllerInfo()
    if (!info) {
      // Controller stopped (or file unreadable): wait for it to appear.
      this.fileKey = null
      return
    }
    const key = fileKeyOf(info)
    if (key === this.fileKey) return // same generation: connected or retrying
    this.fileKey = key
    this.fatalKey = null
    this.backoffAttempt = 0
    this.state = "idle"
    this.tryConnect(info)
  }

  private readControllerInfo(): ControllerInfo | null {
    const file = path.join(this.opts.projectDir, ".cae", "controller.json")
    let text: string
    try {
      text = fs.readFileSync(file, "utf8")
    } catch {
      this.corruptWarned = false
      return null
    }
    try {
      const info = JSON.parse(text) as Partial<ControllerInfo>
      if (
        typeof info.pid !== "number" ||
        typeof info.port !== "number" ||
        info.port <= 0 ||
        info.port > 65535 ||
        typeof info.token !== "string" ||
        info.token === ""
      ) {
        throw new Error("missing or invalid pid/port/token fields")
      }
      this.corruptWarned = false
      return info as ControllerInfo
    } catch (err) {
      if (!this.corruptWarned) {
        this.corruptWarned = true
        this.log.warn(`unreadable .cae/controller.json: ${errMessage(err)}`)
      }
      return null
    }
  }

  /**
   * Current operator target (port + token) from a fresh read of
   * `.cae/controller.json`, or null if none/invalid. Used by in-client
   * commands (/cae-*) to issue one-shot `ctl.*` operator requests; a fresh
   * read (not the cached lastInfo) so a controller restart is picked up.
   */
  controllerTarget(): { port: number; token: string } | null {
    const info = this.readControllerInfo()
    return info === null ? null : { port: info.port, token: info.token }
  }

  // -- connection lifecycle ------------------------------------------------------

  private tryConnect(info: ControllerInfo): void {
    if (this.stopped || this.socket) return
    if (this.fatalKey === fileKeyOf(info)) {
      // This controller generation rejected us permanently; wait for a new one.
      return
    }
    this.fileKey = fileKeyOf(info)
    this.lastInfo = info
    this.state = "connecting"
    const socket = net.connect({ host: "127.0.0.1", port: info.port })
    socket.setNoDelay(true)
    socket.setKeepAlive(true, 15_000)
    socket.setEncoding("utf8")
    this.socket = socket
    this.buffer = ""

    let closeReason = "connection closed"
    let timedOut = false
    const connectTimer = setTimeout(() => {
      timedOut = true
      if (this.socket === socket) socket.destroy()
    }, this.connectTimeoutMs)
    connectTimer.unref?.()

    socket.on("connect", () => {
      clearTimeout(connectTimer)
      if (this.stopped || this.socket !== socket) {
        socket.destroy()
        return
      }
      void this.register(socket, info)
    })
    socket.on("data", (chunk: string) => this.onData(socket, chunk))
    socket.on("error", (err: Error) => {
      clearTimeout(connectTimer)
      closeReason = `socket error: ${errMessage(err)}`
      this.handleDisconnect(socket, closeReason)
    })
    socket.on("close", () => {
      clearTimeout(connectTimer)
      this.handleDisconnect(socket, timedOut ? "connect timed out" : closeReason)
    })
  }

  private handleDisconnect(socket: net.Socket, reason: string): void {
    if (this.socket !== socket) return // stale event from a previous socket
    this.socket = null
    this.buffer = ""
    this.state = "idle"
    this.rejectAllPending(`connection lost (${reason})`)
    this.log.info(`disconnected: ${reason}`)
    this.opts.onDisconnected?.(reason)
    if (this.stopped) return
    this.scheduleReconnect()
  }

  private scheduleReconnect(): void {
    if (this.retryTimer || this.stopped) return
    const delay = this.backoffDelay()
    this.backoffAttempt = Math.min(this.backoffAttempt + 1, 12)
    this.log.info(`reconnecting in ${Math.round(delay)}ms (attempt ${this.backoffAttempt})`)
    const timer = setTimeout(() => {
      this.retryTimer = null
      const info = this.readControllerInfo()
      if (info) this.tryConnect(info)
      // else: controller file gone — the poll tick will pick it up later
    }, delay)
    timer.unref?.()
    this.retryTimer = timer
  }

  /** Exponential backoff with equal jitter, capped at backoffMaxMs. */
  private backoffDelay(): number {
    const exp = Math.min(this.backoffAttempt, 10)
    const ceiling = Math.min(this.backoffMaxMs, this.backoffBaseMs * 2 ** exp)
    return ceiling * (0.5 + Math.random() * 0.5)
  }

  // -- registration ---------------------------------------------------------------

  private async register(socket: net.Socket, info: ControllerInfo): Promise<void> {
    const params: RegisterParams = {
      protocol_version: PROTOCOL_VERSION,
      token: info.token,
      client_id: this.opts.clientId,
      instance_id: this.instanceId,
      project_dir: this.opts.projectDir,
      capabilities: this.opts.capabilities,
    }
    if (this.opts.clientVersion !== undefined) params.client_version = this.opts.clientVersion
    if (this.opts.pluginVersion !== undefined) params.plugin_version = this.opts.pluginVersion
    if (this.sessionId !== undefined) params.session_id = this.sessionId
    if (this.sessionTitle !== undefined) params.session_title = this.sessionTitle

    let result: RegisterResult
    try {
      result = (await this.sendRequest(
        socket,
        "client.register",
        params,
        this.registerTimeoutMs,
      )) as RegisterResult
    } catch (err) {
      this.handleRegisterFailure(socket, info, err)
      return
    }
    if (this.socket !== socket || this.stopped) return // dropped mid-register

    if (!result.accepted) {
      const detail = result.notes.length > 0 ? result.notes.join("; ") : "no detail"
      this.log.error(`controller rejected registration: ${detail}`)
      this.fatalKey = fileKeyOf(info)
      this.handleDisconnect(socket, "registration rejected")
      return
    }
    if (result.session_id !== undefined && result.session_id !== null) {
      this.sessionId = result.session_id
    }
    this.state = "connected"
    this.backoffAttempt = 0
    this.log.info(
      `registered with controller v${result.controller_version}` +
        (this.sessionId === undefined ? " (session unbound)" : ` (session ${this.sessionId})`),
    )
    for (const note of result.notes) this.log.info(`controller note: ${note}`)
    this.opts.onRegistered?.(result)
  }

  private handleRegisterFailure(socket: net.Socket, info: ControllerInfo, err: unknown): void {
    if (this.socket !== socket) return
    if (err instanceof RpcProtocolError) {
      const permanent =
        err.code === RPC_ERROR.UNAUTHORIZED ||
        err.code === RPC_ERROR.PROTOCOL_MISMATCH ||
        err.code === RPC_ERROR.INVALID_PARAMS ||
        err.code === RPC_ERROR.METHOD_NOT_FOUND
      if (permanent) {
        this.log.error(
          `registration failed permanently (code ${err.code}): ${err.message}; ` +
            "not retrying this controller — waiting for a new .cae/controller.json",
        )
        this.fatalKey = fileKeyOf(info)
        this.handleDisconnect(socket, "registration rejected")
        return
      }
    }
    this.log.warn(`registration failed: ${errMessage(err)}; will retry`)
    this.handleDisconnect(socket, "registration failed")
  }

  // -- wire handling ----------------------------------------------------------------

  private onData(socket: net.Socket, chunk: string): void {
    if (this.socket !== socket) return
    this.buffer += chunk
    let idx = this.buffer.indexOf("\n")
    while (idx >= 0) {
      const line = this.buffer.slice(0, idx).replace(/\r$/, "")
      this.buffer = this.buffer.slice(idx + 1)
      if (line.trim() !== "") this.handleLine(socket, line)
      idx = this.buffer.indexOf("\n")
    }
  }

  private handleLine(socket: net.Socket, line: string): void {
    let msg: unknown
    try {
      msg = JSON.parse(line)
    } catch (err) {
      this.log.warn(`ignoring unparseable message: ${errMessage(err)}`)
      return
    }
    if (msg === null || typeof msg !== "object") {
      this.log.warn("ignoring non-object message")
      return
    }
    const m = msg as Record<string, unknown>
    if (typeof m["method"] === "string") {
      // Incoming request (a directive) — the controller only sends these to
      // registered connections, so they carry an id we must answer.
      const id = m["id"]
      if (typeof id !== "number") return // unsolicited notification: ignore
      void this.dispatchDirective(socket, id, m["method"], m["params"])
      return
    }
    // Response to one of our requests.
    const id = m["id"]
    if (typeof id !== "number") return
    const pending = this.pending.get(id)
    if (!pending) return // stale or unknown response
    this.pending.delete(id)
    clearTimeout(pending.timer)
    const err = m["error"] as RpcError | undefined
    if (err !== undefined && err !== null && typeof err.code === "number") {
      pending.reject(new RpcProtocolError(err.code, err.message ?? "unknown error"))
    } else {
      pending.resolve(m["result"])
    }
  }

  // -- directive dispatch -----------------------------------------------------------

  private async dispatchDirective(
    socket: net.Socket,
    id: number,
    method: string,
    params: unknown,
  ): Promise<void> {
    try {
      if (method === "client.ping") {
        // The protocol's heartbeat: always answer, no capability needed.
        const result: PingResult = { pong: true, instance_id: this.instanceId }
        if (this.sessionId !== undefined) result.session_id = this.sessionId
        this.respondResult(socket, id, result)
        return
      }
      // Session guard: directives must target the session we serve.
      const target = (params as { session_id?: unknown } | undefined)?.session_id
      if (
        typeof target === "string" &&
        this.sessionId !== undefined &&
        target !== this.sessionId
      ) {
        this.respondError(
          socket,
          id,
          RPC_ERROR.STATE_CONFLICT,
          `directive targets session ${target}, this plugin serves ${this.sessionId}`,
        )
        return
      }
      switch (method) {
        case "client.continue":
          await this.runHandler(socket, id, method, this.handlers["client.continue"], params)
          return
        case "client.cancel":
          await this.runHandler(socket, id, method, this.handlers["client.cancel"], params)
          return
        case "client.selectModel":
          await this.runHandler(socket, id, method, this.handlers["client.selectModel"], params)
          return
        case "client.listModels":
          await this.runHandler(socket, id, method, this.handlers["client.listModels"], params)
          return
        case "client.getStatus":
          await this.runHandler(socket, id, method, this.handlers["client.getStatus"], params)
          return
        default:
          this.respondError(socket, id, RPC_ERROR.METHOD_NOT_FOUND, `unknown directive ${method}`)
      }
    } catch (err) {
      this.respondError(socket, id, RPC_ERROR.INTERNAL_ERROR, `${method} failed: ${errMessage(err)}`)
    }
  }

  private async runHandler<T>(
    socket: net.Socket,
    id: number,
    method: string,
    handler: ((params: never) => T | Promise<T>) | undefined,
    params: unknown,
  ): Promise<void> {
    if (!handler) {
      this.respondError(
        socket,
        id,
        RPC_ERROR.CAPABILITY_UNSUPPORTED,
        `${method} is not supported by this plugin version`,
      )
      return
    }
    const result = await (handler as (p: unknown) => T | Promise<T>)(params)
    if (this.socket === socket) this.respondResult(socket, id, result)
  }

  private respondResult(socket: net.Socket, id: number, result: unknown): void {
    this.writeLine(socket, { jsonrpc: "2.0", id, result })
  }

  private respondError(socket: net.Socket, id: number, code: number, message: string): void {
    this.writeLine(socket, { jsonrpc: "2.0", id, error: { code, message } })
  }

  // -- request/response plumbing -----------------------------------------------------

  private sendRequest(socket: net.Socket, method: string, params: unknown, timeoutMs: number): Promise<unknown> {
    return new Promise((resolve, reject) => {
      if (this.socket !== socket) {
        reject(new Error("not connected"))
        return
      }
      const id = this.nextId++
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(new Error(`timed out waiting for response to ${method}`))
      }, timeoutMs)
      timer.unref?.()
      this.pending.set(id, { resolve, reject, timer })
      this.writeLine(socket, { jsonrpc: "2.0", id, method, params })
    })
  }

  private writeLine(socket: net.Socket, obj: unknown): boolean {
    if (this.socket !== socket) return false
    try {
      socket.write(JSON.stringify(obj) + "\n")
      return true
    } catch (err) {
      this.log.warn(`write failed: ${errMessage(err)}`)
      return false
    }
  }

  private rejectAllPending(reason: string): void {
    for (const [, p] of this.pending) {
      clearTimeout(p.timer)
      p.reject(new Error(reason))
    }
    this.pending.clear()
  }
}