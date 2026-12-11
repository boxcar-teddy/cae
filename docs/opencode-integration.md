# Using CAE with OpenCode

A task-oriented guide to running CAE with OpenCode. Prerequisites and
installation: [installation.md](installation.md). The authoritative behavior
reference is `specification/` (protocol, commands, states, client interface);
verified OpenCode API facts: [opencode-integration-notes.md](opencode-integration-notes.md).

## How it works

1. The **CAE controller** (spawned by `cae start`) owns the execution state
   and reads the project's `TASKS.md` as the task list.
2. The **CAE plugin** runs inside the OpenCode **server** process (it is a
   server plugin, so TUI, Desktop and headless clients all get identical
   behavior), binds one OpenCode session, and reports what happens there.
3. When the agent finishes a turn and tasks remain, the controller
   automatically submits a continuation prompt to the session — no "next" or
   "continue" from the user. The prompt instructs the agent to re-read
   `CAE.md`/`TASKS.md`/`PROGRESS.md`/`AGENTS.md` and work the next eligible
   task.
4. You keep control at all times: `cae stop` / `cae halt` (CLI), or
   `/cae-stop` / `/cae-halt` / `/cae-status` inside a session.

## Setup

1. **Install the plugin** globally (see installation.md).
2. **Initialize the project** (`/cae-init` in OpenCode or `cae init` in a
   terminal), adapt `.cae/models.toml` to your models ([models.md](models.md)),
   and add unchecked work to `TASKS.md`. Copy the supplied templates as
   needed without overwriting existing files.
3. **Make sure the OpenCode server runs the project** — the background
   service, `opencode serve`, or the TUI. The plugin loads with the server.
   Check the server log for `[cae] plugin ... loaded`.
4. **Start CAE**: `/cae-start` in the session you want CAE to control, or
   `cae start` in a terminal. The plugin registers with the controller
   (it connects when it sees `.cae/controller.json`) and the first
   continuation is dispatched as soon as the bound session is idle.

## Working with a CAE run

- **Task list**: `TASKS.md` checkboxes are the work. The AI working in the
  project marks tasks `[x]` as it completes them (its `AGENTS.md` should say
  so). A changed task list is the progress signal; `CAE.md` is the
  human-readable state the AI maintains, `PROGRESS.md` the history.
- **Status**: `cae status` (live when a controller runs), `cae logs` (event
  log), or `/cae-status` in a session.
- **Stop gracefully**: `cae stop` (or `/cae-stop`). The current turn
  finishes naturally; no new work is dispatched; the run settles `INACTIVE`.
  A stop during a busy turn settles when the turn ends.
- **Stop immediately**: `cae halt` (or `/cae-halt`). CAE cancels the active
  execution natively and reports the outcome honestly — including when the
  cancellation could not be confirmed or operations remain.
- **Resume**: `/cae-start` in the desired session (or `cae start`) again — it is the explicit authorization required
  after a stop or halt, and it resets the run counters.
- **Completion**: when every task is `[x]`, the run settles `COMPLETED` and
  the controller exits. `BLOCKED` means CAE cannot safely continue (limit
  reached, repeated failure, empty task list, ...); `cae status` shows the
  reason, and `cae start` after fixing the cause resumes.

## Sessions and binding

The plugin binds exactly one OpenCode session per project: the active one,
else the most recently updated; it binds lazily and stays bound. `/cae-start`
selects the invoking session instead. If a controller is already bound to a
different session, stop it and wait for it to exit before starting in the new
session. For CLI starts, multi-session setups can use the plugin's `sessionId`
option (see `plugins/opencode/README.md`). The bound session is logged
(`[cae] bound CAE to session ...`).

Note: a continuation prompt is an ordinary prompt in the bound session. If
you are also working in that session, your prompt and a continuation can
land in the same turn — bind CAE to a dedicated session if that matters.

## Model switching

`cae models` lists the registry with live availability; `cae switch <alias>`
queues a switch that commits at the next task boundary (the outgoing model
gets a handover document, `.cae/handover.json`); `cae cancel-switch` removes
a queued switch. CAE never silently substitutes a different model — a failed
switch blocks the run. Details: [models.md](models.md).

The corresponding OpenCode commands include `/cae-models`,
`/cae-switch <alias>`, `/cae-cancel-switch`, `/cae-clients`,
`/cae-logs [--limit N] [--after-seq N]` and `/cae-doctor`. They require
the CAE executable on the server machine. Results appear in a form to dismiss.
Form rendering in Desktop and TUI needs manual verification.

## Coexistence

- **Other plugins**: verified to coexist with DCP
  (`@tarquinen/opencode-dcp`) and tps-meter in the same server process, with
  no config changes outside the project's own `.opencode/plugins/` (T-035
  evidence in [opencode-integration-notes.md](opencode-integration-notes.md)).
  CAE adds no providers/models and does not modify your OpenCode config.
- **Client modes**: the plugin is server-side, so behavior is identical for
  headless CLI (`opencode run`), TUI and Desktop clients of a server that
  loads it. Headless CLI is machine-verified (T-034 acceptance); TUI/Desktop
  need manual verification (steps in the integration notes) — they were not
  machine-verified.
- **Headless finding**: OpenCode 2.4.6 does not emit `session.idle` in the
  server-side headless flow. CAE does not depend on it: turn-end events
  (`execution.succeeded` etc.) are the primary dispatch trigger.

## Permissions

CAE does not change OpenCode's permission policy. Continuation prompts run
with whatever permissions the server/session has (the V2 default policy
allows all actions except `.env` reads, which ask). If approvals are pending,
the controller waits (it will not dispatch over a pending approval) — report
them via the plugin's permission events when the capability is on.

## Troubleshooting

See [troubleshooting.md](troubleshooting.md). Start with `cae doctor`.