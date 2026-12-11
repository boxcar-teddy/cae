# CAE Wire Protocol — version 1

This document specifies the CAE client integration interface: the messages a
client plugin exchanges with the CAE controller, and the operator control
plane the CLI uses. It matches the implementation in `crates/cae-protocol`
(message types) and `crates/cae-core` (controller behavior). Where the two
could disagree, the code is authoritative and this document should be fixed.

Design principles (from the project decisions):

- **The controller owns state and decisions.** It owns the authoritative
  execution state, the task model, and the *content* of continuation prompts.
  A client plugin is a thin executor: it reports what happens and carries out
  directives; it never decides what work comes next.
- **Zero client-specific code in the core.** Everything client-shaped is
  expressed through capabilities and generic payloads.
- **Localhost only.** CAE never exposes a network service.

## 1. Transport

- **Framing**: newline-delimited JSON (NDJSON). One JSON-RPC 2.0 message per
  line, `\n` terminated. Maximum line length: **4 MiB** (`MAX_LINE` in
  `cae-core/src/gateway.rs`); longer lines close the connection.
- **Network**: TCP on a loopback address only. The controller binds
  `controller.bind` (default `127.0.0.1`) on `controller.port` (default `0` =
  ephemeral, chosen by the OS). A non-loopback bind address is rejected at
  config load (`127.*`, `localhost`, `::1` accepted).
- **Discovery**: the live controller writes `.cae/controller.json` in the
  project root:

  ```json
  {
    "pid": 3416,
    "port": 52182,
    "token": "<random per-generation token>",
    "started_at": "2026-12-11T16:20:00Z",
    "controller_version": "2026.12.11"
  }
  ```

  The file is removed when the controller exits cleanly. Clients and the CLI
  read it to find the port and authenticate. The token is fresh per controller
  generation, so a stale file from a dead controller never authenticates.
- **Bidirectional**: requests and responses flow in both directions on one
  connection. Either side may issue JSON-RPC requests; the other side answers.

## 2. Envelopes

Standard JSON-RPC 2.0 (`crates/cae-protocol/src/rpc.rs`):

```json
{"jsonrpc": "2.0", "id": 7, "method": "client.event", "params": { ... }}
{"jsonrpc": "2.0", "id": 7, "result": { ... }}
{"jsonrpc": "2.0", "id": 7, "error": {"code": -32001, "message": "invalid token"}}
```

- `params` defaults to an empty object when omitted.
- Success responses omit `error`; error responses omit `result`.
- Notifications (no `id`) are accepted from clients for `client.event` and
  `client.report`; unknown notifications are ignored.
- Unparseable lines are logged internally as parse errors; they never crash
  the controller.

### Error codes

| Code | Name | Meaning |
|---|---|---|
| -32700 | PARSE_ERROR | Line is not valid JSON |
| -32600 | INVALID_REQUEST | Structurally valid but not a valid request |
| -32601 | METHOD_NOT_FOUND | Unknown method, or wrong role for this method |
| -32602 | INVALID_PARAMS | Params failed to deserialize |
| -32603 | INTERNAL_ERROR | Controller-internal failure |
| -32001 | UNAUTHORIZED | Bad token, unauthenticated connection, or unidentified connection |
| -32002 | PROTOCOL_MISMATCH | `protocol_version` differs from the controller's |
| -32003 | STATE_CONFLICT | Command is invalid in the current execution state |
| -32004 | MODEL_NOT_FOUND | Alias not in registry, or client reports the model unavailable |
| -32005 | CAPABILITY_UNSUPPORTED | Client lacks a capability the operation requires |

## 3. Protocol versioning

`PROTOCOL_VERSION = 1` (`cae-protocol/src/lib.rs`). Bump on any incompatible
change to methods, payloads or semantics; update `specification/` in the same
change (project rule).

- The client sends its version in `client.register`; a mismatch is rejected
  with `PROTOCOL_MISMATCH` and the registration fails.
- **Hard registration failures are permanent for that controller generation**
  (client-side rule): `UNAUTHORIZED`, `PROTOCOL_MISMATCH`, `INVALID_PARAMS`,
  `METHOD_NOT_FOUND`, or `accepted: false`. A client that hits one of these
  stops retrying against the current controller (the token/port will change on
  the next `cae start` anyway); transient failures (connection refused,
  timeout, disconnect) retry with backoff.

## 4. Connection roles

Every connection starts as `Unknown`. Roles are established by one of two
authentication methods, both allowed on any connection:

- `client.register` → **Client** role (the token authenticates the
  connection).
- `ctl.auth` → **Operator (authed)** role.

Role gating (controller `on_request`):

| Connection | Allowed methods |
|---|---|
| Client | `client.event`, `client.report` (requests or notifications). Everything else → `METHOD_NOT_FOUND` ("client connections may not issue ctl.* commands") |
| Operator (authed) | all `ctl.*` methods |
| Operator (not authed) | only `ctl.auth`; everything else → `UNAUTHORIZED` |
| Unknown | only `client.register` / `ctl.auth`; everything else → `UNAUTHORIZED` |

The same token (from `.cae/controller.json`) authenticates both roles. The
CLI and in-client operator commands use Operator connections; the plugin's
event/execution path uses the Client connection. A plugin that also offers
user-facing commands opens a **one-shot Operator connection per invocation**
(connect → `ctl.auth` → single `ctl.*` → close), which keeps the role split
without extra protocol surface.

## 5. Client → controller

### 5.1 `client.register`

```json
// request params
{
  "protocol_version": 1,
  "token": "<from .cae/controller.json>",
  "client_id": "opencode",
  "client_version": "2.4.6",
  "plugin_version": "2026.12.11",
  "instance_id": "81f39126-3d76-...",
  "project_dir": "C:/code/example",
  "session_id": "ses_...",
  "session_title": "my session",
  "capabilities": {
    "continuation": true,
    "cancellation": true,
    "model_switch": true,
    "model_list": true,
    "approval_state": true,
    "in_client_commands": true,
    "task_reporting": true
  }
}
// result
{
  "accepted": true,
  "controller_version": "2026.12.11",
  "protocol_version": 1,
  "session_id": "ses_...",
  "notes": ["model availability cannot be verified (client capability missing)"]
}
```

Semantics:

- Bad token → `UNAUTHORIZED` (logged as a `security` event).
- Version mismatch → `PROTOCOL_MISMATCH`.
- Missing capabilities do **not** fail registration; each missing capability
  produces a human-readable note, and the controller degrades the
  corresponding feature (see `client-interface.md`).
- **Latest registration wins**: a new registration replaces any previously
  active client connection for the project.
- A fresh registration resets turn tracking (`busy`, `continuation_in_flight`
  → false, `pending_approvals` → 0); the client should immediately report its
  actual state (idle or started).
- After a successful registration, if the execution state is `RUNNING`, the
  controller evaluates immediately (this is what dispatches the first
  continuation after `cae start` + client connect).

`instance_id` is unique per plugin instance (process); the controller uses it
to detect stale registrations and duplicate directives.

### 5.2 `client.event`

Params flatten a tagged event (`kind`, snake_case) with its identity:

```json
{"instance_id": "...", "session_id": "ses_...", "kind": "execution_succeeded"}
```

| `kind` | Extra fields | Controller effect |
|---|---|---|
| `session_idle` | — | Evaluate the engine (dispatch / settle / complete). |
| `execution_started` | — | `busy = true`; clears `continuation_in_flight` and the accepted-turn watchdog. |
| `execution_succeeded` | — | `busy = false`; `failure_count = 0`; **evaluate the engine**. |
| `execution_failed` | `error: string?` | `busy = false`; `failure_count += 1`; **evaluate the engine**. |
| `execution_interrupted` | — | `busy = false`. If the interruption was *not* a CAE-requested halt (user took control): transition to `STOPPING`, mark for settle, evaluate. If it was a CAE halt: no-op (the halt settles from the cancel response). |
| `permission_asked` | `pending: u32` | Record pending approval count (blocks dispatch while > 0). |
| `permission_resolved` | `pending: u32` | Record remaining pending count. |
| `model_selected` | `provider_id`, `model_id` | Record a model change; confirms a pending switch when it matches the target (see §6.3). |
| `session_activity` | — | Generic activity signal (tool call, step, message); updates last-activity bookkeeping. |

**Turn-end events are the primary evaluation trigger.** Verified against
OpenCode 2.4.6 server mode (T-034): the headless event stream ends at
`session.execution.succeeded` and **never emits an idle event**. The
controller therefore evaluates at every turn-end event as well as on
`session_idle`; evaluation is idempotent (busy / in-flight / state / halt
guards), so a later or duplicate `session_idle` is a no-op. Clients must
report the three turn-end events; `session_idle` is optional and supplementary.

### 5.3 `client.report`

Optional task-lifecycle reporting (capability `task_reporting`):

```json
{"instance_id": "...", "session_id": "ses_...", "kind": "task_completed", "task": "T-001"}
```

| `kind` | Fields | Controller effect |
|---|---|---|
| `task_completed` | `task` | `last_completed_task = task`; resets `no_progress_count`; if it is the current task, clears `current_task` / attempt bookkeeping. |
| `task_blocked` | `task`, `reason` | Pushes a `client_reported` blocker for the task (the task then stops being dispatch-eligible). |
| `progress` | `note` | Resets `no_progress_count`; logged. |

Reports are advisory: the authoritative progress signal remains the TASKS.md
file content (hash change = progress).

## 6. Controller → client (directives)

Directives are JSON-RPC **requests** the controller sends on the client
connection; the client answers with a result or an error. The controller
tracks each outstanding directive with a timeout:

- `client.cancel`: `cancel_timeout_ms` (default 10 000 ms).
- everything else: `directive_timeout_ms` (default 30 000 ms).

Timeouts are accounted honestly (see each directive) and never silently
succeed. Stale responses (unknown request id) are ignored.

### 6.1 `client.continue` — automatic continuation

```json
// request params — the controller owns the prompt content; the client
// submits it verbatim, unmodified.
{
  "session_id": "ses_...",
  "prompt": "<full continuation prompt text>",
  "task": "T-001",
  "attempt": 2
}
// result
{"accepted": true, "detail": null}
```

- `prompt` is the complete instruction set for the turn (task, state context,
  file conventions, `config.continuation_prompt_extra` if set). The client
  must not rewrite, wrap, or filter it.
- `attempt` is the 1-based attempt counter for the task (retry accounting).
- `accepted: true` means the client will run a turn. The controller keeps
  `continuation_in_flight` set until `execution_started` arrives; a watchdog
  fails the turn (counts it as a failure) if no start arrives within
  `directive_timeout_ms`.
- `accepted: false` (with optional `detail`) means the turn never ran: the
  controller clears the in-flight flag and increments `failure_count`, so
  repeated rejections block the run rather than spin.
- An RPC error or timeout from the client is counted the same way (a failed
  turn). This is what makes the duplicate-continuation and stall limits work.

### 6.2 `client.cancel` — emergency cancellation

```json
// request params
{"session_id": "ses_...", "reason": "CAE HALT"}
// result
{"interrupted": true, "active_operations": [], "note": null}
```

- `interrupted`: true when the client actually interrupted something running.
- `active_operations`: operations the client could **not** cancel (empty when
  fully cancelled or nothing was running). Non-empty entries are reported
  honestly in the halt result and event log — a halt is never presented as a
  clean cancel when operations remain.
- `note`: optional human-readable explanation (e.g. partial cancellation).
- The controller waits at most `cancel_timeout_ms`; on timeout it finalizes
  the halt with "cancellation unconfirmed" — the client's late answer is then
  ignored (idempotent finalization).

### 6.3 `client.selectModel` — model activation

```json
// request params
{"session_id": "ses_...", "provider_id": "ai-box", "model_id": "Qwen4-35B-A3B", "alias": "Qwen4_Q4"}
// result
{"activated": true, "detail": null}
```

Confirmation paths (either is sufficient):

1. `activated: true` in the directive result, or
2. a `model_selected` event whose `provider_id`/`model_id` match the pending
   switch target.

On confirmation the controller moves `SWITCHING → RUNNING` (or `INACTIVE` if a
stop was requested meanwhile), records the new active model, and resumes
dispatch with a handover-aware prompt. `activated: false`, an RPC error, or a
directive timeout → `BLOCKED` with a `model_switch` blocker. **CAE never
silently substitutes a different model** — a failed switch blocks, it does not
fall back.

The client should verify the activation actually took effect before answering
(e.g. re-read the session's model) rather than answer optimistically.

### 6.4 `client.listModels` — availability snapshot

```json
// request params: {}
// result
{"models": [{"provider_id": "ai-box", "model_id": "Qwen4-35B-A3B", "name": "Qwen4 35B A3B"}]}
```

Client-specific identifiers, exactly as the client's own configuration knows
them. Used for: switch availability pre-checks (§7 `ctl.switch`),
`ctl.models` availability display, and `cae doctor`. A failing client must
return an **RPC error**, never an empty model list — an empty list would be
indistinguishable from "no models available".

### 6.5 `client.getStatus` and `client.ping` — reserved (responder-only)

Both are defined in the protocol and the reference client library answers
them, but **the controller does not initiate either in protocol version 1**.
They exist for future liveness/heartbeat use and for debugging; a client may
implement the responders without the controller ever calling them.

- `client.getStatus` → `{"busy": bool, "pending_approvals": u32, "last_activity": string?, "detail": string?}`
- `client.ping` → `{"pong": true, "instance_id": "...", "session_id": "..."?}`

## 7. Operator control plane (`ctl.*`)

All `ctl.*` methods require an authenticated Operator connection (§4).
Params/result types live in `cae-protocol/src/messages.rs`.

| Method | Params | Result | Notes |
|---|---|---|---|
| `ctl.auth` | `{token}` | `{authorized, controller_version, protocol_version}` | Establishes the Operator role. Bad token → `UNAUTHORIZED`. |
| `ctl.start` | `{model_alias?, force?}` | `StartResult` | The explicit user authorization to run. See below. |
| `ctl.stop` | `{}` | `AckResult{state, detail}` | Graceful stop at the task boundary. Idempotent. |
| `ctl.halt` | `{}` | `HaltResult` | Emergency cancellation. Never waits on the AI. |
| `ctl.status` | `{}` | `StatusResult` | Full status snapshot (§7.1). |
| `ctl.models` | `{}` | `ModelsResult` | Registry + active model + pending switch + availability (checked live against the client when it has `model_list`). |
| `ctl.switch` | `{alias}` | `SwitchResult{pending, detail}` | Queue a switch for the next task boundary. See below. |
| `ctl.cancel_switch` | `{}` | `AckResult` | Cancel an uncommitted pending switch; refuses (detail explains) when the switch is already committing; no-op when none pending. |
| `ctl.clients` | `{}` | `{connected: [ClientInfo], last_known?}` | Connected clients + last known. |
| `ctl.logs` | `{limit?, after_seq?}` | `{events: [LogEvent], last_seq}` | Controller event log (`.cae/events.jsonl`), newest last; `limit: 0` = all. |
| `ctl.doctor` | `{}` | `DoctorResult{ok, checks}` | Controller-side diagnostics; `Check{name, status: pass\|warn\|fail, detail}`. |
| `ctl.shutdown` | `{}` | `{shutting_down: true}` | Graceful controller shutdown (used by the CLI and tests). |
| `ctl.ping` | `{}` | `{pong: true, controller_version}` | Controller liveness. |

Unknown methods on an authenticated Operator connection → `METHOD_NOT_FOUND`.

### 7.1 `ctl.start` semantics

`ctl.start` is the only way into `RUNNING` from a settled state; it *is* the
explicit user authorization CAE requires (see `states.md`).

- From `HALTING` → `STATE_CONFLICT` ("cannot start while a cancellation is in
  progress").
- From `RUNNING`/`SWITCHING` → no-op success ("already RUNNING"); marks the
  run started (a resumed controller must not exit on the startup grace).
- From `STOPPING` → cancels the pending stop request, then proceeds.
- From any other state (`INACTIVE`, `HALTED`, `BLOCKED`, `COMPLETED`) →
  clears prior stop/halt requests and the halt result, resets
  `continuation_count`, `no_progress_count`, `failure_count`,
  `attempt_for_task`, sets `started_at`, transitions to `RUNNING`.
- `model_alias`: activates a registry model at start (start is a task
  boundary); unknown alias → `MODEL_NOT_FOUND`; when a capable client is
  connected and idle, the switch commits immediately.
- `force`: accepted and logged for auditability; the command itself is the
  authorization (even after `HALTED`).
- After starting, the controller evaluates immediately (dispatches the first
  continuation if a capable client is connected).

Result: `{state, tasks_total, tasks_done, next_task?, detail}`.

### 7.2 `ctl.switch` semantics

- Only an active execution (`RUNNING`/`SWITCHING`) can queue a switch;
  otherwise `STATE_CONFLICT`.
- Alias lookup is exact with a case-insensitive fallback; unknown →
  `MODEL_NOT_FOUND`.
- Availability pre-check: when the connected client has `model_list`, the
  controller asks for the model list (bounded wait) and **refuses** the switch
  (`MODEL_NOT_FOUND`) if the client reports the model unavailable. If the list
  call itself fails or times out, the switch is queued anyway (the commit-time
  confirmation is the safety net). A verified availability hint is persisted
  to the registry.
- Latest valid request wins (`pending_switch` is replaced).
- The switch commits at the next task boundary (engine evaluation); see §6.3
  for the commit/confirm flow.

### 7.3 `ctl.stop` / `ctl.halt` semantics

See `states.md` for the state-level behavior. Controller side:

- **Stop** sets `stop_requested`, cancels an *uncommitted* pending switch, and
  transitions `RUNNING`+busy → `STOPPING` (the current turn finishes; no
  cancel directive is sent) or `RUNNING`+idle → `INACTIVE`. A stop during
  `SWITCHING` waits for the switch to settle. Idempotent; the answer always
  reports the current state and a human-readable detail.
- **Halt** sets `halt_requested` (durable, flushed to disk immediately),
  subsumes stop, cancels an uncommitted pending switch, and — when execution
  was active and a cancellation-capable client with a session is connected —
  transitions to `HALTING`, sends `client.cancel` with a bounded wait, then
  finalizes to `HALTED` with an honest result (`interrupted: true/false/null`,
  `active_operations`, note). With nothing active: `HALTED` with
  `interrupted: false` ("nothing was running"). Without a client or without
  the cancellation capability: `HALTED` with an explanatory note — the halt
  still completes; it is just reported as unconfirmed rather than clean.

## 8. Shared data shapes

All types are plain serde data, snake_case on the wire, RFC 3339 UTC timestamp
strings produced by the controller. Optional fields are omitted when absent
(`skip_serializing_if`) and default when missing.

- **Capabilities** (§5.1): seven booleans; partial JSON tolerated (missing =
  false).
- **ModelRef**: `{provider_id, model_id, alias?, display_name?}`.
- **RemoteModel**: `{provider_id, model_id, name?}` (client-reported).
- **ClientInfo**: `{client_id, client_version?, plugin_version?, instance_id,
  session_id?, session_title?, project_dir, connected_at, capabilities}`.
- **Blocker**: `{id, kind, reason, task?, raised_at}`.
- **PendingSwitch**: flattened ModelRef + `{requested_at, committed}` —
  `committed: true` once the controller entered `SWITCHING`.
- **StatusResult** (`ctl.status`): `state`, `state_reason`, `state_since`,
  `stop_requested`, `halt_requested`, `client?`, `active_model?`,
  `pending_switch?`, `current_task?`, `last_completed_task?`, `tasks_total`,
  `tasks_done`, `next_task?`, `pending_commands`, `blockers`, `last_activity?`,
  `last_state_update`, `continuation_count`, `no_progress_count`,
  `failure_count`, `started_at?`, `capabilities?`.
- **LogEvent**: `{seq, at, kind, message, data?}` — the append-only
  `.cae/events.jsonl` record.
- **HaltResult**: `{state, interrupted: bool?, active_operations, detail}`.

## 9. Controller lifecycle notes

- `cae start` spawns a **detached** controller (the same executable, hidden
  `__controller` subcommand) when none is running, waits for
  `.cae/controller.json` to appear (startup timeout), then sends `ctl.start`.
- The controller exits when: state settled at `INACTIVE`/`HALTED`/`COMPLETED`
  after a run was authorized or a stop/halt was requested; `ctl.shutdown`; or
  the **startup grace** (300 s) expires without a start command (never run
  unattended without being started). `BLOCKED` does *not* exit the controller
  — it waits for an explicit decision.
- On exit the controller flushes state, appends an exit event, and removes
  `controller.json`.
- A client plugin that loses its connection retries with backoff
  (~650 ms in the reference plugin) — a settled and a transient controller are
  indistinguishable client-side, and retrying is what makes `cae start` after
  a settled exit work without restarting the client.