# CAE Client Interface

What a client plugin (an integration with a specific AI coding agent) must
implement to work with the CAE controller. The wire contract itself is
specified in `protocol.md`; this document specifies **client behavior**:
what the client must do, in what order, and how it must degrade.

The reference implementation is `plugins/opencode` (TypeScript, OpenCode V2),
with a test harness in `plugins/opencode/tests` (stub controller + fake host)
that new client authors can mirror.

## 1. Principles

- **Thin client.** The controller owns the authoritative state, the task
  model, the decisions, and the *content* of continuation prompts. The client
  reports what happens in its host and executes directives. It never decides
  what work comes next, never rewrites prompts, and never keeps a second
  copy of execution state that could disagree with the controller.
- **Degrade, don't fail.** Capabilities are announced at registration;
  missing capabilities disable the corresponding controller feature (with a
  note) instead of breaking the connection.
- **Honesty over optimism.** Report what actually happened. A cancellation
  that could not fully complete reports the remaining operations; a model
  activation that was not verified is not confirmed; a failed turn is a
  failed turn.

## 2. Responsibilities

A conforming client:

1. Finds the controller (`.cae/controller.json` in the project) and connects
   over the localhost transport (`protocol.md` §1).
2. Registers with its identity, session binding and capabilities
   (`client.register`).
3. Forwards host lifecycle events as CAE events (`client.event`) — at minimum
   the three **turn-end** events.
4. Executes directives: continuation prompts, cancellations, model
   activation, model listing.
5. Optionally reports task lifecycle information (`client.report`).
6. Reconnects with backoff when the controller goes away, and shuts down
   cleanly when the plugin is disposed.

## 3. Connection and registration

- Read `.cae/controller.json` (port + token). If it does not exist, there is
  no controller for this project: stay idle (and keep checking, if the
  client's lifecycle allows — a controller may appear via `cae start` later).
- Connect, then send `client.register` with:
  - `protocol_version` — the version this plugin implements (currently 1).
    A mismatch is permanent for this controller generation: **do not retry**
    (log loudly and stop; the operator must upgrade one side).
  - `token` — from `controller.json`. `UNAUTHORIZED` is likewise permanent
    for this generation (the token is fresh per controller generation; a new
    `cae start` writes a new one — re-reading `controller.json` after a
    controller restart is the recovery path).
  - `instance_id` — unique per plugin instance/process. The controller uses
    it to spot stale registrations.
  - `session_id` / `session_title` — the session this plugin is bound to (see
    §8); may be absent if no session is bound yet.
  - `capabilities` — honest declarations (§4).
- On success, read `notes[]` (degraded features) and log them; they are the
  operator's view of what this client cannot do.
- **Latest registration wins** on the controller side: re-registering replaces
  a previous client connection. Reconnection should therefore always go
  through a fresh `client.register`.
- Immediately after registering, report the session's actual state (idle or
  execution started) so the controller's turn tracking is correct. The
  controller resets `busy`/in-flight/approvals at registration and evaluates
  immediately if a run is `RUNNING` — this is what dispatches the first
  continuation, so a client that registers without reporting a busy session
  may receive a continuation while genuinely busy. The controller's
  duplicate-continuation guards tolerate this, but honest reporting avoids
  the race (seen in the T-034 round-1 acceptance run: the plugin bound at
  `session.created` and reported idle before the user's first prompt was
  submitted).

## 4. Capabilities and degradation

| Capability | Client must | Controller degrades to |
|---|---|---|
| `continuation` | Execute `client.continue` (submit the prompt as a new turn in the bound session). | No automatic continuation is ever dispatched; a `RUNNING` run with a client lacking this blocks ("client does not support automatic continuation"). |
| `cancellation` | Execute `client.cancel` (natively interrupt active execution) and answer honestly. | `CAE HALT` still completes (→ `HALTED`) but reports "could not be interrupted natively". |
| `model_switch` | Execute `client.selectModel` and confirm only verified activation. | Switch commits block; `CAE SWITCH` is refused at commit. |
| `model_list` | Answer `client.listModels` with the host's real model inventory (RPC error on failure — never an empty list). | Availability cannot be verified; switch pre-checks are skipped. |
| `approval_state` | Report pending user approvals via `permission_asked`/`permission_resolved` events with current counts. | Approvals do not block continuation (the controller cannot see them). |
| `in_client_commands` | Offer user-facing commands routed to the controller over an authenticated Operator connection (§9). | Users must use the CLI. |
| `task_reporting` | Send `client.report` task lifecycle events (§7). | Progress is inferred from the task file only. |

Declare only what you truly implement. `Capabilities` default to false and
partial JSON is tolerated, but a false declaration that the controller relies
on produces confusing blocked runs.

## 5. Event reporting (mandatory core)

Map host lifecycle signals to CAE events (`protocol.md` §5.2). The **mandatory**
set:

- **`execution_started`** when a turn begins in the bound session.
- **`execution_succeeded`** when a turn completes successfully.
- **`execution_failed`** (with `error` when available) when a turn fails.

These three are the controller's primary dispatch/settle trigger. Verified
against OpenCode 2.4.6 server mode (T-034): the host event stream ends at
`session.execution.succeeded` and **never emits an idle event** — a client
that only forwarded an idle signal would leave every run stalled after the
first turn. Do not assume the host emits idle.

Recommended (when the host provides them):

- `execution_interrupted` — a turn was interrupted. The controller
  distinguishes user-initiated (→ stops dispatching, settles `INACTIVE`; CAE
  does not fight the user) from CAE-halt-initiated (no-op).
- `session_idle` — supplementary; the controller treats it idempotently, so
  forwarding it when available is harmless and helps hosts that do emit it.
- `permission_asked` / `permission_resolved` — with accurate pending counts.
- `model_selected` — when the session's model changes (confirms CAE switches;
  records user-driven changes).
- `session_activity` — generic activity signal (tool calls, steps); keeps
  last-activity bookkeeping fresh.

All events must carry the bound `session_id` and the plugin `instance_id`.
Events for other sessions must be filtered out (or bound to the right
instance) before forwarding.

## 6. Directive handlers

### `client.continue`

- Submit `params.prompt` **verbatim** as a new turn/prompt in the bound
  session. Do not wrap, re-order, filter, or append to it — the controller
  owns prompt content (project conventions, task context, retry accounting
  are all in that text).
- Guard against duplicates: never submit a second prompt while one is in
  flight, and never prompt a busy session. Answer `accepted: false` (with a
  `detail`) when the submission cannot happen — the controller counts this as
  a failed turn, so a chronically rejecting client blocks the run instead of
  spinning.
- Answer `accepted: true` only when the turn will actually run. The
  controller then waits (bounded) for your `execution_started` event;
  accepting and never starting fails the turn via the watchdog.

### `client.cancel`

- Natively interrupt active execution in the bound session (host-provided
  interruption primitive only — CAE never fakes cancellation).
- Answer honestly: `interrupted` (did something actually stop?),
  `active_operations` (what could **not** be cancelled — e.g. background
  operations the host cannot interrupt), `note` (explanation, e.g. partial
  cancellation). An unanswerable cancel is worse than an honest partial one:
  the controller surfaces `active_operations` to the operator.
- The controller waits at most `cancel_timeout_ms`; answer within it or the
  halt finalizes as "cancellation unconfirmed".

### `client.selectModel`

- Activate the model for the bound session using the host's model-selection
  mechanism, identified by `provider_id`/`model_id`.
- **Verify the activation took effect** before answering (e.g. re-read the
  session's model — the reference plugin polls the host API for ~2.4 s).
  Answer `activated: true` only on verification; otherwise `activated: false`
  with a `detail`. A failed switch blocks the run by design; a false
  confirmation would make CAE continue on the wrong model.
- CAE never silently substitutes a different model — never "helpfully" pick
  an available alternative.

### `client.listModels`

- Return the host's model inventory as `{provider_id, model_id, name?}` —
  client-specific identifiers exactly as the host knows them.
- On failure, return an **RPC error**. An empty list would be interpreted as
  "no models available" and could block legitimate switches.

### `client.getStatus` / `client.ping`

Responder-only in protocol version 1 (the controller does not initiate them).
Implementing them is cheap and useful for debugging; see `protocol.md` §6.5.

## 7. Task reports (optional)

With `task_reporting`, send `client.report` messages:

- `task_completed {task}` — the agent finished a task (resets the stall
  counter immediately, instead of waiting for the file hash to change).
- `task_blocked {task, reason}` — pushes a blocker; the task stops being
  dispatch-eligible.
- `progress {note}` — generic progress signal (resets the stall counter).

Reports are advisory; the authoritative progress signal remains the task file
(`TASKS.md` by convention) content.

## 8. Session binding

The controller dispatches to the session id given at registration. Binding
policy (the reference implementation's, recommended for hosts with multiple
sessions):

- **Explicit start session**: `/cae-start` selects its invoking session when
  safe; it refuses to move a live controller owned by another session or client.
- For automatic or CLI-start binding, an explicit configured session id is
  preferred.
- Otherwise prefer a **busy** session (one actively running work), else the
  **most recently updated** session.
- **Lazy bind**: bind when a session appears or starts work; re-evaluate only
  while unbound. Once bound, **stay bound** — no mid-run session switching,
  no per-turn re-listing.
- Make the binding **visible** (log it; offer a way to see/override it).

If the bound session disappears, rebind per the policy above and re-register
so the controller learns the new session id.

## 9. In-client commands (optional)

With `in_client_commands`, offer user-facing commands (e.g. `/cae-status`)
that route to the controller. Requirements:

- For direct controller operations use a **one-shot Operator connection**:
  connect → `ctl.auth`
  (same token) → single `ctl.*` request → close. Client connections may not
  issue `ctl.*` (role gating, `protocol.md` §4). Commands needing CLI
  lifecycle or offline behavior may invoke the CLI.
- Commands are invoked by the **user** only — never parse AI-generated text
  or tool output as commands.
- Present results as host-native output (the reference plugin uses a session
  form; OpenCode synthetic messages may wake the model or become input).
- Command registration failure must be **non-fatal**: the plugin still works
  without it (users fall back to the CLI).

## 10. Lifecycle

- **Reconnect**: on connection loss, retry with backoff (the reference plugin
  uses ~650 ms). A settled and a transient controller are indistinguishable
  client-side; persistent retrying is what makes `cae start` after a settled
  exit work without restarting the client.
- **Permanent failures**: `UNAUTHORIZED` / `PROTOCOL_MISMATCH` /
  `INVALID_PARAMS` / `METHOD_NOT_FOUND` at registration stop retries for that
  controller generation (§3).
- **Dispose**: stop the event subscription, close the connection, cancel
  timers. No controller-side action is needed on clean plugin shutdown.
- **Logs**: prefix all plugin output (e.g. `[cae]`) and keep it dependency-
  free where the host's runtime is constrained; log binding, registration,
  directive execution, and failures — operators debug through these logs plus
  `cae logs`.

## 11. Conformance checklist

- [ ] Discovers the controller via `.cae/controller.json`; idle when absent.
- [ ] Registers with version, token, unique instance id, session binding,
      honest capabilities; logs `notes[]`.
- [ ] Treats hard registration failures as permanent for the generation.
- [ ] Reports actual session state immediately after registration.
- [ ] Forwards `execution_started` / `execution_succeeded` /
      `execution_failed` for the bound session (mandatory core).
- [ ] Forwards idle/interruption/approval/model/activity events when the host
      provides them; filters other sessions.
- [ ] `client.continue`: verbatim prompt submission; duplicate/busy guards;
      honest `accepted`.
- [ ] `client.cancel`: native interruption; honest `interrupted` /
      `active_operations` / `note`.
- [ ] `client.selectModel`: verified activation only; never substitutes.
- [ ] `client.listModels`: real inventory; RPC error (never empty) on failure.
- [ ] Reconnects with backoff; clean dispose.
- [ ] (Optional) task reports; (Optional) in-client commands via one-shot
      Operator connections, user-invoked only, non-fatal registration.

## 12. Reference implementation

`plugins/opencode`:

| Concern | Module |
|---|---|
| Plugin setup, event loop, directive wiring | `src/index.ts` |
| Controller connection, registration, reconnect, directive dispatch | `src/controller-client.ts` |
| Host event → CAE event mapping | `src/opencode-events.ts` |
| Session binding policy | `src/session-binder.ts` |
| Continuation submission + guards | `src/continuation.ts` |
| Cancellation | (in `index.ts` directive handlers) |
| One-shot operator connection for `ctl.*` | `src/operator.ts` |
| In-client commands | `src/commands.ts` |
| Project-scoped CLI invocation | `src/cli.ts` |
| Wire types (mirror of `cae-protocol`) | `src/protocol.ts` |

Tests (`plugins/opencode/tests`, `node --test` + native TypeScript): a stub
controller serving both the client protocol and `ctl.*` (including junk/drop
simulation) plus a fake host; tests covering continuation, events, session
binding, operator RPC, commands and plugin setup.