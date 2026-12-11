<p align="left">
    <a href="https://cae.tedneustaedter.com">
        <img src="images/cae-logo.png" alt="CAE Logo" width="400">
    </a>
</p>

# CAE — Continuous Autonomous Execution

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
├── docs/               # integration notes and guides
├── examples/
├── scripts/
└── tests/              # cross-crate integration tests
```

## Quick start

```text
cargo build --release        # build cae CLI
cae init                     # initialize CAE in a project
# install plugins/opencode into the project's .opencode/plugins/ (see plugin README)
cae start                    # begin autonomous execution
cae status                   # inspect
cae stop                     # graceful shutdown at task boundary
cae halt                     # immediate cancellation
```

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

Also: [docs/opencode-integration-notes.md](docs/opencode-integration-notes.md) (verified
OpenCode V2 API facts), `plugins/opencode/README.md` (plugin install and development).

## Status

Proof of concept in progress. See TASKS.md and PROGRESS.md.
