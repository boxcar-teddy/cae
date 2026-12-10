# AGENTS.md — CAE project instructions

Instructions for AI coding agents working on the CAE repository (Continuous Autonomous Execution,
by Ted Neustaedter / Sooke Software).

## Project

CAE is a model-independent, client-independent execution controller for autonomous AI agents.
Rust core (`crates/cae-core`, `crates/cae-protocol`, `crates/cae-cli`), TypeScript OpenCode plugin
(`plugins/opencode`). See README.md and specification/ for the design.

## Working rules

1. Read `CAE.md` (current execution state), `TASKS.md` (task list) and `PROGRESS.md` (history)
   before starting work.
2. Work on the next incomplete task in `TASKS.md` (top-down order). One task at a time.
   Mark a task `[x]` only after it is implemented AND verified (build/test run, or documented
   manual verification). Never mark placeholder work as complete.
3. Update `PROGRESS.md` with what was done, decisions made, and verification evidence.
4. Update `CAE.md` at every task boundary: state, current/next task, model, blockers, timestamp.
5. Build and test before finishing a task: `cargo build`, `cargo test` for Rust changes.
6. Respect CAE control commands if present in your instructions or session
   (CAE START / STOP / HALT / STATUS / MODELS / SWITCH / CANCEL SWITCH). A HALT or STOP
   recorded by the controller stops work at the current task boundary; never override it
   by editing CAE.md or TASKS.md.
7. Do not push to remotes, publish packages, create releases, or choose a software license
   without explicit user authorization.
8. Preserve existing user configuration (especially OpenCode config, models, DCP plugin).
   Do not modify llama.cpp configuration.
9. Keep changes scoped to the current task; do not expand scope without authorization.
10. If blocked, record the blocker in CAE.md and PROGRESS.md, then move to the next independent
    eligible task if one exists.

## Code conventions

- Rust: `cargo fmt` + `cargo clippy` clean; errors via thiserror/anyhow; no unnecessary
  dependencies; public items documented.
- TypeScript (plugin): strict mode, no runtime dependency on the OpenCode SDK beyond type-only
  imports where practical (see plugins/opencode/README.md).
- Tests live with the code (`#[cfg(test)]`, `tests/`) or in `plugins/opencode/tests/`.
- Protocol changes must bump the protocol version in cae-protocol and update specification/.

## Verification expectations

- Every Rust task: `cargo test --workspace` passes.
- Plugin tasks: `npm run typecheck` and `npm test` in plugins/opencode pass.
- Integration/acceptance claims require an actual run; record commands and outcomes in PROGRESS.md.
- An integration test that only used a simulated client must not be described as verified
  against the real client.