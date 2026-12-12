<p align="left">
    <a href="https://cae.tedneustaedter.com">
        <img src="images/cae-logo.png" alt="CAE Logo" width="400">
    </a>
</p>

# CAE — Continuous Autonomous Execution

Why did I build CAE? AI agents are supposed to just run and do what they're told.  I find after 45m - 3h, they just stop.  They say something like "here's where things are at, next thing is <whatever>, give me the okay and I'll continue".  Has nothing to do with context, nothing to do with anything, other than the AI just decided it was time to stop.  Very annoying when I'm not at my laptop, so I built CAE.  /cae-init creates a .cae folder inside your project, /cae-start tells the CAE container to monitor progress and keep the AI going when it wants to stop, and /cae-halt (immediately) or cae-stop (when done current task) shutdown the CAE.  It's not perfect, it has flaws, but it seems to be doing it's job.  

So far I've only published and OpenCode plugin for Windows because I primarily run stuff with Qwen4 on my strix-halo machine, but I'll probably build one for Github Copilot soon for my frontier models, so stay tuned.  

CAE is a lightweight, model-independent and client-independent execution controller for
autonomous AI agents, by Ted Neustaedter (Sooke Software).

- Website: https://cae.tedneustaedter.com
- Repository: https://github.com/boxcar-teddy/cae

## The problem

AI coding agents frequently stop after completing a task or section, even when more work
remains. Instructions in AGENTS.md alone cannot fix this: a model cannot start another
inference request after its execution has ended. CAE provides a real execution mechanism —
a controller that detects when an agent stops and automatically resumes eligible work,
while the user keeps start/stop/halt/switch control.

## Layout

```text
cae/
├── crates/
│   ├── cae-core/       # execution controller core (Rust)
│   ├── cae-protocol/   # versioned client interface message types
│   └── cae-cli/        # `cae` command-line interface
├── plugins/
│   └── opencode/       # OpenCode client plugin (TypeScript)
├── templates/          # distributable AGENTS.md / CAE.md / TASKS.md / PROGRESS.md
├── specification/      # protocol, commands, states, client interface
├── docs/               # user guides and integration notes
├── scripts/            # release packaging (prepared, not published)
└── target/             # build output (git-ignored)
```

## Versioning

Calendar-versioned semver: `YYYY.M.D+build-<N>` (UTC date, month/day not
zero-padded, monotonically increasing build number). The authoritative
record is the [VERSION](VERSION) file at the repository root, refreshed on
every build and every check-in (git pre-commit hook — see
[scripts/README.md](scripts/README.md)). The date part is the crate/package
version (`cae --version` reports e.g. `cae 2026.12.11`); the build number
travels as semver build metadata.

## Quick start

Install the CAE CLI and the global OpenCode plugin using the release
installer, or build and install them from source: [installation guide](docs/installation.md).
The `cae` executable must be installed on the OpenCode server machine.
Restart the shell and any running OpenCode server after installing.

Open the project in OpenCode, then:

1. Run `/cae-init` to initialize the project. Adapt `.cae/models.toml` to
   your models and add unchecked work to `TASKS.md` (copy the supplied
   templates as needed without overwriting existing files); see the
   [OpenCode guide](docs/opencode-integration.md) for project setup.
2. Run `/cae-start` in the session CAE should control. This explicitly
   authorizes autonomous execution.
3. Use `/cae-status` to inspect, `/cae-stop` to finish the current turn, or
   `/cae-halt` to interrupt immediately. Results appear in a form to dismiss.

Other OpenCode commands: `/cae-models`, `/cae-switch <alias>`,
`/cae-cancel-switch`, `/cae-clients`, `/cae-logs [--limit N] [--after-seq N]`
and `/cae-doctor`. The CLI equivalents (`cae init`, `cae start`, etc.) also
work from the project directory. Desktop/TUI form rendering still needs
manual verification.

## Documentation

Specification (matches the implementation):

- [specification/protocol.md](specification/protocol.md) — wire protocol: transport,
  authentication, roles, all client and operator methods, error codes
- [specification/commands.md](specification/commands.md) — CAE control commands and the
  `cae` CLI, configuration reference
- [specification/states.md](specification/states.md) — execution state machine: states,
  transition table, invariants, counters and limits
- [specification/client-interface.md](specification/client-interface.md) — what a client
  plugin must implement, with a conformance checklist

User guides:

- [docs/installation.md](docs/installation.md) — build and install the controller and plugin
- [docs/opencode-integration.md](docs/opencode-integration.md) — using CAE with OpenCode
- [docs/models.md](docs/models.md) — model registration and switching
- [docs/troubleshooting.md](docs/troubleshooting.md) — diagnosing runs
- [docs/known-limitations.md](docs/known-limitations.md) — the honest inventory
- [docs/plugin-development.md](docs/plugin-development.md) — building a client plugin for a new host

Also: [docs/opencode-integration-notes.md](docs/opencode-integration-notes.md) (verified
OpenCode V2 API facts), `plugins/opencode/README.md` (plugin install and development).

## Status

Proof of concept complete and verified end-to-end against a real OpenCode
session (automatic continuation across turns, STOP, restart, HALT — see
PROGRESS.md, T-034). Pre-release: everything builds and runs from source,
packaging scripts prepare artifacts (`scripts/`), but nothing is published
and no license has been chosen yet. All tasks in TASKS.md are complete.
See PROGRESS.md for history.
