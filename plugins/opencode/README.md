# CAE OpenCode plugin

The [CAE](https://github.com/boxcar-teddy/cae) (Continuous Autonomous
Execution) client plugin for OpenCode. It connects an OpenCode session to
the project's CAE controller so the controller can resume the agent
automatically when it goes idle, while the user keeps
start/stop/halt/switch control.

Design and verified API facts: the repository's `docs/opencode-integration-notes.md`;
protocol: `specification/` (once written) and `crates/cae-protocol`.

## Status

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
operation (to revisit against a real OpenCode in T-034).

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

It advertises three capabilities: `approval_state` (permission events),
`continuation` (T-028), and `cancellation` (T-029). Model switching (T-030) and
`/cae-*` in-client commands (T-031) are not implemented yet, so the controller
keeps the client connected but dispatches nothing beyond what those capabilities
gate. Real-session acceptance: T-034.

Known limitations (to confirm in T-034 against a real OpenCode): the session
list/bus shapes are handled defensively (the generated client types vary),
`session.list` pagination is not followed beyond the first page, the
pending-approval count is tracked from events (a permission already pending when
the plugin binds is not counted until it is asked/replied again), the
continuation guard's busy/pending state is plugin-local (a controller restart
does not reset it; the live event stream re-syncs it), and cancellation cannot
explicitly clear a not-yet-started queued continuation message (the plugin
context does not expose the session inbox).

## Requirements

- OpenCode >= 2.x (V2 plugin API). V1-era plugins are not supported —
  documented limitation.
- A project initialized with CAE (`cae init`): the plugin will read the
  controller address and token from the project's `.cae/controller.json`.
- Node.js >= 20 (for installing the plugin's dependencies).

## Install (per project)

Copy or link this plugin directory into the project's plugins directory,
then install its dependencies:

```sh
# from the project root
mkdir -p .opencode/plugins
cp -r /path/to/cae/plugins/opencode .opencode/plugins/cae
cd .opencode/plugins/cae
npm install
```

OpenCode discovers plugin package directories in every `.opencode/plugins/`
directory (project and global `~/.config/opencode/plugins/`); the package's
`exports` map points at the server part (`src/index.ts`), which runs inside
the OpenCode server and serves both TUI and Desktop clients.

To make the plugin available to every project, install it globally instead:

```sh
mkdir -p ~/.config/opencode/plugins
cp -r /path/to/cae/plugins/opencode ~/.config/opencode/plugins/cae
cd ~/.config/opencode/plugins/cae && npm install
```

Verify discovery and health:

```sh
opencode plugin list
opencode plugin check
```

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
npm run typecheck  # tsc --noEmit (strict)
```

The plugin is TypeScript loaded directly by OpenCode (no build step).
Runtime code avoids hard SDK imports beyond the plugin entry point, so the
controller client and its tests stay runnable without the OpenCode SDK
(T-032 adds unit tests with a stub controller).