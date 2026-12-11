# CAE OpenCode plugin

The [CAE](https://github.com/boxcar-teddy/cae) (Continuous Autonomous
Execution) client plugin for OpenCode. It connects an OpenCode session to
the project's CAE controller so the controller can resume the agent
automatically when it goes idle, while the user keeps
start/stop/halt/switch control.

Design and verified API facts: the repository's `docs/opencode-integration-notes.md`;
protocol: `specification/` (once written) and `crates/cae-protocol`.

## Status

**Controller client (T-026).** The plugin loads inside the OpenCode server,
reads the project's `.cae/controller.json`, and maintains a resilient
connection to the CAE controller: register with token auth, reconnect with
exponential backoff, follow controller start/stop/restart (it watches the
controller file), answer the protocol's `client.ping` heartbeat, and route
controller directives through a dispatch loop (unsupported directives get
an honest `CAPABILITY_UNSUPPORTED` error — the plugin never fakes
completion).

The plugin currently advertises **no capabilities**: continuation
execution (T-028), cancellation (T-029), model switching (T-030), session
event forwarding (T-027), and `/cae-*` in-client commands (T-031) are not
implemented yet, so the controller keeps the client connected but
dispatches nothing. Real-session acceptance: T-034.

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