# CAE Execution States

The authoritative execution state machine, implemented in
`crates/cae-core/src/state.rs` (states + transition table),
`engine.rs` (idle evaluation → decisions) and `controller.rs` (command
handling, directive flow). Every state carries a human-readable **reason**
and timestamp, persisted with the state.

The wire format is SCREAMING_SNAKE_CASE (`INACTIVE`, `RUNNING`, ...) as used
in `state.json`, status output and logs. Parsing is case-insensitive.

Note: the `state:` line in a project's `CAE.md` is a human-readable flag for
the AI working in the project — it is **not** controller state. The
controller's authority is `.cae/state.json`.

## 1. The eight states

| State | Active? | Meaning |
|---|---|---|
| `INACTIVE` | no | Autonomous execution is disabled (never started, stopped, or settled after a stop). |
| `RUNNING` | yes | Autonomous execution is active; idle sessions are dispatched work. |
| `STOPPING` | yes | A graceful shutdown has been requested; the current turn is finishing. No new dispatches. |
| `HALTING` | no | Emergency cancellation is in progress (bounded wait for the client's cancel result). |
| `HALTED` | no | Execution has been halted; automatic resumption is disabled until an explicit start. |
| `SWITCHING` | yes | A model switch is committing (selectModel sent, awaiting confirmation). No new dispatches. |
| `BLOCKED` | no | Execution cannot safely continue (limit reached, repeated failure, blocker, empty task list). The controller stays alive awaiting an explicit decision. |
| `COMPLETED` | no | All assigned tasks have been completed and verified. |

`is_active()` (a client session may be dispatched work / the run counts as
authorized): `RUNNING`, `STOPPING`, `SWITCHING`.

`requires_explicit_restart()`: `INACTIVE`, `HALTED`.

## 2. Transition table

The complete legal-transition table (self-transitions are never legal — they
are no-ops handled by callers):

| From | → allowed |
|---|---|
| `INACTIVE` | `RUNNING` |
| `RUNNING` | `STOPPING`, `INACTIVE`, `HALTING`, `HALTED`, `SWITCHING`, `BLOCKED`, `COMPLETED` |
| `STOPPING` | `INACTIVE`, `HALTING`, `BLOCKED`, `RUNNING` |
| `HALTING` | `HALTED` |
| `HALTED` | `RUNNING` |
| `SWITCHING` | `RUNNING`, `BLOCKED`, `HALTED`, `INACTIVE` |
| `BLOCKED` | `RUNNING`, `HALTED`, `INACTIVE` |
| `COMPLETED` | `RUNNING`, `HALTED`, `INACTIVE` |

An illegal transition is a logic bug: the controller logs
`REFUSED illegal transition ...` loudly and keeps the old state rather than
corrupting the machine.

### Invariants

1. **A stop or halt is never silently reversed.** `INACTIVE` and `HALTED`
   only return to `RUNNING` through an explicit, user-authorized start
   (`CAE START` / `cae start` / `ctl.start`). No engine evaluation, event, or
   directive can restart a settled run.
2. **`HALTING` always completes**: the only exit from `HALTING` is `HALTED`.
   A failed or unconfirmed cancellation still lands in `HALTED` with an honest
   note (`interrupted: null`, "cancellation unconfirmed"); it is never
   reported as a clean cancel.
3. **Start cancels a pending stop**: `STOPPING → RUNNING` exists only via an
   explicit authorized start that clears the stop request.
4. **Halt subsumes stop**: `ctl.halt` clears `stop_requested` and cancels an
   uncommitted pending switch.
5. **Never run unattended without being started**: a controller that is never
   started exits after the startup grace (300 s).

## 3. What drives transitions

### 3.1 Explicit commands (operator)

- **`CAE START`** → from a settled state: clears stop/halt requests and the
  halt result, resets the run counters (`continuation_count`,
  `no_progress_count`, `failure_count`, `attempt_for_task`), sets
  `started_at`, transitions to `RUNNING`, then evaluates (dispatches the
  first continuation if a capable client is connected). From
  `RUNNING`/`SWITCHING`: idempotent no-op success. From `STOPPING`: clears the
  stop request, then proceeds. From `HALTING`: refused (`STATE_CONFLICT`).
- **`CAE STOP`** → sets `stop_requested`; cancels an uncommitted pending
  switch; `RUNNING` + busy/in-flight → `STOPPING` ("current turn finishing");
  `RUNNING` + idle → `INACTIVE`; during `SWITCHING` the stop waits for the
  switch to settle; idempotent in every state. The answer reports the current
  state. A stop never sends a cancel directive — the turn finishes naturally.
- **`CAE HALT`** → sets `halt_requested` (durable; flushed before the bounded
  cancel wait so observers always see `HALTING`); cancels an uncommitted
  pending switch; active execution → `HALTING` → `client.cancel` (bounded
  wait, `cancel_timeout_ms`) → `HALTED` with the honest result. Nothing
  active → `HALTED` (`interrupted: false`). No client / no session / no
  cancellation capability → `HALTED` with an explanatory note. The engine
  checks `halt_requested` before every dispatch, so queued continuations can
  never fire after a halt.
- **`CAE SWITCH <alias>`** → queues a `pending_switch` (uncommitted). It
  commits at the next task boundary: `RUNNING → SWITCHING`, the handover
  document is persisted, `client.selectModel` is sent. Confirmation
  (`activated: true` or a matching `model_selected` event) → `SWITCHING →
  RUNNING` (or `INACTIVE` if a stop arrived meanwhile) and dispatch resumes
  with a handover-aware prompt. Failure/refusal/timeout → `BLOCKED` with a
  `model_switch` blocker. CAE never silently substitutes a model.
- **`CAE CANCEL SWITCH`** → removes an uncommitted `pending_switch`; refuses
  when the switch is already committing; no-op when none is pending.

### 3.2 Engine evaluation (idle decision)

The engine evaluates on **turn-end events** (`execution_succeeded`,
`execution_failed`, `execution_interrupted`) and on `session_idle`. Turn-end
events are the primary trigger: OpenCode 2.4.6 server mode does not emit
`session_idle` at all (verified in T-034), so waiting only for idle would
stall every run after the first turn. Evaluation is idempotent — the guards
below make duplicate or late signals no-ops.

`on_idle` decision order (first match wins):

1. `halt_requested` → **no decision** (halt wins over everything).
2. `stop_requested` and state `RUNNING`/`STOPPING`: busy or continuation in
   flight → `STOPPING`; otherwise → `INACTIVE` (graceful stop settled).
3. Pending (uncommitted) switch → **commit the switch** (`SWITCHING`).
4. `busy` or `continuation_in_flight` → no decision (duplicate-idle and
   in-flight guards).
5. `pending_approvals > 0` → no decision (wait for the user).
6. No client connected → no decision. Client lacks `continuation` →
   `BLOCKED` ("connected client does not support automatic continuation").
7. TASKS.md hash bookkeeping: first observation records the hash only (not
   progress); a changed hash resets `no_progress_count` (the AI edited the
   task list = meaningful progress).
8. Task list empty/missing → `BLOCKED` ("no tasks defined").
9. All tasks complete → `COMPLETED` ("all tasks completed and verified").
10. No eligible task (every remaining task has an active blocker) →
    `BLOCKED` ("all remaining tasks are blocked").
11. Limits (→ `BLOCKED`): run duration ≥ `max_duration_secs`;
    `continuation_count` ≥ `max_continuations`; `no_progress_count` ≥
    `max_no_progress`; `failure_count` ≥ `max_consecutive_failures`.
12. Attempt bookkeeping for the next task: a new task resets
    `attempt_for_task` to 1; the same task increments it. Beyond
    `max_task_attempts` → `BLOCKED` ("task T-xxx exhausted N attempts").
13. Otherwise **dispatch** `client.continue` for the next eligible task
    (document order, skipping blocker-marked tasks) and increment
    `no_progress_count` (dispatching without a task-list change is not
    progress).

Note the ordering consequence: a pending **stop settles before completion** —
if the user stops while the last task finishes, the run settles `INACTIVE`,
not `COMPLETED` (the stop wins; verified in the T-034 acceptance run).

### 3.3 Turn outcomes

- `execution_started` → `busy = true`; clears the in-flight flag and the
  accepted-turn watchdog (the turn is genuinely running).
- `execution_succeeded` → `busy = false`; `failure_count = 0`; evaluate.
- `execution_failed` → `busy = false`; `failure_count += 1`; evaluate.
- `execution_interrupted`:
  - **User-initiated** (no CAE halt pending): the user took control →
    `RUNNING → STOPPING` + settle flag; the turn-end evaluation then settles
    `STOPPING → INACTIVE`. CAE does not fight the user.
  - **CAE-halt-initiated**: no-op here; the halt settles from the cancel
    response (`finalize_halt`).
- Directive timeouts (tick loop): a `client.continue` that times out (or is
  accepted but never starts a turn — the accepted-turn watchdog) clears the
  in-flight flag and increments `failure_count`.

### 3.4 Client disconnects

A client disconnect during `STOPPING` settles the stop (`STOPPING →
INACTIVE`, "client disconnected during stop") and marks for exit. A disconnect
during `RUNNING` leaves the run `RUNNING` with no client — evaluation simply
has nothing to dispatch until a client reconnects and registers.

## 4. Counters and limits

| Counter | Incremented | Reset |
|---|---|---|
| `continuation_count` | each dispatched continuation | explicit start |
| `no_progress_count` | each dispatch made without a TASKS.md hash change | TASKS.md hash change; `task_completed`/`progress` reports; explicit start |
| `failure_count` | failed turn, rejected continuation (`accepted: false`), continuation RPC error/timeout, dispatch failure | successful turn; explicit start |
| `attempt_for_task` | redispatch of the same task | new task (→ 1); `task_completed` report for the current task (→ 0); explicit start (→ 0) |

Limits (defaults in `.cae/config.toml`, see `commands.md`):
`max_continuations` 500, `max_duration_secs` 14400,
`max_consecutive_failures` 3, `max_no_progress` 4, `max_task_attempts` 3.
Exceeding any of them transitions to `BLOCKED` with the specific reason.

`BLOCKED` is deliberate: the controller keeps running (it does not exit),
records a blocker, and waits. Recovery is an explicit decision — fix the
cause and `CAE START` (resets counters and returns to `RUNNING`), or
`CAE STOP`/`CAE HALT` to settle.

## 5. Settling and controller exit

A transition **into** `INACTIVE`, `HALTED`, or `COMPLETED` marks the
controller for exit when the run was ever started or a stop/halt was
requested (a never-started controller sitting at `INACTIVE` does not exit on
that basis — the startup grace governs it). On exit the controller flushes
state, appends the exit event, and removes `.cae/controller.json`.

`BLOCKED` does not exit: a blocked run is waiting for a human decision, and
the controller must stay reachable to receive it.

## 6. Persistence

The state is persisted to `.cae/state.json` (schema version 1) whenever it
goes dirty — including immediately before any bounded cancel wait, so
observers never miss `HALTING`. The persisted document includes: state,
reason, timestamps, stop/halt request flags, models (active/previous/pending
switch), client info (current + last known), turn tracking (`busy`,
`continuation_in_flight`, `pending_approvals`), task tracking (`current_task`,
`last_completed_task`, `tasks_md_hash`, counters), `started_at`/`halted_at`,
last activity, the halt result record, blockers, and the controller info of
the writer.

Recovery: a controller started against a persisted `RUNNING`/`STOPPING`/
`SWITCHING` state resumes it (the run stays authorized; `CAE START` marks it
started so the startup grace does not fire). A corrupted `state.json` is moved
aside to a backup and a fresh `INACTIVE` state is created, with the event
logged — CAE never silently pretends a corrupted state was fine.