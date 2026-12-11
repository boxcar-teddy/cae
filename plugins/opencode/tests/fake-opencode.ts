/**
 * Fake OpenCode plugin context for setup-level tests (not a test file).
 *
 * Provides just enough of the plugin `ctx` surface for `setup()` to run:
 * session list/get/prompt/interrupt/switchModel/form, model.list, the
 * event subscription (a controllable channel), and command registration
 * (captured definitions). Everything the tests assert on is recorded here.
 */

import type { ResultFormInput } from "../src/commands.ts"

export interface Ev {
  type: string
  data?: Record<string, unknown>
}

/** Controllable async-iterable event channel (stands in for ctx.event.subscribe). */
export function makeEventChannel() {
  const buffer: Ev[] = []
  const waiters: Array<() => void> = []
  let closed = false
  const notify = () => {
    for (const w of waiters.splice(0)) w()
  }
  return {
    push(ev: Ev) {
      buffer.push(ev)
      notify()
    },
    close() {
      closed = true
      notify()
    },
    [Symbol.asyncIterator](): AsyncIterator<Ev> {
      return {
        async next(): Promise<IteratorResult<Ev>> {
          for (;;) {
            if (buffer.length > 0) return { done: false, value: buffer.shift() as Ev }
            if (closed) return { done: true, value: undefined }
            await new Promise<void>((res) => waiters.push(res))
          }
        },
      }
    },
  }
}

export interface CmdDef {
  name: string
  description?: string
  execute(input: { sessionID: string; prompt?: unknown; delivery?: string }): Promise<void>
}

export interface FakeCtxOptions {
  projectDir: string
  channel: ReturnType<typeof makeEventChannel>
  sessions?: Array<{ id: string; time?: { updated?: number; busy?: number } }>
  /** Failures to inject. */
  failPrompt?: boolean
  failForm?: boolean
}

export function makeFakeCtx(opts: FakeCtxOptions) {
  const added: CmdDef[] = []
  const forms: Array<{ sessionID: string; text: string }> = []
  const promptCalls: Array<{ sessionID: string; text: string }> = []
  const interruptCalls: Array<{ sessionID: string }> = []
  const sessions = opts.sessions ?? [{ id: "sess-X", time: { updated: 100 } }]

  const ctx = {
    app: { name: "opencode", version: "2.4.6-test", channel: "test" },
    location: {
      directory: opts.projectDir,
      project: { id: "p", directory: opts.projectDir, canonical: opts.projectDir },
    },
    options: {},
    session: {
      list: async (_params: unknown) => sessions,
      get: async (_input: { sessionID: string }) => ({}),
      prompt: async (input: { sessionID: string; text: string }) => {
        if (opts.failPrompt === true) throw new Error("simulated prompt failure")
        promptCalls.push({ sessionID: input.sessionID, text: input.text })
        return { id: "msg-1" }
      },
      interrupt: async (input: { sessionID: string }) => {
        interruptCalls.push({ sessionID: input.sessionID })
        return { interrupted: false }
      },
      switchModel: async (_input: unknown) => {},
      form: {
        create: async (input: ResultFormInput) => {
          if (opts.failForm === true) throw new Error("simulated form failure")
          forms.push({ sessionID: input.sessionID, text: input.fields[0].description })
          return { id: "form-1" }
        },
      },
    },
    model: {
      list: async (_input?: unknown) => ({
        location: { directory: opts.projectDir },
        data: [] as Array<Record<string, unknown>>,
      }),
    },
    event: {
      subscribe: (_subscribeOpts?: unknown) => opts.channel,
    },
    command: {
      transform: async (
        cb: (editor: { add(def: CmdDef): void }) => void,
      ): Promise<{ dispose(): Promise<void> }> => {
        cb({ add: (def) => added.push(def) })
        return { dispose: async () => {} }
      },
    },
  }
  return { ctx, added, forms, promptCalls, interruptCalls }
}