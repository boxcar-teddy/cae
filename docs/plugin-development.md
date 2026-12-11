# Client Plugin Development Guide

CAE's client integration is a thin plugin per AI coding agent. This guide is
for building a plugin for a **new** host (or adapting the OpenCode one).

**The contract is specified, not discovered:**

- [`specification/client-interface.md`](../specification/client-interface.md) —
  what a client must do: registration, capabilities and degradation, mandatory
  event reporting, directive handler requirements, session binding, lifecycle,
  and a conformance checklist.
- [`specification/protocol.md`](../specification/protocol.md) — the wire
  contract: transport, roles, every method and payload, error codes, timeout
  and watchdog semantics.
- [`crates/cae-protocol/src/`](https://github.com/boxcar-teddy/cae/tree/main/crates/cae-protocol/src) — the Rust message
  types (the wire truth; `messages.rs` is the payload catalogue).

## Architecture to mirror

The reference implementation is [`plugins/opencode/`](https://github.com/boxcar-teddy/cae/tree/main/plugins/opencode)
(TypeScript, OpenCode V2). Its structure separates cleanly into host-specific
and host-independent parts — keep that split in a new plugin:

| Module | Concern | Host-specific? |
|---|---|---|
| `protocol.ts` | Mirror of the CAE wire types | No |
| `controller-client.ts` | Connection, registration, reconnect/backoff, directive dispatch loop, fatal-vs-retry semantics | No |
| `opencode-events.ts` | Host event → CAE event mapping (pure functions) | Yes (pure mapper) |
| `session-binder.ts` | Which host session to bind (policy + defensive mapping) | Mostly |
| `continuation.ts` | Duplicate-continuation guard (busy/pending state, expiry) | Mostly |
| `operator.ts` | One-shot Operator connection for `ctl.*` (auth → single request → close) | No |
| `commands.ts` | In-client user commands | Yes |
| `index.ts` | Plugin entry: wiring, event subscription, directive handlers, disposal | Yes |

Key design rules (from the project decisions):

1. **The controller owns state, decisions and prompt content.** Never rewrite
   `params.prompt` of a continuation; never keep a competing state machine.
2. **Report turn-end events first.** `execution_started` /
   `execution_succeeded` / `execution_failed` are the controller's primary
   dispatch trigger — some hosts never emit an idle event (OpenCode 2.4.6
   headless does not; see T-034 findings in
   [opencode-integration-notes.md](opencode-integration-notes.md)).
3. **Degrade via capabilities, never via errors.** Announce honestly what you
   implement; the controller adapts.
4. **Be honest in directive results.** Unverified model activations are not
   confirmed; partial cancellations list what remains; a failing model list is
   an RPC error, never an empty list.

## Development workflow

1. **Scaffold** the plugin package for your host (entry point exporting the
   plugin definition; no build step required — OpenCode loads TypeScript
   directly, and most hosts can load a bundled JS entry).
2. **Port the host-independent modules** (`protocol.ts`,
   `controller-client.ts`, `operator.ts`) with minimal changes; they contain
   no host API usage beyond sockets.
3. **Implement the host adapters**: event mapping (pure functions over your
   host's event stream), session binding, continuation submission,
   cancellation, model selection/listing, and (optionally) user commands over
   a one-shot Operator connection.
4. **Test without the host**: the OpenCode plugin's test suite
   ([`plugins/opencode/tests/`](https://github.com/boxcar-teddy/cae/tree/main/plugins/opencode/tests)) runs the real
   plugin code against a **stub TCP controller** (serving both the client
   protocol and `ctl.*`, with per-method responders and wire-junk/drop
   simulation) and a **fake host context**. Mirror this: a stub controller
   lets you test guard semantics, registration failure classes, directive
   handling and reconnect behavior deterministically; run each scenario
   multiple times for stability.
5. **Verify against the real host** before claiming support: run an actual
   session through `cae init` → plugin install → `cae start` → observe
   continuations, STOP, HALT. The T-034 acceptance run
   (`C:\code\sooke-software\cae-acceptance` pattern: dedicated host server,
   trivial tasks, evidence recorded in the project's `.cae/`) is the template.
   A plugin verified only against fakes must be described as such.

## Protocol versioning

Implement the version in `specification/protocol.md` (currently 1). A version
mismatch is a **permanent** registration failure for that controller
generation — do not retry-loop on it. When the protocol changes, the Rust
side bumps `PROTOCOL_VERSION` and updates `specification/`; mirror the new
types in your `protocol.ts`.

## Checklist

Before calling a new client plugin done, walk the conformance checklist at
the end of `specification/client-interface.md`, then verify against the real
host and record the evidence (commands + outcomes) in the project's
PROGRESS.md — including what was **not** verified.