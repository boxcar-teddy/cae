# Installing CAE

CAE has two parts: the **controller** (Rust, the `cae` CLI) and **client
plugins** (one per AI coding agent; OpenCode is the first). This guide covers
building and installing both. For using them together with OpenCode, see
[opencode-integration.md](opencode-integration.md).

## Requirements

| Part | Requirement |
|---|---|
| Controller | Rust toolchain (developed and tested with 1.92.0) |
| OpenCode plugin | Node.js >= 20 (for `npm install`); OpenCode >= 2.x (V2 plugin API) |
| Plugin tests (optional) | Node.js >= 23.6 (native TypeScript execution) |

CAE is pre-release: no packages are published yet. Build from source or use
a locally prepared release package.

## Build the controller

```sh
cargo build --release
```

The binary lands in `target/release/` (`cae` or `cae.exe`). Put it on your
PATH, or invoke it by full path. Verify:

```sh
cae --version
cae --help
```

Debug builds work identically (`cargo build`, `target/debug/cae`); the test
suite is `cargo test --workspace`.

## Initialize a project

In OpenCode, run `/cae-init` in the project session after installing the
plugin and CLI. Alternatively, run `cae init` in a terminal in the project
directory.

This creates the `.cae/` runtime layout (config, state, model registry, event
log), seeds an **example** model registry, and never overwrites existing
files. See [models.md](models.md) for adapting the registry to your models.

## Install the OpenCode plugin

**From a release package (the standard path):** run the installer from the
unpacked package. It installs the `cae` binary and the plugin **globally**
— into the OpenCode config directory's `plugins/` folder, so it is active
for every project — and runs `npm install` for the plugin's dependencies:

```text
# Windows (from the package root)
powershell -ExecutionPolicy Bypass -File install.ps1

# Linux / macOS
./install.sh
```

Both installers are global-only by design (one install, every project).
They add the binary directory to your user PATH automatically. Restart your
shell afterwards; on Windows, you may also need to restart the terminal app
to pick up the updated environment. Options: `-InstallDir`/`--install-dir`
(binary location), `-SkipPlugin`/`--skip-plugin`. On Linux/macOS, the installer
updates startup files for bash, zsh, fish or sh; other shells require manual
PATH configuration. Restart any running OpenCode server to load the plugin.

**Manually / from a source checkout:** copy the plugin into the OpenCode
config directory's `plugins/` subdirectory and install its dependencies:

```sh
mkdir -p ~/.config/opencode/plugins
cp -r /path/to/cae/plugins/opencode ~/.config/opencode/plugins/cae
cd ~/.config/opencode/plugins/cae
npm install
```

The config directory is `~/.config/opencode` (Windows
`C:\Users\<user>\.config\opencode\plugins\`; `$XDG_CONFIG_HOME/opencode/
plugins/` where XDG is honored). Global discovery is verified against
OpenCode 2.4.6 (2026-12-11). The controller stays per-project (each
project has its own `.cae/`); the plugin is idle where none exists.

OpenCode also supports a project-local copy (`<project>/.opencode/plugins/
cae`, discovered from the directory OpenCode is started from) — but
install it ONE way only: a global and a project-local copy both load if
both are present. Full details and caveats: `plugins/opencode/README.md`.

Verify via the OpenCode server log — the plugin logs
`[cae] plugin v<version> loaded ...` when its setup runs
(`~/.local/share/opencode/log/opencode.log`):

```sh
opencode plugin list    # plugins of the running service (package plugins)
opencode plugin check
```

The plugin needs **no configuration**: it derives the controller address and
token from the project's `.cae/controller.json` when a controller is running,
and stays idle when none is. Full plugin details (config, removal,
development): `plugins/opencode/README.md`.

## Verify the installation

Run `/cae-doctor` in OpenCode or `cae doctor` in a terminal.

`cae doctor` checks the config, files, runtime state, client connection,
protocol, capabilities, the model registry against the live client, and state
consistency. Exit codes: 0 ok, 1 warnings, 2 failures. See
[troubleshooting.md](troubleshooting.md) for what to do with its findings.

## First run

Add unchecked tasks to `TASKS.md` (copy the supplied templates as needed,
without overwriting existing files). In the OpenCode session you want CAE to
control, run `/cae-start` to authorize execution and `/cae-status` to inspect.
Use `/cae-stop` for a graceful stop or `/cae-halt` to interrupt immediately.
Results appear in a form to dismiss. The equivalent terminal commands are
`cae start`, `cae status`, `cae stop` and `cae halt`.

With the OpenCode plugin installed and an OpenCode server running the
project, the controller dispatches continuations as the agent goes idle.
See the [OpenCode guide](opencode-integration.md) for all slash commands and
session-binding details.

## Uninstall

- Controller: remove the binary; per-project data lives entirely in `.cae/`
  (delete it to remove CAE from a project).
- Plugin: delete `.opencode/plugins/cae` (or the global copy) and restart the
  OpenCode server.