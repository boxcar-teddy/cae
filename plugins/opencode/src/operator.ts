/**
 * One-shot operator RPC for in-client commands (T-031).
 *
 * The controller restricts `ctl.*` commands to connections with the Operator
 * role (a client connection may only send client.event/client.report), and the
 * Operator role is granted by `ctl.auth` with the controller token. The plugin
 * already holds that token (it reads `.cae/controller.json` for the client
 * connection), so an in-client command (/cae-status, /cae-stop, /cae-halt)
 * routes to the controller by opening a short-lived connection, authenticating,
 * issuing the single `ctl.*` request, and closing — no persistent second
 * connection, no protocol change.
 *
 * This is deliberately minimal and self-contained (its own newline-delimited
 * JSON-RPC plumbing) rather than reusing ControllerClient, whose connection is
 * long-lived and speaks the client protocol (register/directives/events).
 */
import net from "node:net"

/** Where to reach the controller: port + operator token from controller.json. */
export interface CtlTarget {
  port: number
  token: string
}

interface RpcMsg {
  id?: number
  method?: string
  result?: unknown
  error?: { code?: number; message?: string }
}

const DEFAULT_TIMEOUT_MS = 10_000

/**
 * Connect, `ctl.auth`, then issue one `ctl.*` request and resolve with its
 * result. Rejects on connection error, auth failure, an RPC error, or timeout.
 * The socket is always closed before the promise settles.
 */
export function ctlRequest(
  target: CtlTarget,
  method: string,
  params: Record<string, unknown> = {},
  timeoutMs: number = DEFAULT_TIMEOUT_MS,
): Promise<unknown> {
  return new Promise<unknown>((resolve, reject) => {
    const socket = net.connect(target.port, "127.0.0.1")
    socket.setEncoding("utf8")
    let buffer = ""
    let nextId = 1
    let settled = false
    const pending = new Map<number, (msg: RpcMsg) => void>()

    const finish = (fn: () => void) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      socket.destroy()
      fn()
    }
    const timer = setTimeout(() => {
      finish(() => reject(new Error(`ctl request timed out after ${timeoutMs}ms: ${method}`)))
    }, timeoutMs)

    const send = (m: string, p: Record<string, unknown>): number => {
      const id = nextId++
      socket.write(JSON.stringify({ jsonrpc: "2.0", id, method: m, params: p }) + "\n")
      return id
    }

    socket.on("connect", () => {
      const authId = send("ctl.auth", { token: target.token })
      pending.set(authId, (msg) => {
        const authErr = msg.error
        if (authErr !== undefined) {
          finish(() => reject(new Error(`ctl.auth failed: ${authErr.message ?? "unknown"}`)))
          return
        }
        const reqId = send(method, params)
        pending.set(reqId, (msg2) => {
          const err = msg2.error
          finish(() => {
            if (err !== undefined) {
              reject(new Error(`${method} failed: ${err.message ?? "unknown"}`))
            } else {
              resolve(msg2.result)
            }
          })
        })
      })
    })

    socket.on("data", (chunk: string) => {
      buffer += chunk
      let idx = buffer.indexOf("\n")
      while (idx >= 0) {
        const line = buffer.slice(0, idx).trim()
        buffer = buffer.slice(idx + 1)
        idx = buffer.indexOf("\n")
        if (line === "") continue
        let msg: RpcMsg
        try {
          msg = JSON.parse(line) as RpcMsg
        } catch {
          continue // ignore junk
        }
        if (typeof msg.id === "number" && pending.has(msg.id)) {
          const cb = pending.get(msg.id) as (m: RpcMsg) => void
          pending.delete(msg.id)
          cb(msg)
        }
      }
    })

    socket.on("error", (err) => {
      finish(() => reject(err))
    })
    socket.on("close", () => {
      // Reached only if the connection dropped before a response; a normal
      // settle already set `settled` and destroyed the socket.
      if (!settled) {
        finish(() => reject(new Error(`connection closed before a response to ${method}`)))
      }
    })
  })
}