# Troubleshooting

Start with **`cae doctor`** — it checks config, files, runtime state, client
connection, protocol, capabilities, model registry vs the live client, and
state consistency (exit 0 ok / 1 warnings / 2 failures). The controller's own
diagnostics: `cae logs` (event log) and `cae status`.

## Setup and installation

**`cae` says the project is not initialized.**
Run `cae init` in the project root. It never overwrites existing files.

**The OpenCode plugin does not load.**
- Check the OpenCode **server log** for `[cae]` lines (on this development
  machine: `~/.local/share/opencode/log/opencode.log`).
- `opencode plugin list` / `opencode plugin check` report the running
  service's plugins (most useful for config-array package plugins).
- The plugin directory must be `<project>/.opencode/plugins/cae` (project
  OpenCode is started from) or the global `~/.config/opencode/plugins/cae`
  with its `node_modules` installed (`npm install` inside the plugin
  directory). If both copies exist, both load — keep one.
- Restart the OpenCode server after install/removal.
- The plugin needs OpenCode >= 2.x (V2 plugin API) and Node.js >= 20.

**`cae start` fails or hangs.**
`cae start` spawns a detached controller and waits for it to publish
`.cae/controller.json`. If it fails, the CLI shuts the spawned controller
down best-effort (it also exits on its own after the 300 s startup grace if
never started). Check `cae logs` for controller startup errors; a second
controller for the same project is refused ("already running") — the lock is
`.cae/controller.json`.

## A run is not dispatching work

Work through these in order:

1. **`cae status`** — what state is the run in? `BLOCKED` shows the reason
   (limit reached, empty task list, repeated failure, ...). Fix the cause,
   then `cae start` (start resets the run counters).
2. **Is a client connected?** `cae clients` — the controller can only
   dispatch to a registered client. If none: is the OpenCode server running
   the project, and is the plugin loaded (see above)?
3. **Capabilities** — `cae status` / `cae doctor` show the connected client's
   capabilities. Without `continuation` the run blocks with "client does not
   support automatic continuation"; a stale plugin version may predate a
   capability (reinstall and restart the server).
4. **Tasks** — `TASKS.md` must contain at least one incomplete `- [ ]` task
   outside fenced code blocks. An empty or all-complete task list blocks or
   completes the run.
5. **Approvals** — pending user approvals pause dispatch until resolved.
6. **Session binding** — the plugin log shows the bound session
   (`[cae] bound CAE to session ...`). In a multi-session setup, set the
   plugin's `sessionId` option to a dedicated CAE session.
7. **Event log** — `cae logs` shows every dispatch, acceptance, turn event
   and state transition with timestamps.

## Stop / halt behavior

**`cae stop` did not stop immediately.**
By design: stop is graceful — the current turn finishes naturally and no new
work is dispatched (`RUNNING → STOPPING` at turn end → `INACTIVE`). It never
cancels mid-turn. Use `cae halt` for immediate cancellation.

**`cae halt` reported "cancellation unconfirmed".**
The client did not answer within `cancel_timeout_ms` (default 10 s), or could
not cancel everything. The run still settles `HALTED` (halt always
completes), and the result lists any `active_operations` that remain — check
the session yourself if operations are listed. An unresponsive client is
never reported as a clean cancel.

**`cae stop`/`cae halt` when no controller is running.**
Both work: if the persisted state says execution was active (the controller
process died), the CLI spawns a temporary controller so the request is
recorded durably, delivers the command, and shuts it down. If execution
already settled, it is a documented no-op (exit 0).

## State and persistence

**`state.json` corrupted.**
CAE never silently overwrites it: the controller moves it aside to a backup
and starts fresh (`INACTIVE`), logging the event. `cae logs` / the event log
show the recovery.

**Edits to `.cae/models.toml` seem ignored — or disappear.**
The controller loads the registry once at startup and persists availability
hints back to the file, which overwrites concurrent edits. Edit the registry
while no controller is running (or restart it after editing) — see
[models.md](models.md).

**A model switch was refused.**
- `cae models`: is the target `available`? The controller refuses up front
  when the client reports it unavailable.
- Is the registry `model_id` exactly the client's model identifier (for
  OpenCode, the model `id`)?
- Is there an active execution? Switching requires a running controller and
  an active run (`STATE_CONFLICT` otherwise).
- Did the switch **commit** and then fail? A failed commit blocks the run
  (`BLOCKED`, reason "model switch failed ...") — CAE never silently
  substitutes another model.

## Connection problems

**Plugin logs "connection refused" / controller gone.**
The controller exited (settled state, `ctl.shutdown`, or startup grace) or
crashed. The plugin retries with backoff (~650 ms); `cae start` brings a new
controller up and the plugin reconnects. A stale `.cae/controller.json` (dead
process) is harmless: connections fail, and the next `cae start` replaces it.

**Two CAE instances fighting over a project.**
One controller per project is the design (latest client registration wins,
second controller refused). Make sure only one project directory is
initialized per workspace you mean to run.

## Where things live

| What | Where |
|---|---|
| Controller event log | `.cae/events.jsonl` (`cae logs`) |
| Authoritative runtime state | `.cae/state.json` |
| Controller address/token (while running) | `.cae/controller.json` |
| Model registry | `.cae/models.toml` |
| Configuration | `.cae/config.toml` |
| Handover document (after a switch commit) | `.cae/handover.json` |
| Plugin logs | OpenCode server log, `[cae]`-prefixed |

## When in doubt

`cae doctor` → `cae logs --limit 50` → `cae status --json` → the plugin's
`[cae]` lines in the server log. Everything CAE decides is recorded in the
event log with a reason; nothing transitions silently.