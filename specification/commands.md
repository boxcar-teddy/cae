# CAE Commands

Three command surfaces exist:

1. **Control commands** — short text commands (`CAE START`, `CAE HALT`, ...)
   that authorize and steer execution. Parsed by
   `cae-protocol/src/commands.rs`.
2. **The CLI** (`cae`) — the operator interface, a thin client of the
   controller. Defined by `crates/cae-cli`.
3. **OpenCode slash commands** (`/cae-*`) — in-session operator commands
   provided by the OpenCode plugin; see §3.

## 1. Control commands

Seven commands, case-insensitive, optionally surrounded by whitespace:

| Command | Meaning |
|---|---|
| `CAE START` | Enable (or resume with explicit authorization) autonomous execution. |
| `CAE STOP` | Graceful shutdown at the next task boundary. The current turn finishes; no cancellation is sent. |
| `CAE HALT` | Immediately cancel autonomous execution. Highest priority; never waits on the AI. |
| `CAE STATUS` | Report execution status. |
| `CAE MODELS` | List registered models and the current selection. |
| `CAE SWITCH <alias>` | Request a model switch at the next task boundary. |
| `CAE CANCEL SWITCH` | Cancel a pending (not yet committed) model switch. |

Parsing rules:

- The leading word must be exactly `CAE` (any case); the second word selects
  the command (any case).
- `START`/`STOP`/`HALT`/`STATUS`/`MODELS` take no argument; anything trailing
  is a parse failure.
- `CANCEL SWITCH` is the only two-word form.
- `SWITCH <alias>`: the entire remainder is the alias, case-preserved
  (aliases are case-sensitive identifiers; lookup has a case-insensitive
  fallback). The alias must be a simple identifier — ASCII letters, digits,
  `_`, `.`, `-` — so it cannot carry injection payloads into shells or paths.
  `CAE SWITCH`, `CAE SWITCH a b`, `CAE SWITCH bad;alias` all fail to parse.
- Anything else (bare `START`, `please stop`, `CAE FOO`) is **not** a command.

**Authorized channels only.** Commands may be delivered by the CLI, by
in-client user commands (e.g. `/cae-status`), or by a client's dedicated
user-input hook. AI-generated chat text and tool output must **never** be
parsed as commands — a model quoting "CAE HALT" in its reply must not be able
to stop the run.

Command semantics (state effects) are specified in `states.md`; the wire
delivery is `ctl.*` methods in `protocol.md` §7.

## 2. The CLI

```
cae [OPTIONS] <COMMAND>
```

Global options:

| Option | Meaning |
|---|---|
| `--project <DIR>` | Project directory to operate on (default: current directory). |
| `--json` | Machine-readable output (see below). |

With no subcommand, the CLI prints help (exit 0 via `--help`, non-zero usage
error otherwise).

### Exit codes

| Code | Meaning |
|---|---|
| 0 | Success (including `--help`/`--version`; `doctor`: all checks passed) |
| 1 | Error: bad usage, failed command, or `doctor` found warnings |
| 2 | `doctor`: at least one check failed |

### Output conventions

Human-readable by default. With `--json`, success payloads print to **stdout**
as JSON; errors go to **stderr** (`{"error": ...}` with `--json`,
`error: ...` otherwise) and stdout stays empty — piping `--json` output into a
JSON parser only ever sees successful payloads.

### Commands

| Command | Controller needed? | Summary |
|---|---|---|
| `cae init` | no | Lay out the project for CAE |
| `cae start` | spawns if needed | The explicit authorization to run |
| `cae status` | prefers live | Execution status |
| `cae models` | prefers live | Registry + availability |
| `cae switch <alias>` | **yes** | Queue a model switch |
| `cae cancel-switch` | no | Cancel a pending switch |
| `cae clients` | prefers live | Connected clients |
| `cae logs` | no | Controller event log |
| `cae doctor` | no | Installation diagnostics |
| `cae stop` | no | Graceful stop |
| `cae halt` | no | Emergency halt |
| `cae __controller` | internal | Hidden: the controller loop, spawned detached by `cae start` |

#### `cae init`

Creates the `.cae/` runtime layout, writes a default `config.toml`, and seeds
the example model registry (`models.toml`). **Existing files are never
overwritten.** Reports any running controller. The example registry entries
are examples only — users must adapt them; `cae doctor` verifies against the
live client.

The `.cae/` layout:

```text
.cae/
├── config.toml        # user configuration (limits, file names, bind)
├── state.json         # authoritative controller runtime state
├── models.toml        # model registry
├── handover.json      # model handover document (written on switch commit)
├── events.jsonl       # append-only event log (one JSON object per line)
├── checkpoints/       # checkpoint documents
└── controller.json    # written by the live controller: {pid, port, token, ...}
```

All files are written atomically (temp file + rename). A corrupted
`state.json` is never silently overwritten: recovery moves it aside to a
backup and starts fresh, logging the event.

#### `cae start`

The explicit user authorization CAE requires to run. If no controller is
running for the project, a detached one is spawned (the same executable in
`__controller` mode) and the CLI waits for it to become ready. Then `ctl.start`
is sent. If the start call fails after the CLI spawned the controller, the
controller is shut down best-effort (it also settles via the startup grace on
its own) — a spawned controller is never left running without a started run.

Output (human): `CAE started: RUNNING`, task counts, next task, detail.

#### `cae status`

Read-only. Prefers the live controller (`ctl.status`); with no controller,
falls back to the persisted `state.json` (clearly the persisted state). Works
before the first start (reports INACTIVE / not started).

#### `cae models`

Lists the registry (`.cae/models.toml`), the active model, and any pending
switch. With a running controller and a `model_list`-capable client, each
entry's availability is checked live against the client (`available:
true/false`; `null` when it could not be checked). A registry entry's stored
availability (`unverified` / `verified` / `unavailable`) is a hint that
survives restarts.

#### `cae switch <alias>`

Queues a model switch for the next task boundary. **Requires a running
controller and an active execution**: with no controller the CLI refuses
directly ("a model switch needs an active execution — run `cae start` first";
a queued switch with nothing to commit it at a boundary is never honored);
the controller refuses with `STATE_CONFLICT` when execution is not active.
Unknown alias or client-reported unavailability → `MODEL_NOT_FOUND`. The
switch never silently substitutes a different model; a failed commit blocks
the run (see `states.md`). The CLI's RPC timeout is 20 s because the
controller may block up to ~10 s on the availability pre-check.

#### `cae cancel-switch`

Cancels a pending (not yet committed) switch. Works with the controller
running or not: with no controller but a persisted pending switch, a
temporary controller is spawned so the cancellation is recorded durably (the
request is never silently lost), then shut down; with nothing pending it is a
documented no-op (exit 0). Refuses when the switch is already committing.

#### `cae clients`

Read-only. Connected clients (id, versions, instance, session, capabilities)
and the last known client. Prefers live; falls back to persisted state.

#### `cae logs [--limit N] [--after-seq N]`

Shows the controller event log (`.cae/events.jsonl`), newest last. `--limit 0`
(default) shows all; `--after-seq` supports polling (events with seq greater
than the given one). Read-only; works with or without a running controller
(it reads the file directly).

#### `cae doctor`

Diagnoses the CAE installation: config, files, runtime state, client
connection, protocol, capabilities, model registry vs the live client, state
consistency. Works with or without a running controller (local checks only in
that case). Exit codes: 0 ok, 1 warnings, 2 failures.

#### `cae stop`

Gracefully stops autonomous execution at the current task boundary. The
current turn finishes naturally — no cancellation directive is sent. Works
with the controller running or not:

- **Controller running**: delivered over RPC (`ctl.stop`); the controller's
  answer is reported verbatim.
- **No controller, execution already settled** (INACTIVE / HALTED /
  COMPLETED / BLOCKED, or CAE never ran here): a documented no-op, exit 0.
- **No controller but the persisted state says execution was active** (the
  controller process died): a temporary controller is spawned so the request
  is still recorded durably — a stop/halt is never silently lost — the command
  is delivered to it, and the temporary controller shuts down.

#### `cae halt`

Immediately halts autonomous execution; never waits on the AI. The controller
cancels immediately and waits only (bounded, `cancel_timeout_ms`) for the
client's cancellation response; an unresponsive client is reported as
"cancellation unconfirmed", never as success. Same with/without-controller
behavior as `cae stop` (RPC timeouts: stop 15 s, halt 25 s — the halt timeout
exceeds the controller's bounded cancel wait).

Halt output includes the honest cancellation result: `interrupted:
yes/no/—`, any `active_operations` that could not be cancelled, and notes.

### Configuration (`.cae/config.toml`)

TOML; missing fields fall back to defaults, so minimal or older configs remain
loadable.

```toml
# Top-level optional field (must appear before any [table] header):
# continuation_prompt_extra = "extra instructions appended to every prompt"

[project]
tasks_file = "TASKS.md"
agents_file = "AGENTS.md"
cae_file = "CAE.md"
progress_file = "PROGRESS.md"

[limits]
max_continuations = 500        # continuations dispatched in one run
max_duration_secs = 14400      # wall-clock limit of one run (4 h)
max_consecutive_failures = 3   # failed turns before BLOCKED
max_no_progress = 4            # idle turns without task progress before BLOCKED
max_task_attempts = 3          # attempts on one task before BLOCKED
cancel_timeout_ms = 10000      # bounded wait for a cancellation result
directive_timeout_ms = 30000   # bounded wait for any directive result
tick_ms = 100                  # decision-loop tick

[controller]
bind = "127.0.0.1"             # loopback only; non-loopback is rejected
port = 0                       # 0 = ephemeral
```

## 3. OpenCode slash commands

These user-invoked commands operate on the project associated with the
OpenCode server plugin. Their CLI equivalents have the semantics described
above:

| OpenCode command | CLI equivalent |
|---|---|
| `/cae-init` | `cae init` |
| `/cae-start` | `cae start` |
| `/cae-status` | `cae status` |
| `/cae-stop` | `cae stop` |
| `/cae-halt` | `cae halt` |
| `/cae-models` | `cae models` |
| `/cae-switch <alias>` | `cae switch <alias>` |
| `/cae-cancel-switch` | `cae cancel-switch` |
| `/cae-clients` | `cae clients` |
| `/cae-logs [--limit N] [--after-seq N]` | `cae logs [--limit N] [--after-seq N]` |
| `/cae-doctor` | `cae doctor` |

`/cae-start` selects the invoking session before starting. It refuses to
move a live controller from another session or client; stop that run and
wait for the controller to exit first. Results are displayed in a dismissible
session form, not submitted to the model. Desktop/TUI form rendering has not
been manually verified.

Status, stop and halt use authenticated controller RPC when the controller
file is available and the CLI's offline behavior otherwise. The other
commands invoke the `cae` executable without a shell, scoped to the current
project; the executable must be installed on the server machine. See
`client-interface.md` §9 and `docs/opencode-integration.md` for details.