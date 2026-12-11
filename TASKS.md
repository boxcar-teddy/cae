# CAE — Tasks

Ordered implementation tasks for CAE itself. Format: `- [ ]` incomplete, `- [x]` complete (verified).
The CAE controller parses this file to find the next incomplete task. Do not mark a task complete
without verification. Subtasks are indented.

## 1. Foundation

- [x] T-001 Create Cargo workspace with crates cae-protocol, cae-core, cae-cli; verify `cargo build` succeeds
- [x] T-002 Write cae-protocol message types (JSON-RPC 2.0 envelopes, client interface methods, capability negotiation, protocol version constant); unit-test serde round-trips
- [x] T-003 Implement cae-core state machine (INACTIVE, RUNNING, STOPPING, HALTING, HALTED, SWITCHING, BLOCKED, COMPLETED) with validated transitions, persisted reasons; unit-test every legal and illegal transition
- [x] T-004 Implement persistent runtime store (`.cae/` dir: config.toml, state.json, models.toml, handover.json, events.jsonl, checkpoints/, controller.json, controller.lock) with atomic writes and corruption recovery; unit-test
- [x] T-005 Implement configuration and model registry loading/merging (defaults + user config), including example Qwen4 aliases; unit-test
- [x] T-006 Implement TASKS.md parsing (checkbox tasks, IDs, completion state, content hashing for progress detection); unit-test
- [x] T-007 Implement event log (events.jsonl append, rotation cap) and status aggregation; unit-test

## 2. Controller runtime

- [x] T-008 Implement controller TCP listener (127.0.0.1, token auth, newline-delimited JSON-RPC) with single-controller lock file; integration-test two controllers cannot both bind
- [x] T-009 Implement client gateway trait + registration/capability negotiation flow; integration-test with simulated client
- [x] T-010 Implement continuation decision engine: on session idle, check halt/stop flags, pending approvals, busy/duplicate-idle guards, retry and stall limits, remaining tasks; dispatch continuation prompt with next task context; integration-test with simulated client
- [x] T-011 Implement CAE STOP semantics (graceful: finish current turn, no new task, cancel pending switch, STOPPING->INACTIVE); integration-test
- [x] T-012 Implement CAE HALT semantics (immediate: record independently, cancel queued continuations, request client cancellation, report result, HALTED, no auto-restart); integration-test incl. halt during active execution and halt with queued continuation
- [x] T-013 Implement CAE STATUS / CAE MODELS reporting (no side effects on execution); integration-test
- [x] T-014 Implement model switch flow: validate against registry + client model list, pending selection (latest valid wins), task-boundary commit, handover persistence, client activation, confirm, resume; failure -> BLOCKED; integration-test success, failure, cancel-switch, stop-while-pending
- [x] T-015 Implement execution limits and protections: max continuations, max duration, consecutive-no-progress stall detection, repeated-failure detection -> BLOCKED with reason; integration-test
- [x] T-016 Implement COMPLETED detection (all tasks verified complete) and explicit-restart-only rules after stop/halt; integration-test
- [x] T-017 Implement session recovery: controller restart reconciles persisted states (RUNNING resumes on client reconnect; STOPPING->INACTIVE; HALTING->HALTED unconfirmed); integration-test
- [x] T-018 Implement graceful shutdown of the controller process itself (flush state, release lock)

## 3. CLI

- [x] T-019 Implement `cae init` (create .cae/, config, model registry, lock check; optionally install OpenCode plugin into project `.opencode/plugins/`); verify against a temp project
- [x] T-020 Implement `cae start` (launch controller if needed, explicit authorization, resume or fresh start); verify with simulated client
- [x] T-021 Implement `cae stop`, `cae halt` (work with controller running or not; halt never waits on AI); verify
- [x] T-022 Implement `cae status`, `cae models`, `cae switch <alias>`, `cae cancel-switch`, `cae clients`, `cae logs`; verify output incl. `--json` machine-readable mode
- [x] T-023 Implement `cae doctor` (config, files, runtime state, client connection, protocol compatibility, capabilities, model registry vs client, state consistency); meaningful exit codes
- [x] T-024 CLI exit codes and human/machine error output conventions applied across all commands

## 4. OpenCode plugin

- [x] T-025 Plugin package skeleton (package.json with @opencode/plugin, tsconfig, src layout, README install/config/remove docs); type-checks
- [x] T-026 Plugin controller client: connect/reconnect with backoff, token auth, heartbeat, directive dispatch loop
- [x] T-027 Plugin event forwarding: session.idle, session.execution.*, permission.asked/replied, session.model.selected, session activity; session identity (project dir + session ID) registration
- [x] T-028 Plugin continuation execution via ctx.session.prompt with structured CAE continuation prompt (reads AGENTS/CAE/TASKS/PROGRESS); duplicate-continuation guard
- [x] T-029 Plugin cancellation via ctx.session.interrupt with honest result reporting (interrupted true/false, unsupported operations reported)
- [x] T-030 Plugin model selection via ctx.session.switchModel + confirmation; availability check via ctx.model.list
- [x] T-031 Plugin in-client commands (/cae-status, /cae-stop, /cae-halt) routed to controller directly, not through the model
- [x] T-032 Plugin unit tests (message handling, guards) with a stub controller

## 5. Integration and acceptance

- [x] T-033 Simulated-client integration suite in Rust covering the full spec test matrix (idle->continue, multi-task, stop mid-task, halt mid-inference, halt mid-tool, queued-continuation halt, duplicate idle, concurrent commands, disconnect/reconnect, restart recovery, corrupted state, unauthorized commands, unsupported capabilities, multiple projects)
- [x] T-034 Acceptance PoC with a real OpenCode session: test project with several tasks, cae init, plugin installed, model selected, CAE START, automatic continuation across tasks without user "next"/"continue", CAE STOP mid-task, restart, CAE HALT, no further dispatch, no auto-restart. Record evidence in PROGRESS.md
- [x] T-035 Verify coexistence with DCP plugin and existing OpenCode config (no config damage); verify Desktop vs TUI behavior and document findings

## 6. Documentation and packaging

- [x] T-036 Specification documents (protocol.md, commands.md, states.md, client-interface.md) matching implementation
- [x] T-037 User documentation: README, installation, OpenCode integration guide, model registration, client plugin development guide, troubleshooting, known limitations
- [x] T-038 Distributable templates (AGENTS.md, CAE.md, TASKS.md, PROGRESS.md) verified by using them in the acceptance project
- [x] T-039 Release packaging scripts for Windows/Linux/macOS (cargo build --release, plugin bundle) - prepared, not published (publication requires explicit authorization)
- [x] T-040 Project versioning: calendar-versioned semver `YYYY.M.D+build-<N>` in a VERSION file, refreshed on every build and every check-in (update-version scripts + git pre-commit hook)
- [x] T-041 One-command release build scripts (release.ps1 / release.sh): version refresh + tests + packaging, SEMVER enforced in every release file - prepared, not published
- [x] T-042 Global plugin install investigated and verified (OpenCode config-dir plugins/ discovery); docs updated with verified facts + caveats - no CAE code change
- [x] T-043 Release package installers (install.ps1 / install.sh): one-command install of the cae binary + OpenCode plugin, GLOBAL by design; release rebuilt with installers; install.ps1 verified by a real run, install.sh logic-verified under git bash (isolated home)
- [x] T-044 Distribution link integrity: package ships images/ + scripts/README.md; source-only doc links made absolute; all 27 relative links in the package verified to resolve
- [x] T-045 Add installer binary directories to PATH by default and instruct users to restart their shell
- [x] T-046 Expose public CAE commands in OpenCode and start in the invoking session
- [x] T-047 Align release documentation and command specifications with OpenCode slash commands