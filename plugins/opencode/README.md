# CAE OpenCode plugin

The [CAE](https://github.com/boxcar-teddy/cae) (Continuous Autonomous
Execution) client plugin for OpenCode. It connects an OpenCode session to
the project's CAE controller so the controller can resume the agent
automatically when it goes idle, while the user keeps
start/stop/halt/switch control.

Design and verified API facts: the repository's `docs/opencode-integration-notes.md`;
protocol: `specification/protocol.md` and `specification/client-interface.md`
(the client contract), mirrored by `src/protocol.ts`.

## Status

**In-client commands.** `/cae-init`, `/cae-start`, `/cae-status`,
`/cae-stop`, `/cae-halt`, `/cae-models`, `/cae-switch <alias>`,
`/cae-cancel-switch`, `/cae-clients`, `/cae-logs [--limit N] [--after-seq N]`
and `/cae-doctor` operate on the current project, without sending commands
through the model. The `cae` executable must be installed on the server
machine; the standard install location is also checked if it is not on the
server's PATH. `/cae-start` uses the session where it was invoked. If another
session has a controller, stop it and wait for it to exit before starting here.

The status, stop and halt commands normally route **directly to the
controller**. The controller gates `ctl.*` commands
behind operator authentication (`ctl.auth` with the controller token), which
the plugin holds from `.cae/controller.json`; each command opens a short-lived
operator connection (`operator.ts`), authenticates, issues the single request,
and closes; when no controller file is available, they use the CLI's offline
behavior. Other commands invoke the CLI without a shell. Results are displayed
in a session form that must be dismissed; they are not synthetic messages
queued for the model. Commands read the controller
target fresh on every invocation, so a controller restart is picked up; with no
controller running they say so honestly.

**Model selection (T-030).** A `client.selectModel` directive switches the
bound session via `ctx.session.switchModel`, then **confirms** the switch
against the session's own model reference (`ctx.session.get`) before reporting
`activated` — the controller treats `activated:true` as authoritative, so a
switch that never shows up is reported as not confirmed rather than silently
trusted. `client.listModels` snapshots available models via `ctx.model.list`
for the controller's availability check (`cae models` / `cae switch`); a listing
failure surfaces as an RPC error (the controller then reports
`availability_checked:false` / skips the switch pre-check) instead of being
mistaken for "no models available". Model identity uses the model's `id` — the
same field `switchModel` and the session's model reference key on — so a listed
model is the one a switch can activate.

**Cancellation (T-029).** A `client.cancel` directive interrupts the bound
session's active execution via `ctx.session.interrupt` (the native cancellation
mechanism; `resume` is deliberately not set, so a CAE halt never resumes
afterwards). Results are reported honestly: `interrupted` mirrors what OpenCode
returns (`false` means nothing was running); anything that cannot be confirmed
cancelled is listed in `active_operations` with an explanatory `note` rather
than silently swallowed. One known gap: the plugin context does not expose the
session inbox, so a continuation message that was submitted but not yet started
cannot be cancelled explicitly — if the guard tracks active work while OpenCode
reports nothing running, that discrepancy is surfaced as an unconfirmed
operation (remains a known limitation — see `docs/known-limitations.md`).

**Continuation execution (T-028).** The plugin now executes continuations: a
`client.continue` directive submits the controller's structured prompt (built
by `cae-core::prompt::build_continuation_prompt`, which instructs the agent to
re-read CAE.md/TASKS.md/PROGRESS.md/AGENTS.md and work the next eligible task)
into the bound session via `ctx.session.prompt`. A **duplicate-continuation
guard** (`continuation.ts`) is the last line of defence before a prompt is
submitted into a live session, preventing (a) a double prompt when a second
directive arrives before `execution.started` is observed, and (b) interrupting
the user by prompting a session that is already busy. The guard is driven by
the bound session's live CAE events plus a bind-time busy seed; a submitted
continuation that never sees `execution.started` expires after 45s (above the
controller's 30s directive-timeout watchdog) so one lost event cannot wedge CAE.

**Event forwarding + session identity (T-027).** The plugin binds exactly one
OpenCode session — the controller will not dispatch continuations without a
concrete `session_id`, and the plugin runs server-side where it sees every
project session. It auto-binds to the project's active session, else the most
recently updated one; binds lazily (the session may not exist when the plugin
loads); stays bound once set. An explicit override is available via plugin
config `sessionId` (`opencode.json(c)` `plugins` options) for multi-session
setups. It forwards session events to the controller as CAE events, filtered to
the bound session: `session.idle`, `session.execution.{started,succeeded,failed,
interrupted}`, `permission.{asked,replied}` (with a pending-approval count),
`session.model.selected`, and curated activity signals (step/tool lifecycle).
High-frequency per-token events are deliberately not subscribed. It reports the
session's current state right after registering.

It advertises six capabilities: `approval_state` (permission events),
`continuation` (T-028), `cancellation` (T-029), `model_switch` and `model_list`
(T-030), and `in_client_commands` (T-031). Task reporting (`task_reporting`)
is not implemented yet, so the controller keeps the client connected but
dispatches nothing beyond what those capabilities gate. Real-session
acceptance: T-034.

Known limitations (T-034 acceptance is complete — see the repo PROGRESS.md;
items marked *unverified against a real OpenCode* were not exercised by the
acceptance run): the session list/bus shapes are handled defensively (the
generated client types vary) — confirmed working in real sessions;
`session.list` pagination is not followed beyond the first page, the
pending-approval count is tracked from events (a permission already pending when
the plugin binds is not counted until it is asked/replied again), the
continuation guard's busy/pending state is plugin-local (a controller restart
does not reset it; the live event stream re-syncs it), cancellation cannot
explicitly clear a not-yet-started queued continuation message (the plugin
context does not expose the session inbox), and model-switch confirmation relies
on `ctx.session.get` reflecting the new model within a ~2.4s window (and model
availability matching assumes CAE registry `model_id`s equal OpenCode model
`id`s) — model switching was not exercised by the acceptance run. The
`/cae-*` command names follow the OpenCode docs' bare-name convention.
Form creation and dismissal, `/cae-init`, `/cae-start` and session binding
were checked against an isolated OpenCode 2.4.6 server; form rendering in
Desktop and TUI still needs manual verification.

## Requirements

- OpenCode >= 2.x (V2 plugin API). V1-era plugins are not supported —
  documented limitation.
- A project initialized with CAE (`/cae-init` or `cae init`): the plugin will read the
  controller address and token from the project's `.cae/controller.json`.
- Node.js >= 20 (for installing the plugin's dependencies).

## Install

**The standard install is GLOBAL** — one install, every project. The
release package ships installers that do exactly this (`install.ps1` /
`install.sh` at the package root: they install the `cae` binary and copy
this plugin into the OpenCode config directory's `plugins/` folder, then
run `npm install`). Manually, the same thing is:

```sh
mkdir -p ~/.config/opencode/plugins
cp -r /path/to/cae/plugins/opencode ~/.config/opencode/plugins/cae
cd ~/.config/opencode/plugins/cae && npm install
```

The config directory is `~/.config/opencode` (Windows:
`C:\Users\<user>\.config\opencode`; on systems honoring XDG it is
`$XDG_CONFIG_HOME/opencode`). A plugin package directory placed there is
discovered for **every** project — verified 2026-12-11 with a sandboxed
`XDG_CONFIG_HOME` against OpenCode 2.4.6 (`loading plugin ... plugins/cae`
in the server log). The controller stays per-project: the plugin reads each
project's own `.cae/controller.json` and is idle where none exists.

OpenCode loads the package's `exports` map (`src/index.ts` here — the
server part, which serves both TUI and Desktop clients); the package needs
its dependencies installed (`npm install` inside the plugin directory;
Node.js >= 20). After installing or removing, restart the OpenCode
server/service (config directory changes under watch reload automatically,
but a fresh install should be picked up by a restart to be safe).

### Per project (alternative — not what the installers do)

```sh
# from the project root — start OpenCode from the project directory
mkdir -p .opencode/plugins
cp -r /path/to/cae/plugins/opencode .opencode/plugins/cae
cd .opencode/plugins/cae
npm install
```

Project-local discovery scans the directory OpenCode is started from
(verified: passing the project only as a directory argument did not
discover its `.opencode/plugins/` in `run --standalone` mode).

**Install it one way only.** If a plugin exists both globally and
project-local, OpenCode loads **both** copies (verified) — the duplicate
`/cae-*` commands and controller client are at best redundant. When
updating CAE, re-run the package installer (it replaces the global copy)
or re-copy to whichever location you use and re-run `npm install`.

### Verify

The definitive check is the OpenCode **server log**: the plugin logs
`[cae] plugin v<version> loaded (OpenCode <ver>) for <project>` when its
setup runs (log file: `~/.local/share/opencode/log/opencode.log`; for the
background service, `opencode service` commands or that file).
`opencode plugin list` / `opencode plugin check` report the plugins of the
running (managed) service — they are most useful for config-array package
plugins; directory plugins are confirmed via the server log line above.

## Configure

OpenCode passes plugin options from the `plugins` array in
`opencode.json(c)` to the plugin via `ctx.options`. The CAE plugin
currently needs **no configuration** — it derives everything it needs from
the project (`.cae/controller.json`) and from OpenCode itself.

CAE-specific options (if any are added) will be documented here and read
via `ctx.options`. Example of the mechanism (not CAE-specific):

```jsonc
// opencode.jsonc
{
  "plugins": ["..."],
}
```

> Note: do not disturb existing OpenCode configuration. The CAE plugin is
> additive: it registers no providers, no models, and does not modify the
> `plugins` array of an existing config.

## Remove

Delete the plugin directory (and its `node_modules`):

```sh
rm -rf .opencode/plugins/cae          # per project
rm -rf ~/.config/opencode/plugins/cae # global
```

If an OpenCode server is running, restart it to unload the plugin:

```sh
opencode service restart
```

(`opencode plugin remove` is for registry-installed plugins listed in the
config `plugins` array; this plugin is installed by directory and is not
in that array.)

## Development

```sh
npm install        # once
npm run typecheck  # tsc --noEmit (strict; covers src and tests)
npm test           # node --test tests/ (unit + stub-controller integration)
```

The test suite (`tests/`) runs the real plugin code against a stub TCP
controller and a fake OpenCode context: guard semantics, event mapping,
session binding, the controller client's message handling (registration,
directive dispatch, session guard, honest errors, reconnect/fatal semantics),
the one-shot operator RPC, the `/cae-*` commands, and setup-level integration.
It needs **Node >= 23.6** (native TypeScript execution — the same mechanism
OpenCode uses to load the plugin); the package itself targets Node >= 20.

The plugin is TypeScript loaded directly by OpenCode (no build step).
Runtime code avoids hard SDK imports beyond the plugin entry point, so the
controller client and its tests stay runnable without the OpenCode SDK.