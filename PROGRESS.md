# CAE — Progress log

Chronological record of implementation work, decisions and verification evidence.
Newest entries at the bottom.

---

## 2026-12-10 — Project start

- Inspected repository: only `website/` (PHP landing page + logo) existed; no commits; remote points
  to Bitbucket (GitHub mirror target per spec: https://github.com/boxcar-teddy/cae). Remote left unchanged.
- Verified toolchain: Rust 1.92.0, Node 26.13.0, npm 11.20.0, OpenCode v2.4.6.
- Researched OpenCode V2 plugin API (docs: /docs/plugins, /docs/build/plugins, /build/plugins/server,
  OpenAPI reference). Findings recorded in `docs/opencode-integration-notes.md`. Key facts:
  - V2 plugins: `Plugin.define({ id, setup(ctx) })` from `@opencode/plugin` (npm, latest 2.5.1).
  - Continuation: `ctx.session.prompt({ sessionID, text, delivery })`.
  - Cancellation: `ctx.session.interrupt({ sessionID, resume:false })` -> `{ interrupted }`.
  - Model switch: `ctx.session.switchModel({ sessionID, model:{providerID,id} })`.
  - Idle/turn events: `session.idle`, `session.execution.started|succeeded|failed|interrupted`,
    `permission.asked|replied`, `session.model.selected` via `ctx.event.subscribe`.
  - In-client commands: `ctx.command.transform` (executor runs server-side, independent of the model).
  - Auto-discovery: project `.opencode/plugins/<dir>` loads without touching global config
    (coexists with DCP, which stays in global config).
  - Verified ai-box model identifiers in `~/.config/opencode/opencode.jsonc`:
    `Qwen4-35B-A3B`, `Qwen4-35B-A3B-UD-Q8_K_XL`, `Qwen4-35B-A3B-BF16` (BF16 identifier confirmed).
- Architecture decisions (see PROGRESS "Decisions" below and specification/ once written):
  - D1 Transport: newline-delimited JSON-RPC 2.0 over TCP on 127.0.0.1, token auth via
    `.cae/controller.json`; localhost-only; transport hidden behind a trait so it is replaceable.
  - D2 Roles: Rust controller (cae-core) owns authoritative state and decisions; OpenCode plugin is
    a thin client executing directives (continue/cancel/switch) and forwarding events. Core has no
    OpenCode-specific code.
  - D3 Task model: TASKS.md checkbox parsing defines tasks, boundaries and progress; CAE.md remains
    AI-maintained human-readable state; state.json is controller-owned authority.
  - D4 Controller lifetime: `cae start` launches the controller (spawns detached if not running)
    and sends the start command; controller exits after reaching INACTIVE/HALTED/COMPLETED
    (state flushed), so nothing runs unattended indefinitely.
  - D5 V1 OpenCode plugins are not supported by the CAE plugin (targets V2, OpenCode >= 2.x).
- Created TASKS.md with the full ordered task list (T-001..T-039).
- Next: T-001 workspace scaffold.
- T-001 done: Cargo workspace (cae-protocol, cae-core, cae-cli) builds (`cargo build --workspace`, 15.8s).
- T-002 done: cae-protocol complete — JSON-RPC 2.0 envelopes + app error codes, capability
  negotiation struct, all client directive and ctl.* payload types, case-insensitive command
  parser (alias case preserved; fixed a bug the tests caught where uppercasing destroyed alias
  case). 15 unit tests pass (`cargo test -p cae-protocol`).
- Note: the CAE website (index.php + cae-logo.png) now lives in the separate sibling project
  `C:\code\sooke-software\cae-website` (own git repo). It is preserved and not part of this repo.

## 2026-12-10 — Controller runtime complete (T-003..T-018, T-033)

Log entries for T-003..T-006 were recorded late (tasks verified and checked in TASKS.md earlier the
same day, before the PROGRESS log caught up). Summary of that earlier work, then this session's:

- T-003 state machine: 8 states, validated transition table (incl. STOPPING->RUNNING so an
  authorized start cancels a graceful stop; HALTING exits only to HALTED). Full-matrix tests.
- T-004 persistent store: `.cae/` layout, atomic writes (tmp+rename with Windows delete-then-rename
  retry), events.jsonl append/rotate/torn-line skip, controller.json, checkpoints, handover.json,
  corruption recovery (backup + fresh state + recovery event).
- T-005 config.toml + models.toml registry: defaults + user overrides, seeded example Qwen4 aliases
  (Qwen4_Q4 / Qwen4_Q8 / Qwen4_BF16 -> verified ai-box identifiers), fuzzy lookup, validation.
- T-006 TASKS.md parser: checkboxes, ids (T-001a style), subtasks, code-fence skipping, sections,
  completion state + content hash for progress detection.
- cae-protocol v1 completed: all client-directive payloads (RegisterParams, ContinueParams,
  CancelParams, SelectModelParams, ListModelsResult, ClientEvent/ClientReport tagged enums),
  ctl.* payloads (StartResult, AckResult, ModelsResult, SwitchResult, DoctorResult, ...), app error
  codes (UNAUTHORIZED, PROTOCOL_MISMATCH, MODEL_NOT_FOUND, STATE_CONFLICT, ...). 15 tests.

This session — controller, gateway and the simulated-client integration suite:

- T-008 gateway transport (`crates/cae-core/src/gateway.rs`): newline-delimited JSON-RPC 2.0 over
  TCP 127.0.0.1; per-connection reader thread feeding one shared mpsc inbox; non-blocking listener;
  write-mutex serialization; close/drop shuts the socket both ways. Single-controller enforcement in
  `Controller::prepare` (dial the recorded port; refuse if live). Integration test:
  `second_controller_on_same_project_is_refused`.
- **Windows transport bug found and fixed**: `SO_RCVTIMEO` expiry surfaces as WSAETIMEDOUT (10060)
  -> Rust `ErrorKind::TimedOut`, *not* `WouldBlock` (the Unix/EAGAIN behavior). The reader loop only
  continued on `WouldBlock`, so after 250ms of idle every reader thread died — this caused silent
  "connection closed" failures in tests (and would hit real clients). Now `TimedOut` is treated as a
  poll timeout like `WouldBlock`. Root-caused via instrumented test run + events.jsonl forensics.
- T-009/T-010 controller decision loop (`crates/cae-core/src/controller.rs`, ~1700 lines): inbox
  dispatch, client registration (token + protocol version + capabilities), `ctl.auth`, event
  handling mapped onto the pure engine, directive correlation (pending map keyed by
  (conn_id, req_id)), bounded nested `wait_for_result` that keeps processing the inbox (so HALT
  during a synchronous wait is handled). Engine: duplicate-idle guard, approvals gate, stall/failure
  counters (fixed: `no_progress_count` was never incremented; task-hash reset only on an actual
  change, not first observation), attempt bookkeeping, switch commit, COMPLETED detection.
- **Persistence-before-ack**: command responses now flush dirty state before the response is sent
  (`respond_ok`/`respond_err`), and `cmd_halt` flushes HALTING before the bounded cancel wait —
  observers never see a stale state.json behind an ack, and HALTING is observable on disk.
- **continuation_in_flight semantics fixed**: an accepted `client.continue` no longer clears the
  in-flight flag (accepted != started). It clears on `execution.started`, rejection, directive
  error, timeout, or disconnect; a watchdog in `tick_timeouts` fails the turn if an accepted
  continuation never starts within the directive timeout (no silent deadlock). This is what makes
  duplicate-idle deduplication correct across the accept->start gap.
- T-011..T-016 verified by integration tests: graceful stop (incl. stop cancels uncommitted pending
  switch), halt (active execution, queued continuation, unresponsive client -> honest "unconfirmed"
  reporting, no auto-restart, start refused during HALTING), status/models reporting with live
  availability check, model switch (success with handover.json persisted before commit, failure ->
  BLOCKED with no silent substitution, cancel-switch, switch-to-unavailable refused with
  MODEL_NOT_FOUND), limits (repeated failures, stall detection).
- T-017 restart recovery: `prepare` now reconciles unfinished persisted states — HALTING -> HALTED
  (cancellation explicitly unconfirmed, halt_result recorded), STOPPING -> INACTIVE (stop cleared),
  SWITCHING -> BLOCKED (an unconfirmed switch must never silently resume; operator must verify
  models and start explicitly). Persisted HALTED/RUNNING behave as before (explicit start required /
  resumes on client reconnect). Three reconciliation tests + the existing restart test.
- T-018 graceful shutdown: `finalize` flushes state, logs exit reason, releases controller.json,
  closes connections; verified by every test's `ctl.shutdown` + controller-exit waits.
- State serialization fix: `ExecutionState` now serializes SCREAMING_SNAKE_CASE ("RUNNING") on the
  wire (was serde's default "Running"), matching state.json/status/logs.
- T-033 simulated-client suite (`crates/cae-core/tests/controller_sim.rs`, 29 tests): a `SimClient`
  (registers, forwards events, answers directives, configurable behavior incl. hung-cancel) and an
  `Operator` (ctl.auth + ctl.* calls) drive the real controller end-to-end. Covers: idle->continue,
  multi-task progression, COMPLETED + controller self-exit, stop mid-task, halt mid-execution,
  halt-with-queued-continuation, duplicate idle, approvals, switch at boundary (handover + resume
  prompt), switch failure/cancel/unavailable, capability gaps, limits, disconnect/reconnect,
  restart recovery + reconciliation, corrupted state, unauthorized access, protocol mismatch,
  two-projects independence, start-during-HALTING refusal.
- Note: these tests use a *simulated* client; they do not constitute verification against a real
  OpenCode session (that is T-034).
- Verification: `cargo test --workspace` — 122 tests pass (78 cae-core lib, 29 controller_sim,
  15 cae-protocol); `cargo fmt --all` clean; `cargo clippy --workspace --all-targets` clean.
- Next: T-019..T-024 (cae-cli), then the OpenCode plugin (T-025..T-032), then real acceptance (T-034).

## 2026-12-10 — CLI phase begins (T-019)

- T-019 done: `cae init`. Restructured cae-cli into a lib+bin crate (`src/lib.rs` exposes
  `cli`/`commands` + `run`/`dispatch`; `src/main.rs` is a thin `process::exit(cae_cli::run())`) so
  commands are integration-testable without shelling out. clap derive skeleton with global
  `--project <DIR>` (default ".") and `--json` flags.
- `cae init` behavior: canonicalize the project dir; detect a running controller (lock check via
  `.cae/controller.json` + dial); `ensure_layout()`; write default `config.toml` only when absent
  (never overwrite user config); seed `models.toml` example aliases only when absent; append an
  `init` event only when no controller is running (events.jsonl single-writer rule). Human and JSON
  output; exit code 0.
- The optional "install OpenCode plugin into `.opencode/plugins/`" part of T-019 is deferred to
  T-025: the plugin package does not exist yet, so there is nothing to install. Everything else in
  T-019 is implemented and verified.
- Verification: 3 new integration tests (`crates/cae-cli/tests/cli_init.rs`) — fresh init creates
  layout+config+registry (config parses, `Qwen4_Q4` alias seeded), re-init is idempotent and
  preserves a user-modified config byte-for-byte, JSON mode runs cleanly. Also verified by hand
  against a temp project (fresh, idempotent, `--json`). `cargo test --workspace`: 125 pass;
  `cargo fmt` + `cargo clippy --workspace --all-targets` clean.
- Next: T-020 (`cae start` — launch detached controller if needed, then `ctl.start`).

## 2026-12-10 — `cae start` (T-020)

- T-020 done: `cae start`. New `operator` module in cae-cli: reads
  `.cae/controller.json`, dials the loopback controller, `ctl.auth`, then `ctl.*`
  calls (`call`/`call_typed`); plus `controller_running`, `wait_for_controller`
  (also watches the spawned child so an early controller death fails fast),
  `try_shutdown` (best-effort cleanup).
- `cae start` behavior: canonicalize project; if no controller running, spawn a
  detached one (`cae --project <dir> __controller`, Windows DETACHED_PROCESS |
  CREATE_NEW_PROCESS_GROUP, null stdio) and wait for readiness (30s); then send
  `ctl.start` — the explicit user authorization. If the start call fails after
  we spawned, best-effort `ctl.shutdown` so we never leave an unauthorized
  controller running. Hidden `__controller` subcommand runs
  `Controller::prepare` + `run()` (the detached controller loop).
- **Bug found and fixed (resume path)**: `cmd_start`'s `Running | Switching`
  branch returned "already RUNNING" *before* setting `run_ever_started`, so a
  controller restarted against a persisted RUNNING state exited after the 300s
  startup grace despite an authorized run. Now the branch marks the run started
  (and baselines `run_started`). Regression test `resumed_start_survives_
  startup_grace` (controller_sim): verified to FAIL without the fix (controller
  exits on grace; `ctl.ping` gets connection-closed) and PASS with it. To keep
  it fast, the startup grace is now an injectable field
  (`Controller::set_startup_grace`, test hook; default unchanged at 300s).
- **Bug found and fixed (prompt formatting)**: the continuation prompt's step
  list embedded literal step numbers next to computed ones ("{}2. Next task"),
  producing doubled numbering ("3.2. Next task", "4.3. Implement", ...) whenever
  the task had a section. Fixed the format strings; new unit test
  `steps_are_numbered_exactly_once` asserts each step number appears exactly
  once (and no ".N." doubling).
- Test-harness lesson: a failed CLI test once orphaned its detached controller
  (no shutdown after panic), which hung the shell command. Tests now hold a
  `ControllerGuard` (Drop = best-effort `ctl.shutdown`), so no assertion can
  leak a controller process.
- CLI integration tests (`crates/cae-cli/tests/cli_start.rs`, 4 tests, driving
  the real `CARGO_BIN_EXE_cae` binary): fresh start spawns controller + RUNNING;
  second start is idempotent (same pid/port, "already RUNNING"); start resumes a
  persisted RUNNING run with a new controller process; and a started controller
  drives a minimal simulated client end-to-end: idle -> `client.continue` for
  T-001, TASKS.md updated as a real agent would, idle -> `client.continue` for
  T-002 — autonomous progression with no user input in between.
- Also verified by hand: `cae start` on a temp project prints the human report
  ("CAE started: RUNNING / tasks: 0 of 2 complete, next: T-001 / running;
  waiting for client connection"), writes controller.json, and a second start
  reports "already RUNNING".
- Verification: `cargo test --workspace` — 131 tests pass (79 cae-core lib,
  30 controller_sim, 15 cae-protocol, 3 cli_init, 4 cli_start); `cargo fmt` +
  `cargo clippy --workspace --all-targets` clean.
- Next: T-021 (`cae stop`, `cae halt`).

## 2026-12-10 — `cae stop` / `cae halt` (T-021)

- T-021 done. Both commands work **with the controller running or not**:
  - Controller running → deliver `ctl.stop` / `ctl.halt` over RPC and report the
    controller's answer verbatim (`AckResult` / `HaltResult`).
  - No controller + execution already settled (INACTIVE / HALTED / COMPLETED /
    BLOCKED, or never started / never initialized) → a documented no-op, exit 0.
    Distinct notes for "initialized but never started" vs "has not been run here".
  - No controller but persisted state says execution was active (the controller
    died) → spawn a **temporary** controller so the request is still recorded
    durably (`cae halt` must never be silently lost), deliver the command, then
    best-effort `ctl.shutdown` so nothing lingers.
- `cae halt` never waits on the AI: the controller cancels immediately and only
  waits (bounded, `cancel_timeout_ms`) for the client's cancellation response; an
  unresponsive client is reported as "cancellation unconfirmed", never as success.
  The halt RPC call timeout (25s) is deliberately longer than the default
  10s cancel timeout so the honest outcome always reaches the CLI.
- Stop semantics: graceful at the task boundary. With no client connected the
  stop completes immediately (RUNNING -> INACTIVE) and the controller settles and
  exits on its own; with an active turn it transitions to STOPPING and finishes
  the current turn. `ctl.stop` also cancels an uncommitted pending model switch.
- Refactor: moved `spawn_detached` + `STARTUP_TIMEOUT` from `commands/start.rs`
  into `operator.rs` (shared by start/stop/halt); added `util::display_path`
  (shared by init/start/stop_halt) to drop the duplicated path helper.
- **Bug found and fixed — detached-controller stdout handle leak**: when
  `cae start` runs with stdout connected to a pipe (`cae start | tool`, or any
  output-capturing harness), Rust's `Command` spawns the controller with
  `bInheritHandles = TRUE`, so the controller inherited the spawner's inheritable
  stdout pipe handle — unused (its stdio is NUL) but open — and kept the pipe's
  write end alive after `cae start` exited. Any pipeline consumer then never saw
  EOF and hung until the controller terminated (reproduced: `cae start | Out-Null`
  blocked >90s; killing the controller unblocked it instantly). Fix:
  `operator::clear_inheritable_std_handles` clears `HANDLE_FLAG_INHERIT` on the
  spawner's stdin/stdout/stderr (kernel32 `SetHandleInformation`) before spawning.
  After the fix the piped smoke test completes in seconds with 0 leftover procs.
- CLI integration tests: `tests/common/mod.rs` now holds the shared helpers
  (temp_project, cae_exe, init_project, controller_info, state_name, start,
  run_cae, shutdown_controller, wait_until_stopped, kill_controller,
  ControllerGuard); `cli_start.rs` refactored onto them + a new
  `detached_controller_does_not_inherit_stdout_pipe` regression test (spawns
  `cae start` with a piped stdout, asserts the pipe reaches EOF while the
  controller is still running). New `tests/cli_stop_halt.rs` (9 tests): fresh /
  uninitialized no-ops; stop-while-running -> INACTIVE + controller self-exit;
  halt-while-running -> HALTED (+ `--json` shape); stop/halt with a dead
  controller (taskkill) -> temporary controller records it and exits; halt after
  graceful stop is a no-op; stop-then-start resumes.
- Verification: `cargo test --workspace` — 141 tests pass (79 cae-core lib,
  30 controller_sim, 15 cae-protocol, 3 cli_init, 5 cli_start, 9 cli_stop_halt);
  `cargo fmt` + `cargo clippy --workspace --all-targets` clean. Hand smoke of the
  full stop/halt lifecycle on a temp project (fresh no-op -> start -> stop ->
  start -> halt -> halt no-op) ends HALTED with no leftover controller.
- Next: T-022 (`cae status`, `cae models`, `cae switch`, `cae cancel-switch`,
  `cae clients`, `cae logs`, incl. `--json`).

## 2026-12-10 — Reporting and switch-control commands (T-022)

- Implemented six commands in cae-cli (`src/commands/`): `status.rs`,
  `models_cmd.rs`, `switch_cmd.rs` (switch + cancel-switch), `clients.rs`,
  `logs.rs`. New shared `src/persisted.rs` (`load_persisted_state`,
  `is_settled`, `is_uninitialized`); stop_halt.rs refactored onto it.
- Design — read-only commands work with the controller running or not:
  - `cae status` / `cae models` / `cae clients`: live (`ctl.status` /
    `ctl.models` / `ctl.clients`) when a controller is running; otherwise
    reconstructed from `.cae/state.json` + fresh files (task list parse,
    `models.toml`), labelled `source: "live" | "persisted" | "none"` in JSON
    and noted in human output. Never-started / uninitialized projects get a
    distinct note (`status` JSON `source: "none"`, `status: null`).
  - `cae logs`: always read locally from `.cae/events.jsonl` — the controller
    appends events immediately (not buffered behind state flushes), so the
    file is identical to `ctl.logs` and this works with no controller at all.
    `--limit` / `--after-seq` mirror the RPC params.
- Design — switch control:
  - `cae switch <alias>` requires a running controller (a queued switch with
    nothing to commit it at a boundary is never honored): without one it is a
    clear error (exit 1) telling the operator to `cae start` first, including
    the persisted state when known. Controller refusals (unknown alias,
    client reports the model unavailable, no active execution) surface as
    RPC errors, exit 1; nothing is silently substituted.
  - `cae cancel-switch` follows the stop/halt durability principle: with a
    controller running it delivers `ctl.cancel_switch`; without one but with
    a pending switch persisted (controller died) it spawns a temporary
    controller, records the cancellation, and shuts it down; with no pending
    switch it is a documented no-op (exit 0).
- Wire semantics fix: `ModelInfo.available` documented as "None when
  availability could not be checked", but the controller mapped
  `Unverified -> Some(false)`. Moved the mapping into `models.rs` as
  `pub fn model_info` (shared by controller and CLI) and fixed it:
  `Unverified -> None`, `Verified -> Some(true)`, `Unavailable -> Some(false)`.
  Existing sim tests only assert the checked cases, so they are unaffected;
  the unit test moved to models.rs now covers all three states.
- Test-infrastructure bug found and fixed: the new cli_report tests deleted
  the project directory *before* the `ControllerGuard`'s Drop ran, so the
  guard found no `controller.json` and silently gave up — orphaning five
  controllers that held inherited stdout pipe handles open; the test pipeline
  then hung on EOF (tests themselves had passed in ~7s). Fixed to the pattern
  the earlier suites already used: guard created before `start()`, explicit
  `shutdown_controller` before `remove_dir_all`; the guard's doc comment now
  spells out this contract. (cli_start/cli_stop_halt were audited and are
  safe — they always stop the controller before cleanup.)
- Tests: `crates/cae-cli/tests/cli_report.rs` — 13 tests: status offline
  (uninitialized / never started / persisted-after-shutdown) and live
  (RUNNING, task counts); models offline (3 seeded entries, `available` null
  while unverified) and live (availability_checked false without a client);
  clients offline+live; logs with `--limit` and `--after-seq`; switch refused
  without a controller; live switch queues (state.json + models show the
  pending switch) then cancel-switch clears it; unknown alias surfaces the
  RPC error with nothing queued; cancel-switch through a temporary controller
  after a hard-killed controller (and the temp controller does not linger);
  cancel-switch no-op without a pending switch.
- Verification: `cargo test --workspace` — 154 tests pass (79 cae-core lib,
  30 controller_sim, 15 cae-protocol, 3 cli_init, 5 cli_start, 9
  cli_stop_halt, 13 cli_report); `cargo fmt --all` + `cargo clippy
  --workspace --all-targets` clean; 0 leftover cae processes after the runs.
  Hand smoke of all six commands, live and offline, plus `--json` shapes.
- Next: T-023 (`cae doctor`).

## 2026-12-10 — `cae doctor` (T-023)

- Implemented `cae doctor` (`crates/cae-cli/src/commands/doctor.rs`): diagnosis
  with the controller running or not, exit codes 0 (ok) / 1 (warnings) /
  2 (failures), human `[PASS]/[WARN]/[FAIL]` report and `--json`
  (`source`, `ok`, `exit_code`, `checks[]`, optional `note`).
- Live path: `ctl.doctor` (controller checks: config, registry, runtime
  state, project files, task list, controller, client, protocol,
  capabilities, state consistency), extended with a `registry_vs_client`
  check via `ctl.models` when a client is connected — the availability check
  refreshes the registry's availability hints (documented as maintained
  hints, not execution state). Offline-only checks (client/protocol/
  capabilities) are omitted when no controller runs.
- Local path (no controller): config/registry/state.json parsed from disk
  (corrupt registry or state = FAIL), project files + task list checked,
  plus offline context: controller absence is PASS when the state is
  settled or never started, WARN "may have crashed" when the persisted
  state says execution was active; `state_consistency` applies the offline
  rules (e.g. halt_requested without HALTING/HALTED).
- Tests: `crates/cae-cli/tests/cli_doctor.rs` — 7 tests (uninitialized
  warns/exits 1; healthy never-started passes/exits 0; live without client
  warns/exits 1 with the expected check names; settled project after
  graceful stop is healthy offline; dead controller with active state warns;
  corrupt registry and corrupt state.json each FAIL and exit 2). New shared
  helper `init_full_project` (all four project files) in tests/common.
- Verification: `cargo test --workspace` — 161 tests pass (79 cae-core lib,
  30 controller_sim, 15 cae-protocol, 3 cli_init, 5 cli_start, 9
  cli_stop_halt, 13 cli_report, 7 cli_doctor); `cargo fmt --all` +
  `cargo clippy --workspace --all-targets` clean; 0 leftover cae processes.
  Hand smoke covered all six exit scenarios (uninitialized, healthy, live
  no-client, settled, crashed controller, corrupt registry/state).
- Next: T-024 (exit codes and human/machine error conventions applied
  across all commands).

## 2026-12-10/11 — CLI exit codes and output conventions (T-024)

- Convention fixed and applied across the whole CLI surface:
  - Exit codes: 0 success (including `--help`/`--version` and doctor with
    all checks passing), 1 any error — bad usage, failed command, doctor
    warnings — 2 reserved exclusively for doctor failures.
  - Output: success payloads to stdout (human-readable, or JSON with
    `--json`); errors to stderr — `error: <message>` normally, or a
    `{"error": ...}` JSON object with `--json` — and stdout stays empty,
    so `cae --json <cmd> | jq ...` only ever parses successful payloads.
  - Documented in `cae --help` (EXIT CODES / OUTPUT sections) and in the
    `cae_cli::run` doc comment.
- Implementation (`crates/cae-cli/src/lib.rs`): replaced `Cli::parse()`
  (which exited with clap's own codes — usage errors as 2, colliding with
  doctor failure) with `Cli::try_parse()` + explicit handling: help/version
  exit 0; a bare invocation (`arg_required_else_help`, added to the Cli
  command) prints help to stdout and exits 0 — clap renders that kind to
  stderr, so it is printed explicitly via `Cli::command().print_help()`;
  all other usage errors exit 1 with clap's message on stderr. Command
  errors keep the centralized handling (exit 1, stderr, JSON-aware).
- Audit: every command already prints to stdout only on success paths
  (errors propagate before any printing); all ten commands honor `--json`.
  Note: `cae models` on an invalid registry exits 1 — `load_registry`
  validates, so an invalid registry is a loud error, and `cae doctor`
  (exit 2) is the diagnosing command.
- Tests: `crates/cae-cli/tests/cli_conventions.rs` — 7 tests pinning the
  conventions: bare invocation help on stdout exit 0; `--help` documents
  the exit codes; `--version` exit 0; unknown command exit 1 with usage on
  stderr and empty stdout; missing required argument exit 1; human error
  convention (`error: ...` on stderr, empty stdout); JSON error convention
  (parseable `{"error": ...}` on stderr, empty stdout); doctor failure is
  exit 2 and unique (same broken project: status 0, models 1, doctor 2).
- Verification: `cargo test --workspace` — 168 tests pass (79 cae-core lib,
  30 controller_sim, 15 cae-protocol, 3 cli_init, 5 cli_start, 9
  cli_stop_halt, 13 cli_report, 7 cli_doctor, 7 cli_conventions);
  `cargo fmt --all` + `cargo clippy --workspace --all-targets` clean;
  0 leftover cae processes. Hand smoke of all exit paths.
- Next: T-025..T-032 (OpenCode plugin), then T-034 (real acceptance).

## 2026-12-11 — OpenCode plugin skeleton (T-025)

- Created `plugins/opencode/`: the CAE OpenCode client plugin package
  (V2, `@opencode/plugin@2.5.1`):
  - `package.json` — name `cae-opencode`, ESM, `exports` map pointing the
    server part at `src/index.ts` (OpenCode loads TS directly; no build
    step), `@opencode/plugin` as a runtime dependency, `typescript` +
    `@types/node` as dev dependencies, `npm run typecheck` script. No
    license field (license selection requires explicit user authorization).
    `package-lock.json` committed for reproducibility; `node_modules/` is
    covered by the root .gitignore.
  - `tsconfig.json` — strict mode (+ `noUncheckedIndexedAccess`),
    NodeNext module/resolution, `noEmit`, `allowImportingTsExtensions`
    (explicit `.ts` import specifiers — they resolve identically under
    tsc, Bun and Node's native TS; the `.js`-specifier convention does
    NOT resolve under Node without a bundler).
  - `src/index.ts` — `Plugin.define({ id: "cae", setup })`: logs load
    (plugin version, OpenCode version, canonical project dir from
    `ctx.location.project`) and returns an unload cleanup. Inert until
    T-026: no controller contact, no execution influence.
  - `src/version.ts` — `PLUGIN_VERSION` (reported to the controller at
    registration in T-026).
  - `README.md` — status (skeleton), requirements (OpenCode >= 2.x,
    `cae init`'d project, Node >= 20), per-project and global install
    (copy/link into `.opencode/plugins/`, `npm install`, verify with
    `opencode plugin list/check`), configure (mechanism documented; no
    CAE-specific options yet; additive to existing config — no providers/
    models/plugins-array changes), remove (delete directory +
    `opencode service restart`; `opencode plugin remove` noted as
    registry-only), development (`npm run typecheck`; tests arrive in
    T-032).
- SDK API verified against the installed `@opencode/plugin@2.5.1` types
  (not just the research notes): `Plugin.define({ id, setup(ctx) })` with
  the full domain context (session/event/model/permission/command/...),
  `Cleanup` return, `ctx.app.{name,version,channel}`, `ctx.location` =
  `{ directory, workspaceID?, project: { id, directory, canonical } }`.
- Verification: `npm run typecheck` clean (strict, against the real SDK
  types); runtime smoke under Node 26 native TS: the module loads and
  `setup()` with a fake context logs load/unload and returns a cleanup
  function. (`npm audit fix` applied; remaining audit items are
  transitive dev-tooling deps, not on the plugin's runtime path.)
- Next: T-026 (plugin controller client: connect/reconnect with backoff,
  token auth, heartbeat, directive dispatch loop).

## 2026-12-11 — Plugin controller client (T-026)

- Implemented the plugin side of the CAE wire protocol in
  `plugins/opencode/src/`:
  - `protocol.ts` — TypeScript mirror of the client-facing surface of
    `cae-protocol` (JSON-RPC 2.0 envelopes, error codes incl. the
    application codes -32001..-32005, Capabilities, RegisterParams/Result,
    ClientEvent/ClientReport tagged unions, all four directive
    params/results, RemoteStatus, PingResult, ControllerInfo for
    `.cae/controller.json`). Wire format verified against the Rust
    definitions (snake_case, `kind`-tagged events, flattened
    EventParams/ReportParams, Option-as-optional fields).
  - `controller-client.ts` — `ControllerClient`:
    - connects to 127.0.0.1:port from `.cae/controller.json` (re-read on
      every attempt), registers with token + PROTOCOL_VERSION +
      capabilities; newline-delimited JSON over TCP with a line parser
      tolerant of junk/parse errors (mirrors gateway.rs framing).
    - reconnect with exponential backoff (equal jitter, base 1s, cap 30s,
      all injectable for tests); TCP keepalive on.
    - controller lifecycle watching: polls controller.json (5s); a changed
      file (pid:started_at generation key) resets backoff and reconnects;
      file removal returns to idle-waiting (covers `cae start` after
      OpenCode is already running, and controller stop).
    - hard register failures (UNAUTHORIZED / PROTOCOL_MISMATCH /
      INVALID_PARAMS / METHOD_NOT_FOUND / accepted=false) are permanent
      for that controller generation — logged, NOT retried forever; a new
      generation (file rewrite) is retried automatically.
    - directive dispatch loop: `client.continue` / `client.cancel` /
      `client.selectModel` / `client.listModels` / `client.getStatus`
      routed to handlers via `setDirectiveHandlers`; missing handler →
      CAPABILITY_UNSUPPORTED error (honest: never fake completion);
      directive session_id must match the bound session else
      STATE_CONFLICT; `client.ping` (the protocol's heartbeat,
      controller→client) answered built-in with pong + instance/session.
    - `sendEvent`/`sendReport` send `client.event`/`client.report`
      notifications (no id) with instance_id + session_id; dropped with a
      warning when no session is bound yet or not connected.
    - heartbeat note: the protocol defines ping controller→client only
      (lib.rs message-flow); client→controller liveness is covered by TCP
      keepalive + close/error-driven reconnect. An active plugin-side ping
      would need a protocol addition (version bump) — not needed today.
  - `capabilities.ts` — PLUGIN_CAPABILITIES: all false, each flag
    documented with the task that will flip it (T-027..T-031). Honest
    registration: the controller connects the client but dispatches
    nothing until features exist.
  - `logger.ts` — Logger interface + console/silent implementations
    (dependency-free, test-injectable).
  - `index.ts` — setup creates the client (clientId "opencode", OpenCode
    version, canonical project dir), starts it, stops it on unload.
- Verification:
  - `npm run typecheck` clean (strict).
  - Runtime smoke against a stub TCP controller (4 phases, all passed):
    (1) happy path — register fields asserted (token/version/caps/session/
    instance), ping→pong, client.continue→-32005 with no handlers,
    wrong-session cancel→-32003, session_idle notification received with
    instance+session and no id; (2) server killed → ≥2 backoff retries →
    controller.json rewritten (new port/token/generation) → client
    reconnects and registers with the fresh token; (3) -32001 on register
    → exactly one attempt, "permanently" logged, no retry within the
    backoff window, then auto-recovery when the file changes; (4) no
    controller file at start → idle, connects once the file appears.
  - Plugin entry smoke: setup() with a fake ctx starts the client against
    a nonexistent project (stays idle), cleanup stops it.
  - No stray processes after runs.
- Smoke script lives in %TEMP% (throwaway); the permanent test suite with
  the stub controller is T-032.
- Next: T-027 (event forwarding: session.idle, execution.*, permissions,
  model selection, activity; session identity registration).

## 2026-12-11 — Plugin event forwarding + session identity (T-027)

- First, a CAE.md review (user set `state: ACTIVE`): verified the flag was
  unbacked (no `.cae/`, no state.json, no controller process) and that
  CAE.md is not authoritative; reconciled the contradictory note (kept the
  user's ACTIVE flag, documented what it does/doesn't mean). Committed
  separately (83a4a75). User chose to continue building (T-027).
- Session-binding decision (user): the controller refuses continuations
  without a registered `session_id` (verified: `dispatch_continue` logs
  "client has no session id"), and the plugin is server-side seeing every
  project session. User chose **auto-bind + visible + override**: bind to the
  project's active session, else the most recently updated; log the choice;
  explicit override via plugin config `sessionId`; bind lazily (session may
  not exist at load).
- Implemented in `plugins/opencode/src/`:
  - `opencode-events.ts` — SDK-free pure mapper. `SUBSCRIBE_TYPES` (14 exact
    event strings, verified against @opencode/schema AND accepted by tsc
    against the real `EventType` union): session.created (binding signal,
    maps to no CAE event), session.idle, session.execution.{started,
    succeeded,failed,interrupted}, session.model.selected,
    permission.{asked,replied}, and curated activity (session.step.{started,
    ended}, session.tool.{called,success,failed}). High-frequency per-token
    events (text/reasoning/step deltas, tool input deltas) deliberately NOT
    subscribed. `mapEvent(ev, sessionId, pendingApprovals)` filters to the
    bound session and maps; `execution_failed` carries `error.message`;
    `model_selected` extracts provider_id/model_id from `data.model`.
  - `session-binder.ts` — pure `pickCaeSession(sessions, override)`
    (override wins; else busy session; else most-recent `updatedAt`; null if
    none) + defensive `toSummary`/`toSummaries` (guarded reads of `id`,
    `title`, `time.updated`, busy heuristic `time.busy > time.idle`).
  - `controller-client.ts` — added `lastInfo` (remembered controller.json)
    and `rebindSession(sessionId, title)`: stores the binding and, if already
    connected, re-sends `client.register` on the same connection so the
    controller updates the instance's session binding (lazy bind after the
    controller is up).
  - `index.ts` — orchestration: refreshSessions via `ctx.session.list({
    directory })` (defensive `extractList` for array vs {data|sessions|
    items}); bind before `client.start()` so the first registration carries
    the session id; `ctx.event.subscribe({types: SUBSCRIBE_TYPES, signal})`
    loop forwards mapped events via `client.sendEvent`, tracking a local
    pending-approval count (OpenCode permission events carry none);
    post-register `reportSessionState` (execution_started if busy else
    session_idle); lazy rebind via `rebindIfNeeded` (guarded, only while
    unbound — no per-turn re-listing, no mid-run session switching).
  - `capabilities.ts` — `approval_state: true` (permission forwarding);
    others still false.
- Verification:
  - `npm run typecheck` clean (strict) — and tsc validated all 14 event-type
    strings against the real `EventType` union, plus `ctx.session.list` /
    `ctx.event.subscribe` call shapes against the generated client types.
  - Runtime smoke (fake OpenCode ctx + controllable event channel + stub TCP
    controller), 5/5 stable: (1) immediate bind → register carries
    session_id + approval_state cap; post-register session_idle; forwarded
    execution_started/failed(error "boom")/permission_asked(pending 1)/
    permission_resolved(pending 0)/model_selected(p1,m1)/session_activity;
    other-session event filtered; every event has instance+session and no id.
    (2) lazy bind: no session at load → register unbound; session.created →
    re-list → rebind → second register (same instance_id) with the new
    session; events then forwarded. (3) override: config `sessionId` wins
    over a more-recent session.
  - First smoke run had one scenario-2 timeout (timing flake); hardened the
    rebind trigger (bind-once-while-unbound + concurrency guard) and re-ran
    5/5 clean.
- Honest scope: this is typecheck-vs-real-SDK + simulated-context runtime
  verification, NOT real-OpenCode verification. The session-list/bus runtime
  shapes are handled defensively and will be confirmed in T-034. Known
  limitations recorded in the plugin README (pagination, defensive shapes,
  event-tracked approval count).
- Next: T-028 (continuation execution via `ctx.session.prompt` with the
  structured CAE prompt; duplicate-continuation guard).

## 2026-12-11 — Plugin continuation execution (T-028)

- First confirmed the division of labour: the controller already builds the
  full structured prompt (`cae-core::prompt::build_continuation_prompt`,
  prompt.rs, unit-tested — it instructs the agent to re-read CAE.md/TASKS.md/
  PROGRESS.md/AGENTS.md, names the next task, gives numbered steps + rules,
  handles retry/switch/extra-config) and sends it as `ContinueParams.prompt`.
  So the plugin's job is to submit that prompt, not to compose it (design D2:
  controller owns decisions/prompt content, plugin is a thin executor). Also
  confirmed `ContinueResult.accepted:false` is meaningful, not free: the
  controller clears `continuation_in_flight`, logs "continuation rejected", and
  **increments failure_count** ("repeated rejections block") — so guard
  rejections are real anomalies the controller accounts for.
- Confirmed `ctx.session.prompt(input: SessionPromptInput): Promise<
  SessionInboxUser>` from the installed @opencode/client types: input requires
  `{sessionID, text}`; `SessionInboxUser` is a message record, so the promise
  resolves on submission (the user message is created), not after the turn
  completes — so awaiting it returns promptly, matching the controller's
  expect-accepted-then-watch-for-execution.started model.
- Implemented in `plugins/opencode/src/`:
  - `continuation.ts` — `ContinuationGuard`, the duplicate-continuation guard.
    Two hazards: (1) double prompt when a 2nd `client.continue` arrives before
    `execution.started` is observed (reconnect races / controller re-dispatch
    after a watchdog failure); (2) interrupting the user by prompting a session
    that is already working (controller dispatched on a stale idle). State is
    driven by the bound session's CAE events (`onEvent`: execution_started
    clears pending + sets busy; terminal events clear both; session_idle clears
    busy but KEEPS pending — a submitted prompt can be in flight while the
    session is momentarily idle) plus a bind-time `seedBusy`. `tryBegin` does
    check-and-mark in one synchronous step so two concurrent directives cannot
    both pass. A pending continuation that never sees execution_started expires
    after 45s — deliberately above the controller's 30s directive-timeout
    watchdog, so a truly-lost turn is failed controller-side before the plugin
    stops blocking a retry (real execution.started normally arrives <2s).
  - `index.ts` — registers a `client.continue` directive handler (before
    client.start): rejects if unbound; `guard.tryBegin` → on rejection returns
    `{accepted:false, detail:reason}`; else `await ctx.session.prompt({sessionID,
    text: params.prompt})` → `{accepted:true}`, or on throw `guard.markFailed()`
    + `{accepted:false, detail:err}`. Seeds the guard busy at bind
    (`tryBind`), feeds it from the live event stream (`handleEvent` →
    `guard.onEvent(mapped.kind)` before forwarding). Deliberately does NOT feed
    the guard from `reportSessionState` (it runs on every reconnect against a
    bind-time snapshot; a stale busy flag could wrongly block continuations —
    the guard is driven by bind-seed + live events only). The client's dispatch
    loop already rejects directives targeting another session (STATE_CONFLICT),
    so the handler knows params.session_id is the bound one.
  - `capabilities.ts` — `continuation: true`.
- Verification:
  - `npm run typecheck` clean (strict) — tsc validated the `ctx.session.prompt`
    call shape against the real generated client types.
  - Runtime smoke (fake OpenCode ctx with a controllable `session.prompt` +
    stub TCP controller extended to SEND `client.continue` and read the
    plugin's response), 5/5 stable: (A) accept (prompt submitted with the
    directive's text to the bound session) → duplicate while in-flight rejected
    ("already in flight", no 2nd prompt) → execution.started forwarded → busy
    rejection ("the session is busy", no prompt) → session.idle → accept again
    (2nd prompt); (B) submit throws → `{accepted:false}` carrying the error,
    attempt recorded, then failure cleared → retry accepted; (C) session busy at
    bind → guard seeded busy → continuation rejected, never attempted.
  - Synchronised the smoke on forwarded CAE events (guard.onEvent runs before
    client.sendEvent, so observing the forwarded event proves the guard was
    updated) rather than arbitrary sleeps — no flakes across 5 runs.
  - Re-ran the T-027 smoke (updated its now-stale `continuation===false`
    assertion): 3/3, no regression from the index.ts changes.
- Honest scope: typecheck-vs-real-SDK + simulated-context verification, NOT
  real-OpenCode verification. The guard's busy/pending state is plugin-local (a
  controller restart does not reset it; the live event stream re-syncs it).
  Real-session acceptance remains T-034.
- Next: T-029 (cancellation via `ctx.session.interrupt` with honest result
  reporting — interrupted true/false, unsupported operations reported).

## 2026-12-11 — Plugin cancellation (T-029)

- Confirmed the contract before implementing:
  - Controller `cmd_halt` sends `client.cancel` ONLY when the client declared
    the `cancellation` capability AND (`state.busy` || `continuation_in_flight`);
    it then waits up to `cancel_timeout_ms` (10s) for `CancelResult
    {interrupted, active_operations, note?}` and records it via `finalize_halt`
    (interrupted Some(true)/Some(false)/None → "cancelled"/"nothing was
    running"/"unconfirmed"; non-empty active_operations logged as a warning).
  - OpenCode `ctx.session.interrupt({sessionID, resume?})` → `{interrupted}`;
    verified notes: `interrupted=false` means nothing was running; it is the
    native cancellation mechanism. `resume` deliberately NOT set (a CAE halt
    must not resume afterwards).
  - `SessionDomain` (the plugin Context's session API) is a `Pick` of the client
    `SessionApi`: it INCLUDES `interrupt` but EXCLUDES `inbox`. There is no
    typed path to `session.inbox.list/cancel` from a plugin, and `ctx.rpc` is
    for registering custom RPC ports (not a client escape hatch).
- Decision: cancellation uses `ctx.session.interrupt` only (the mechanism the
  task names). The queued-prompt race (a continuation submitted but not yet
  started sitting in the inbox) cannot be cancelled explicitly from a plugin,
  so instead of a fragile untyped cast the discrepancy is reported honestly: if
  the guard tracks active work while OpenCode reports nothing running, that is
  surfaced as an unconfirmed `active_operations` entry + explanatory `note`
  rather than silently claiming a clean halt.
- Implemented in `plugins/opencode/src/index.ts`:
  - `client.cancel` handler (in the same `setDirectiveHandlers` as continue):
    unbound → `{interrupted:false, note:"no session bound"}`; else interrupt →
    `interrupted = res.interrupted===true`; on a confirmed interrupt feed
    `guard.onEvent("execution_interrupted")` (safety net; the execution.
    interrupted + idle events re-sync the guard anyway). Honest summary:
    clean interrupt → no note; nothing running + guard idle → note "nothing was
    running"; nothing running + guard busy/pending → unconfirmed operation +
    discrepancy note; interrupt throws → `{interrupted:false}`, error in note,
    and if the guard was busy an unconfirmed "session execution (interrupt
    failed)" operation. Added a local `errMessage` helper.
  - `capabilities.ts` — `cancellation: true`.
- Verification:
  - `npm run typecheck` clean (strict) — tsc validated `ctx.session.interrupt`
    against the real SessionDomain type (and confirmed `inbox` is absent).
  - Runtime smoke (fake ctx with a controllable `session.interrupt` + stub TCP
    controller sending `client.cancel`), 5/5 stable: (A) successful interrupt →
    `{interrupted:true, active_operations:[]}`, `resume` never sent, and a
    subsequent `client.continue` is accepted (proving the confirmed interrupt
    cleared the guard); (B) nothing running → `{interrupted:false, note:"nothing
    was running"}`; (C) discrepancy (guard busy, OpenCode says nothing running)
    → unconfirmed operation + discrepancy note surfaced, not hidden; (D)
    interrupt throws → `{interrupted:false}`, error in note, unconfirmed
    operation. Also asserted the `cancellation` capability is now registered.
  - Re-ran the T-028 smoke: still passes, no regression.
- Honest scope: typecheck-vs-real-SDK + simulated-context verification, NOT
  real-OpenCode verification. The inbox gap (cannot cancel a not-yet-started
  queued continuation) is recorded in the plugin README; whether OpenCode's
  interrupt also clears queued inbox items is a T-034 real-session question.
- Next: T-030 (model selection via `ctx.session.switchModel` + confirmation;
  availability check via `ctx.model.list`).

## 2026-12-11 — Plugin model selection (T-030)

- Confirmed the controller contract before implementing:
  - `client.listModels` (params `{}`) is sent by `cae models` and by `cae
    switch` (availability pre-check) ONLY when the client declared
    `model_list`; wait is min(directive_timeout, 10s). Result
    `ListModelsResult{models: RemoteModel[]}`; the controller matches
    provider_id+model_id against the registry → Verified/Unavailable, and
    `cae switch` REFUSES (MODEL_NOT_FOUND) if the target is absent. On an RPC
    ERROR the controller reports `availability_checked:false` (models) / skips
    the pre-check (switch) — so a listing failure must NOT be reported as "no
    models" (that would wrongly mark everything Unavailable / refuse switches).
  - `client.selectModel` (params `{session_id, provider_id, model_id, alias?}`)
    is sent by `commit_switch` at a task boundary, only when `model_switch` is
    declared. Result `SelectModelResult{activated, detail?}`: `activated:true`
    → the controller confirms via `engine::on_model_selected` (records the
    target as active, `resume_after_switch`, may evaluate_idle); `false` →
    Blocked + blocker. The controller confirms via BOTH this response AND the
    forwarded `model_selected` event (engine::on_model_selected is idempotent:
    first confirms, second → Ignored).
- SDK shapes (installed @opencode/client + schema): `ctx.session.switchModel({
  sessionID, model:{id, providerID, variant?} })` → void; `ctx.session.get({
  sessionID })` → SessionInfo with `model?: ModelRef{id, providerID}`;
  `ctx.model.list()` → `{location, data: ModelInfo[]}` (ModelInfo has id,
  modelID, providerID, name). Both switchModel and the session's ModelRef key
  on `id`, so CAE's `model_id` must equal OpenCode's model `id` — listModels
  therefore reports `model_id: m.id` for availability consistency.
- Implemented in `plugins/opencode/src/index.ts`:
  - `client.listModels` handler: `ctx.model.list()` → `extractList` (tightened
    its return type to `unknown[]` so it is reusable for both session and model
    lists) → `toRemoteModel` (defensive; drops entries without a non-empty
    id+providerID; maps id→model_id, providerID→provider_id, name). On failure
    the error propagates so the client answers with an RPC error (honest: the
    controller distinguishes "listing failed" from "no models").
  - `client.selectModel` handler: unbound → `{activated:false}`; else
    `ctx.session.switchModel({sessionID, model:{id, providerID}})`; on throw →
    `{activated:false, detail}`; on resolve → `confirmModelSelected` (bounded
    poll of `ctx.session.get`, 6 attempts × 400ms ≈ 2.4s) confirms the session
    reports the target before returning `{activated:true}`; a switch that never
    shows up is `{activated:false, detail:"switch not confirmed…"}` — honest,
    never silently trusted (the controller treats activated:true as
    authoritative).
  - `capabilities.ts` — `model_switch: true`, `model_list: true`.
- Verification:
  - `npm run typecheck` clean (strict) — tsc validated `ctx.session.switchModel`,
    `ctx.session.get`, `ctx.model.list` against the real generated types.
  - Runtime smoke (fake ctx with controllable switchModel/get/model.list + stub
    TCP controller sending listModels/selectModel), 5/5 stable: (A) listModels
    maps OpenCode models (invalid entries dropped) + model_switch/model_list
    capabilities registered; (B) listModels failure → the directive REJECTS with
    an RPC error (not `{models:[]}`); (C) switch + confirm → `{activated:true}`,
    switchModel got the target model/session; (D) switch resolves but the
    session never reports the target → `{activated:false, detail:"not
    confirmed"}` (honest negative); (E) switchModel throws →
    `{activated:false}` with the error, returned fast (no confirm polling).
  - Re-ran the T-027/T-028/T-029 smokes (the extractList return-type change
    touches the T-027 session-list path): all still pass, no regression.
- Honest scope: typecheck-vs-real-SDK + simulated-context verification, NOT
  real-OpenCode verification. Two T-034 questions recorded in the README: does
  `ctx.session.get` reflect a switched model within the ~2.4s window, and do
  CAE registry `model_id`s equal OpenCode model `id`s (availability matching).
- Next: T-031 (in-client commands /cae-status, /cae-stop, /cae-halt routed to
  the controller directly, not through the model).

## 2026-12-11 — Plugin in-client commands (T-031)

- Confirmed the control path before implementing:
  - The controller gates `ctl.*` commands behind the Operator role, granted by
    `ctl.auth` with the controller token (`on_request`: client connections may
    only send client.event/client.report; `ctl.status/stop/halt` require an
    authenticated operator connection). The plugin's client connection
    therefore CANNOT issue control commands — but the plugin already holds the
    token (`.cae/controller.json`), so a short-lived operator connection needs
    no protocol change.
  - Response shapes (cae-protocol messages.rs): `ctl.stop` →
    `AckResult{state, detail}`; `ctl.halt` → `HaltResult{state,
    interrupted: Option<bool>, active_operations, detail}` (None = nothing
    active / no client); `ctl.status` → `StatusResult{...}` (state, reason,
    task counters, current/next task, client, flags, blockers, counts).
    `cmd_halt` can block up to `cancel_timeout_ms` (10s default) waiting for
    the client cancel, so the halt command gets a 25s window (status/stop 10s).
  - OpenCode command API (verified against installed @opencode/plugin +
    official docs): `ctx.command.transform(editor => editor.add({name,
    description, execute({sessionID, prompt, delivery})}))` — names are BARE
    (docs example `"security-review"`; the UI renders the `/`), executed
    server-side independent of the model. Output channel: the plugin context
    has no toast/emit API, so results are posted with `ctx.session.synthetic`
    — a control-only session message that does NOT trigger model execution
    (docs: synthetic messages never run prompt admission/hooks). Command output
    can never become model input.
- Implemented:
  - `plugins/opencode/src/operator.ts` — `ctlRequest(target, method, params,
    timeoutMs)`: one-shot operator RPC (connect → `ctl.auth` → single `ctl.*`
    request → resolve/close; rejects on connect error, auth failure, RPC error,
    or timeout; socket always closed before settling). Self-contained
    newline-delimited JSON-RPC plumbing rather than reusing the long-lived
    client ControllerClient.
  - `plugins/opencode/src/commands.ts` — `registerCaeCommands(deps)`: registers
    `cae-status`, `cae-stop`, `cae-halt` via `ctx.command.transform`; each
    command reads a FRESH controller target (`ControllerClient.controllerTarget()`,
    so a controller restart is picked up), issues the `ctl.*` request, and posts
    formatted output via `ctx.session.synthetic` to the session the command ran
    in. Defensive formatting (every StatusResult field optional); honest errors
    ("CAE status failed: …", "no controller is running for this project. Start
    one with `cae start`."). Structural API mirrors keep the module runnable
    outside the OpenCode runtime.
  - `controller-client.ts` — public `controllerTarget(): {port, token} | null`
    (fresh `.cae/controller.json` read, not the cached lastInfo).
  - `protocol.ts` — `CtlAckResult`, `CtlHaltResult`, `CtlStatusResult` mirror
    types (display subset).
  - `index.ts` — registers the commands during setup (registration failure is
    logged and NON-fatal: event forwarding/continuations still work without
    commands); disposes the command registration on unload.
  - `capabilities.ts` — `in_client_commands: true` (T-031 implements it).
- Verification:
  - `npm run typecheck` clean (strict).
  - Runtime smoke (fake ctx with command capture + synthetic recording, stub TCP
    controller serving client.register AND ctl.auth/ctl.status/ctl.stop/
    ctl.halt), 5/5 stable: (A) /cae-status → ctl.auth+ctl.status on a fresh
    connection, formatted status (state/reason, 3/10 tasks, current/next task,
    client, counters), output to the invoking session, ZERO model prompts;
    (B) /cae-stop → ack formatted; (C) /cae-halt → halt result formatted
    (interrupted: yes); (D) no controller.json → honest "no controller is
    running"; (E) controller RPC error surfaced in the output; (F) bad token →
    "ctl.auth failed: invalid token" surfaced; (G) `controllerTarget()` reads
    port+token from the file, null when absent.
  - Re-ran the T-027/T-028/T-029/T-030 smokes: all still pass. The older fake
    ctxs lack a `command` domain — confirmed the non-fatal fallback logs
    "failed to register /cae-* commands" and the plugin keeps working.
- Open question for T-034 (real OpenCode): the bare-name convention (invoke as
  /cae-status) is from the official docs but not yet exercised in a real
  session; verify command registration + synthetic visibility there.
- Next: T-032 (plugin unit tests with a stub controller), then the real
  acceptance PoC (T-034).

## 2026-12-11 — Plugin unit tests (T-032)

- Added the plugin's first real test suite: `plugins/opencode/tests/`, run by
  the built-in `node --test` runner with native TypeScript execution (no test
  framework dependency — consistent with "no unnecessary dependencies").
  `npm test` script added; tsconfig `include` extended to `tests` so
  `npm run typecheck` (strict) covers the suite too. Tests need Node >= 23.6
  (native TS); documented in the README (package engines stay >= 20 — the
  plugin itself is loaded by OpenCode's runtime).
- Shared harness (not test files; the runner only picks up `*.test.ts`):
  - `tests/stub-controller.ts` — stub TCP controller speaking the wire
    protocol on BOTH sides the plugin uses: the client connection
    (client.register, directive dispatch via `sendDirective` with response
    capture, client.event/client.report notification recording) and
    one-shot operator connections (ctl.auth/ctl.status/ctl.stop/ctl.halt).
    Per-method responders shape replies (accept/reject, RPC errors, silence
    for timeout tests); `junkOnConnect`/`closeOnConnect` simulate wire junk
    and dropped connections; tracks open sockets.
  - `tests/fake-opencode.ts` — controllable fake plugin ctx (session
    list/get/prompt/interrupt/switchModel/synthetic, model.list, event
    channel, command registration capture) + injectable failures.
  - `tests/helpers.ts` — waitFor/sleep/tempProject/writeControllerFile.
- Test files (74 tests):
  - `continuation.test.ts` — the duplicate-continuation guard: atomic
    check-and-mark, check-does-not-mark, execution_started confirmation,
    terminal events, session_idle keeps pending (no re-prompt), seedBusy
    reset, markFailed retry, pending expiry after timeout, unknown events
    ignored, rejectionReason text.
  - `events.test.ts` — the OpenCode→CAE event mapper: per-type mappings,
    error message extraction, model_selected validation, pending-approval
    counts, cross-session filtering (no leakage), session.created/unknown →
    null, and a subscription-coverage invariant (every mapped type is
    subscribed; per-token event types are NOT).
  - `session-binder.test.ts` — pickCaeSession (override authoritative, busy
    wins, newest wins, empty → null, missing updatedAt safe) and defensive
    toSummary/toSummaries (busy heuristic busy-vs-idle timestamps, malformed
    fields, non-session rejection).
  - `operator.test.ts` — ctlRequest against the stub: auth + result, wrong
    token (method never sent), RPC error propagation, silent-controller
    timeout, wire junk tolerance, dropped connection, connection refused.
  - `controller-client.test.ts` — ControllerClient message handling against
    the stub: registration contents (token/protocol/capabilities/session/
    instance), onRegistered, built-in client.ping, directive routing +
    result return, CAPABILITY_UNSUPPORTED for missing handlers (never fakes
    success), METHOD_NOT_FOUND for unknown directives, STATE_CONFLICT for
    foreign sessions, INTERNAL_ERROR for throwing handlers, sendEvent
    drop-while-unbound + identity-when-bound, sendReport, rebindSession
    re-registration, fatal register semantics (accepted:false / UNAUTHORIZED
    / PROTOCOL_MISMATCH → no retry for the generation), transient-error
    retry-then-succeed, controllerTarget fresh reads (file/corrupt/absent),
    RpcProtocolError code.
  - `commands.test.ts` — registerCaeCommands: registration + descriptions +
    dispose, status/stop/halt routing + formatting (incl. interrupted null →
    "n/a" and unconfirmed operations), no-controller message, RPC error and
    auth failure surfaced, failing synthetic logged not thrown, target
    re-read per command, malformed status result still readable.
  - `plugin-setup.test.ts` — the real `setup()` end-to-end against the stub:
    capabilities + session binding in registration, continuation flow through
    the guard (accept → in-flight rejection → busy rejection after a live
    execution_started event → accept after terminal event, with exact prompt
    counts), cross-session event filtering with the post-register report as
    baseline, /cae-status through the setup wiring (operator connection +
    synthetic, zero model prompts), STATE_CONFLICT for a misrouted directive,
    clean unload (sockets close).
- Verification: `npm run typecheck` clean (now covering tests); `npm test`
  74/74 pass, 6 consecutive runs exit 0 (no flakes); no orphan node processes
  after runs. The T-027..T-031 runtime smokes remain available as
  full-plugin-path checks; src/ is untouched by this task.
- Honest scope: still simulated-controller/simulated-context verification —
  real OpenCode acceptance remains T-034.
- Next: T-034 (acceptance PoC with a real OpenCode session) — needs a real
  OpenCode environment; T-035 (DCP coexistence) follows.
## T-034 (in progress): real OpenCode acceptance - round 1 + root-cause fix

- Acceptance environment (outside the repo): `C:\code\sooke-software\cae-acceptance`
  with its own AGENTS/CAE/TASKS/PROGRESS templates, plugin installed under
  `.opencode/plugins/cae`, `cae init` done, and a dedicated
  `opencode serve --port 28901` (the user's own background service on 28894
  was left untouched). Controller started with `cae start` (pid 3416).
- First real turn: plugin registered with session `ses_d9a1...` and the
  controller dispatched its first continuation (T-001, attempt 1). Two
  findings from round 1:
  - **Register-time race**: the plugin binds at `session.created` and sends
    its post-register state report (idle) before any prompt exists, so the
    controller dispatched a continuation ~1s after registration. The user's
    first prompt and the continuation prompt landed in the same inbox and the
    model merged them into one turn. Round 2 will use a fresh session and
    tasks that cannot complete in one turn.
  - **Model completed all four trivial tasks in one turn**, so the run had no
    remaining work - but the controller never transitioned to COMPLETED.
- **Root cause (verified, not guessed)**: OpenCode 2.4.6 server mode does not
  emit `session.idle` in the headless flow. A debug-instrumented copy of the
  plugin in the acceptance project logged the complete turn stream -
  `session.execution.started -> session.step.started -> session.step.ended
  -> session.execution.succeeded` - with no idle event, and the user's main
  `opencode.log` contains zero occurrences of "idle". The controller's sole
  post-turn dispatch trigger was `ClientEvent::SessionIdle`, so: (1) runs
  stalled after the first turn (no further continuations), and (2) a STOP
  during a busy turn could hang in STOPPING forever.
- **Fix** (`crates/cae-core/src/controller.rs`): turn-end events are now
  first-class evaluation triggers - `ExecutionSucceeded`,
  `ExecutionFailed`, and `ExecutionInterrupted` each call
  `evaluate_idle()` immediately. `on_idle` is idempotent (busy /
  in-flight / state / halt guards), so a later `session_idle` remains a
  harmless no-op for clients that do emit it.
- Corroborating evidence the engine logic itself is sound: after the
  acceptance server restarted, the plugin re-registered and the controller
  transitioned RUNNING -> COMPLETED at registration time ("all tasks
  completed and verified"), then exited as settled.
- Tests: three existing `controller_sim` tests reordered to mark tasks
  complete DURING the turn (the real workflow - the agent edits TASKS.md
  before the turn ends); three new regressions:
  `turn_end_without_idle_events_drives_continuations` (3 cycles, zero idle
  events -> COMPLETED), `stop_during_busy_turn_settles_at_turn_end_without_idle`
  (stop mid-turn settles INACTIVE at turn end),
  `user_interrupt_settles_stopping_at_turn_end` (user interrupt settles at
  turn end).
- Verification: `cargo fmt` + `cargo clippy -q --workspace` clean;
  `cargo test --workspace` 171/171 pass (was 168); the three new regressions
  confirmed individually.
- Note: this fix was found through real-session acceptance testing - exactly
  the class of gap simulated-client tests cannot catch (the simulator emitted
  `session_idle`; the real client does not).
- T-034 remaining: round 2 (multi-turn tasks, STOP mid-task, restart, HALT
  mid-task, no-further-dispatch, no-auto-restart) and honest recording.

### T-034 rounds 2-3: acceptance complete

- Round 2 (five substantive tasks): the model completed all five in one ~6
  minute turn; at turn end the controller evaluated and transitioned
  RUNNING -> COMPLETED ("all tasks completed and verified"), then exited -
  the turn-end fix verified end-to-end (round 1 had stalled here).
- Round 3 (two-phase tasks designed to span turns): phase-1 turn for T-001
  ended 17:25:49 and the controller AUTOMATICALLY dispatched T-001 attempt 2
  at turn end - no user action. Both two-phase tasks spanned two turns each
  (recorded in the acceptance project's own CAE.md by the model). T-002/T-004
  (single-phase) were completed and marked in the same turn.
- CAE STOP mid-task: issued 17:29:07 during an active turn -> RUNNING ->
  STOPPING ("stop requested; current turn finishing"); the turn completed
  17:33:32 -> STOPPING -> INACTIVE ("graceful stop completed") via turn-end
  evaluation; controller exited; no further dispatch. The model finished all
  remaining tasks during that final turn; the pending stop correctly took
  precedence over all-tasks-complete (settled INACTIVE, not COMPLETED).
- Restart: `cae start` 17:37:09 -> INACTIVE -> RUNNING; controller re-kicked
  and dispatched the remaining task (T-005) automatically.
- CAE HALT mid-task: issued 17:39:11 during the active T-005 turn ->
  RUNNING -> HALTING (durable before the bounded cancel wait) ->
  client.cancel -> plugin reported `cancellation result: interrupted=true`
  -> HALTING -> HALTED; interruption correctly attributed to CAE halt (not
  user takeover); controller exited settled at HALTED. No further dispatch;
  no cae process 30s later (no auto-restart); halted task left no partial
  artifact.
- Honest notes: (1) the model repeatedly batched more work per turn than the
  one-task-per-turn rule expected - two-phase task wording was needed to
  force turn boundaries; (2) an interrupted turn counts toward
  failure_count (honest bookkeeping; cleared by explicit start); (3) the
  plugin's client keeps retrying after the controller exits (by design - it
  enables restart; a settled controller is not distinguishable from a
  transient one client-side); (4) round 1's register-time race (plugin
  reports idle before any prompt, so a user prompt can merge with the first
  continuation) remains a known UX wrinkle, not a correctness bug.
- T-034 verdict: PASS. All criteria verified against a real OpenCode session
  (v2.4.6, dedicated server on port 28901, session ses_d9a1398adffe...).
  Evidence: acceptance project `.cae/events.jsonl` / `state.json` /
  `PROGRESS.md` and the controller logs quoted above.

## T-035: DCP coexistence + Desktop/TUI findings - complete

- DCP coexistence VERIFIED: the T-034 acceptance server loaded
  `@tarquinen/opencode-dcp@latest` and `opencode-tps-meter` in the same
  process as the CAE plugin (opencode.log "loading plugin" entries, run
  b3e4704b); the entire acceptance run (continuations, STOP, HALT, restart)
  executed with DCP active; no plugin ERROR/WARN lines at any point.
- No config damage: all `~/.config/opencode/` files predate the CAE work
  (mtimes Dec 8-9) and content still matches the documented inventory
  (ai-box provider, default model, DCP + tps-meter plugins). CAE installs as
  a project plugin and needs no global registration. The user's background
  service (port 28894) was never touched and remained healthy.
- Desktop vs TUI: documented honestly in
  docs/opencode-integration-notes.md - the CAE plugin is a server plugin, so
  behavior is identical for any client connected to a server that loads it;
  headless CLI is machine-verified (T-034), TUI/Desktop require manual
  verification (interactive terminal / GUI; a default TUI launch would attach
  to the user's existing service, which must not be touched). Manual
  verification steps written down. Also documented: tps-meter is a TUI
  plugin, independent of CAE's server plugin.
- No code changes for this task (verification + documentation only).

## T-036: Specification documents - complete

- Created `specification/` with four documents, each written from the
  implementation (not from memory): `protocol.md` (transport/framing,
  controller.json discovery, roles + gating, protocol versioning + permanent
  registration failures, all client->controller methods, all directives with
  timeout/watchdog semantics, full ctl.* table, shared shapes, lifecycle),
  `commands.md` (the seven CAE control commands + parsing rules +
  authorized-channels-only rule; every CLI command with its with/without-
  controller behavior, exit codes, output conventions, config.toml reference),
  `states.md` (eight states, the exact transition table from state.rs,
  invariants, command + engine + turn-outcome transition drivers, the
  on_idle decision order including the stop-before-completion consequence,
  counters/limits table, settling + exit semantics, persistence/recovery),
  `client-interface.md` (thin-client principles, registration behavior,
  capability degradation table, mandatory turn-end event reporting incl. the
  OpenCode 2.4.6 no-session.idle finding, directive handler requirements,
  session binding, in-client commands, lifecycle, conformance checklist,
  reference-implementation module map).
- Fact-checking pass against the source caught and fixed three spec errors
  before completion: ctl.shutdown returns `{shutting_down: true}` (not
  AckResult); `cae cancel-switch` spawns a temporary controller when a
  pending switch is persisted (not a plain no-op); `cae switch`'s no-
  controller refusal is a CLI-level error distinct from the controller's
  STATE_CONFLICT. Also verified: STARTUP_GRACE 300s, MAX_LINE 4 MiB,
  `cae logs`/`clients`/`status`/`models` fallback behaviors,
  SessionActivity semantics (records activity; does NOT reset stall
  counters), on_task_report effects, next_eligible blocker skipping,
  SelectModel confirmation paths (directive result OR matching
  model_selected event).
- Documented honestly as reserved/responder-only: `client.getStatus` and
  `client.ping` are in the protocol and the reference client answers them,
  but the controller does not initiate either in protocol version 1.
- README.md: added a Documentation section linking the four specs + the
  integration notes (the layout tree already referenced specification/).
- No code changes. Verification: every claim traced to source files read
  during this task (cae-protocol messages/rpc/commands, cae-core
  controller/engine/state/config/models/tasks/store, cae-cli cli/start/
  stop_halt/switch_cmd/logs/clients/init/status/models_cmd).

## T-037: User documentation - complete

- New user guides in `docs/`:
  - `installation.md` - requirements, building the controller from source,
    `cae init`, per-project/global plugin install, `cae doctor`
    verification, first run, uninstall.
  - `opencode-integration.md` - how it works (controller + server plugin +
    TASKS.md task list), setup steps, working with a run (status/stop/halt/
    resume/completion/blocked), session binding (+ the dedicated-session
    advice from the T-034 register-time race), model switching, coexistence
    (DCP/tps-meter verified; TUI/Desktop honest scope), permissions, and the
    headless `session.idle` finding.
  - `models.md` - `models.toml` entry reference, alias rules,
    availability semantics (unverified/verified/unavailable), switching
    flow (boundary commit, handover, confirmation, never-substitute),
    adding models. Corrected during fact-checking: the registry is loaded
    ONCE at controller startup and availability hints are persisted back, so
    registry edits must happen while no controller runs (edits during a run
    can be overwritten) - documented in models.md and troubleshooting.md.
  - `plugin-development.md` - the contract (specification/ + cae-protocol),
    the reference-implementation module split (host-independent vs
    host-specific), design rules (controller owns prompts; turn-end events
    first; degrade via capabilities; honest directive results), the
    stub-controller test workflow, real-host verification requirement,
    protocol versioning.
  - `troubleshooting.md` - symptom/cause/fix entries: setup (plugin not
    loading, start failures), non-dispatch checklist (state -> client ->
    capabilities -> tasks -> approvals -> binding -> event log), stop/halt
    semantics (graceful by design; unconfirmed cancellation), persistence
    (corrupted state.json recovery, registry overwrite pitfall), model
    switch refusals, connection problems, and a where-things-live table.
  - `known-limitations.md` - the honest inventory: pre-release/no
    packages/no license decision; non-cryptographic token (loopback is the
    boundary); one controller + one active client per project; BLOCKED waits
    for a human; 300s startup grace; OpenCode V2-only; task_reporting not
    implemented; headless no-session.idle finding; TUI/Desktop not
    machine-verified; plugin binding/approval-count/guard/cancellation/
    model-confirm details with explicit *unverified against a real OpenCode*
    marks for what the acceptance run did not exercise (model switching,
    /cae-* commands); register-time race wrinkle; model batching behavior;
    no_progress_count semantics; platform notes.
- README.md: Documentation section now links the four specs + six user
  guides; quick start points at installation.md.
- plugins/opencode/README.md: stale "specification/ (once written)" fixed
  (now links protocol.md + client-interface.md); the two "to be confirmed in
  T-034" limitation framings updated to reflect T-034 completion, marking
  explicitly which items the acceptance run did NOT exercise (model
  switching, in-client commands).
- Verification: every cross-reference link checked programmatically (no
  broken links); factual claims traced to source (registry load-once
  controller.rs:158 + save_registry write-backs; token generation
  controller.rs:2401 non-cryptographic comment; CLI flags from cli.rs;
  test counts from the suites).

## T-038: Distributable templates - complete

- Created `templates/` with the four distributable project files plus a
  README (usage, file/purpose/maintainer table, the fact that `cae init`
  does not seed them, config-driven file names):
  - `AGENTS.md` - generalized working rules (read state files; work
    TASKS.md top-down; mark [x] only when implemented AND verified; update
    PROGRESS/CAE at task boundaries; never wait for a "next"; respect CAE
    control commands; never touch .cae/; blockers recorded then next
    independent task; no push/publish/license without authorization) +
    placeholder comments for project-specific rules.
  - `CAE.md` - the yaml flag block (cae/model/task/blockers/last_updated
    with inline guidance) + dated Notes section; states explicitly that the
    file is human-readable and .cae/state.json is authoritative.
  - `TASKS.md` - parser rules documented in-file (checkbox markers, id
    shape, subtasks, fenced examples ignored, heading sections, content hash
    = progress signal) + three placeholder tasks T-001..T-003 in two
    sections + a FENCED example task (T-999) demonstrating the fence rule.
    Deliberate: HTML comments are NOT ignored by the parser, so examples
    live in fences only.
  - `PROGRESS.md` - append-only format with the honesty rule (record what
    was NOT verified; simulated-client runs must not be described as real
    verification).
- Verification (real binary, real engine):
  - Scratch project (temp dir): copied all four templates, `cae init`
    (no overwrite conflicts), `cae start` -> RUNNING with
    "tasks: 0 of 3 complete, next: T-001" - the template TASKS.md parses to
    exactly three tasks (fenced T-999 example and all prose correctly
    ignored); live `--json status`: tasks_total=3, tasks_done=0,
    next_task=T-001; `cae stop` -> RUNNING -> INACTIVE ("stop requested
    while idle"), controller exited settled; offline `--json status` still
    parses 3 tasks; scratch removed.
  - Acceptance project (the task's verification venue): AGENTS.md replaced
    with an instance of templates/AGENTS.md adapted to the project (phase-
    constraint rule kept from the T-034 fixture); CAE.md gained a dated note
    recording the alignment; its CAE.md/TASKS.md/PROGRESS.md already
    followed the formalized formats (they were the templates' source).
- Parser facts confirmed from tasks.rs while writing the template: task
  markers must be exactly "- [ ]"/"- [x]"/"- [X]" at line start; ids are
  letters{1,10}-alnum{1,10} starting with a digit; fences (` / ~~~) skip
  lines; headings set sections; hash covers id+text+completion.
- No code changes. README layout tree already listed templates/ (now real).

## T-039: Release packaging scripts - complete (prepared, NOT published)

- Created `scripts/` with `package.ps1` (Windows), `package.sh`
  (Linux/macOS) and a README (usage, package contents, why the plugin ships
  as source, pre-packaging test expectations).
- Both scripts: read the version from `Cargo.toml` [workspace.package]
  and the plugin version from `plugins/opencode/package.json`; optional
  `--with-tests` / `-WithTests` (cargo test --workspace + plugin
  typecheck/test) and `--skip-build`; `cargo build --release --locked`;
  assemble `dist/cae-<version>-<platform>/` (bin/cae(.exe),
  opencode-plugin/ source bundle - src+tests+package.json+lock+tsconfig+
  README, node_modules deliberately excluded so the target machine resolves
  its own deps via npm install; templates/; specification/; docs/;
  README.md; RELEASE-NOTES.txt with commit, build time, binary SHA256,
  quick start, and the NOT-PUBLISHED status line); archive (.zip / .tar.gz)
  + .sha256; idempotent (replaces a previous package for the same
  version+platform). Neither script publishes anything - no cargo publish,
  npm publish, git tag or release creation (standing project rule).
- Verification (Windows, real run): `pwsh scripts/package.ps1 -WithTests`
  -> all tests green (171 workspace + 74 plugin), release build ok,
  artifact `dist/cae-0.1.0-windows-x86_64.zip` (1188 KB) + matching
  sha256; package contents verified (bin/docs/opencode-plugin/
  specification/templates + README + RELEASE-NOTES, commit be2cf17);
  packaged binary runs (`cae 0.1.0`); **plugin bundle installability
  proven**: fresh copy -> `npm install` (221 packages) -> `npm run
  typecheck` exit 0.
- Linux/macOS script: `bash -n` syntax check passed (git bash); the sed
  version-extraction snippets and tar availability verified by executing
  them under git bash; the platform guard correctly rejects a Windows host
  (uname MINGW64 -> unsupported OS). A real Linux/macOS execution was not
  possible in this environment - honest scope, same as the TUI/Desktop
  situation in T-035.
- README.md: layout tree corrected (it listed `examples/` and a
  top-level `tests/` that never existed; now matches reality incl.
  `scripts/`); Status section updated honestly (PoC complete and verified
  per T-034; pre-release, nothing published, no license chosen; all TASKS.md
  items complete).
- dist/ is git-ignored; artifacts stay local.

## T-040: Project versioning scheme - complete (user-directed)

- User instruction: the project needs a semver using `YYYY.M.D+build-
  <buildnumber>` in a VERSION file that is updated each time we build and
  each time we check in.
- Scheme: calendar-versioned semver. The `VERSION` file at the repo root
  holds the full version `2026.12.11+build-<N>` (UTC date; month/day NOT
  zero-padded so the date part stays valid semver; N monotonic, bumped on
  every refresh). The date part is also the crate/package version in
  `Cargo.toml` [workspace.package], `Cargo.lock` and the plugin
  `package.json`/lockfile (crates.io does not accept build metadata, so
  the publishable version is the date part).
- `scripts/update-version.ps1` + `update-version.sh` (POSIX): bump the
  build number, write VERSION, sync the date part into Cargo.toml
  (section-scoped regex / sed), Cargo.lock (the three workspace member
  entries) and the plugin package (`npm version --no-git-tag-version
  --allow-same-version`).
- `scripts/install-hooks.ps1` / `.sh`: install the git pre-commit hook
  that runs update-version.sh and stages VERSION/Cargo.toml/Cargo.lock/
  plugin package files - every check-in refreshes the version and commits
  it. Hooks are per-clone: run the installer once per working copy;
  `git commit --no-verify` is the escape hatch. Hook installed in this
  working copy.
- Packaging scripts (package.ps1/package.sh) now call update-version on
  every build; artifact names use the full version
  (`cae-2026.12.11+build-<N>-<platform>`); VERSION ships inside the
  package; RELEASE-NOTES shows the full version.
- Docs: README.md gains a Versioning section; scripts/README.md gains a
  Project versioning section + updated package layout; the three
  specification/protocol.md example values updated 0.1.0 -> 2026.12.11.
- Bugs found and fixed during verification: (1) the first ps1 regex
  replacement doubled the closing quote on the Cargo.toml version (wrote
  `version = \"2026.12.11\"\"`) - fixed to a group-based replacement plus
  a clean-semver sanity check; (2) the initial not-found check misfired on
  idempotent reruns (identical content) - replaced with a match-count
  check.
- Verification: update-version.ps1 run repeatedly (build-1..4) and
  update-version.sh under git bash (build-5); `bash -n` clean on both
  sh scripts; diffs inspected - only the intended version fields change;
  `cargo test --workspace` 171/171 green; `cae --version` ->
  `cae 2026.12.11`; plugin typecheck exit 0 + 74/74 tests pass.

## T-041: One-command release build scripts - complete (user-directed)

- User instruction: a PowerShell script (and a .sh equivalent) to build a
  release; the release files must include the SEMVER. Scope decision
  (user-confirmed): a one-command wrapper delegating to the existing
  package scripts - no logic duplication, no git tag, nothing published.
- `scripts/release.ps1` + `scripts/release.sh`: delegate to
  `package.ps1`/`package.sh` (version refresh -> test suites ->
  release build -> package), then ENFORCE the SEMVER requirement on the
  finished release:
    1. artifact name carries the full version (YYYY.M.D+build-<N>)
    2. the package contains VERSION and it matches the repo VERSION
    3. RELEASE-NOTES.txt carries the full version
    4. the packaged binary reports `cae <date part>` (cargo cannot
       carry build metadata in CARGO_PKG_VERSION)
  A failed check aborts with a `PROBLEM:` list; success prints a
  summary (version, artifact, sha256, verification). Flags:
  `-SkipTests`/`-SkipBuild` (ps1), `--skip-tests`/`--skip-build`
  (sh). Still PREPARES, never publishes (standing rule).
- Executable-bit fix: the `.sh` scripts had been committed as 100644
  (non-executable), so they could not be run directly on Linux/macOS
  checkouts; modes set to 100755 (git update-index --chmod=+x).
- scripts/README.md: release scripts in the table + usage; SEMVER
  enforcement explained.
- Bugs caught during development: (1) release.ps1 splatted an argument
  array - switch parameters cannot bind positionally; switched to a
  hashtable splat. (2) release.sh had an inverted skip-build condition.
- Verification (Windows, real run): `pwsh scripts/release.ps1` ->
  all test suites green (171 workspace + 74 plugin), release build
  compiled as v2026.12.11, artifact
  `dist/cae-2026.12.11+build-7-windows-x86_64.zip` (1216 KB) + sha256
  `293fe4ef...`, all four SEMVER checks passed, VERSION inside the zip
  = `2026.12.11+build-7`. release.sh: `bash -n` clean; a real
  Linux/macOS execution was not possible in this environment (platform
  guard rejects Windows) - honest scope, same as T-039.

## T-042: Global plugin install - investigated, verified, documented (no code change)

- User question: can the OpenCode plugin be installed globally? Answer:
  YES - verified against the installed OpenCode 2.4.6.
- Method (user config never touched): sandboxed the config home via
  XDG_CONFIG_HOME / USERPROFILE env overrides in temp dirs; placed the
  plugin package at `<sandbox>/opencode/plugins/cae` (the global config
  dir is `<config-root>/opencode` - the first tests failed only because
  files were placed one level too high); ran `opencode run --standalone`
  with `--print-logs --log-level debug` in scratch git projects.
- Findings (machine-verified):
  - A plugin package directory in the GLOBAL config dir's `plugins/`
    subdirectory is discovered and loaded for every project: debug log
    `loading plugin id=<...>\opencode\plugins\cae` + source-file hot-reload
    watchers. Config dir = `~/.config/opencode` (Windows
    `C:\Users\<user>\.config\opencode`); the CLI honors XDG_CONFIG_HOME
    (global dir = `/opencode`).
  - Project-local discovery scans the directory OpenCode is STARTED FROM;
    passing a project only as a directory argument did not discover its
    `.opencode/plugins/` (run --standalone). With CWD=project, BOTH the
    global and the project-local copy loaded.
  - Global + project-local copies BOTH load (duplicate id) - install one
    way only.
  - `opencode plugin list` queries the RUNNING (managed) service, not
    local config files - it showed the user's real service plugins even
    under a sandboxed config home; definitive check for directory plugins
    is the server log line `[cae] plugin v... loaded`.
  - The plugin's own projectDir comes from `ctx.location.project.canonical`
    (per-instance), so a global install stays per-project for the
    controller (reads each project's `.cae/controller.json`; idle where
    none exists). No CAE code change needed.
- A stray managed-service start attempt during testing was refused by the
  port conflict with the user's real service (28894) - no impact; user
  service verified healthy and untouched afterwards; all sandbox dirs and
  test processes removed.
- Docs updated with the verified facts + caveats: plugins/opencode/README.md
  (Install section restructured: per-project / global-verified / one-way-only
  / verify-via-server-log), docs/installation.md, docs/troubleshooting.md,
  docs/opencode-integration-notes.md (discovery bullet + Desktop section:
  global discovery now machine-verified, CAE acceptance was project-scoped).
- NOT done (needs user OK - touches user config): an actual global install
  on this machine (`~/.config/opencode/plugins/cae` + npm install).

## Global plugin install performed (user-approved, 2026-12-11)

- Follow-up to T-042 ("do it"): the CAE OpenCode plugin is now installed
  GLOBALLY on this machine at `C:\Users\tedn\.config\opencode\plugins\cae`
  (source bundle: src, tests, package.json, package-lock.json, tsconfig.json,
  README.md - no node_modules copied; `npm install` run there, 221
  packages, exit 0; plugin version 2026.12.11).
- The user's existing global config was otherwise untouched: opencode.json /
  opencode.jsonc / package.json / node_modules / dcp.jsonc / cli.json /
  service.json all unmodified; only the new `plugins\` subdirectory was
  added.
- Verified on the REAL config (no env overrides, standalone private server -
  the user's 28894 service untouched): `opencode run --standalone` in a
  scratch project logged `loading plugin id="C:\Users\tedn\.config\
  opencode\plugins\cae" entrypoint=.../src/index.ts` alongside the user's
  DCP and tps-meter plugins; the run completed cleanly ("ok", zero
  ERROR/WARN lines, user's real model used).
- The background service (28894) will load the plugin on its next restart -
  NOT restarted by this work (the active session may depend on it). The
  plugin is idle in projects without `.cae/`.

## T-043: Release package installers - complete (user-directed)

- User requirement: the release build must include the binaries and
  installation instructions, plus a PowerShell and a bash installation
  script so a user can simply download and run; and installations should
  ALWAYS go to OpenCode as GLOBAL (per-user instruction).
- New `scripts/install.ps1` + `scripts/install.sh` (shipped at the
  package root by package.ps1/package.sh):
  - copy the cae binary to an install dir (Windows default
    %LOCALAPPDATA%\cae\bin, Unix default ~/.local/bin; -InstallDir /
    --install-dir; optional -AddToPath / --add-to-path adds it to PATH,
    otherwise guidance is printed - never silently).
  - install the OpenCode plugin GLOBALLY - the OpenCode config directory's
    plugins/ folder (~/.config/opencode/plugins/cae; 
    honored) - replacing any existing copy, then npm install (Node >= 20 +
    npm checked; -SkipPlugin / --skip-plugin for binary-only). Global-only
    by design (one install, every project); the controller stays
    per-project and the plugin is idle without .cae/.
  - print next steps (restart OpenCode; cae init; cae start/...).
  - they only add files; never modify existing OpenCode config; never
    publish.
- Packaging: install.ps1/install.sh copied into the package; RELEASE-NOTES
  quick start rewritten around the installers; Plugin line updated.
- Docs restructured global-first: docs/installation.md (installer = the
  standard path; manual global copy; project-local demoted to an
  alternative with the both-load warning), plugins/opencode/README.md
  (Install section: global standard + what the installers do, per-project
  as "alternative - not what the installers do"), scripts/README.md (new
  "The installers" section + package tree).
- Release rebuilt: scripts/release.ps1 -> dist/cae-2026.12.11+build-13-
  windows-x86_64.zip (1193 KB) + sha256 0127a695...; all SEMVER checks
  passed; package contains bin/, opencode-plugin/, templates/,
  specification/, docs/, install.ps1, install.sh, README, VERSION,
  RELEASE-NOTES. (build-13 binary = build-12 binary; only the notes wording
  changed between them; stale build-7/11/12 artifacts removed.)
- Verification: install.ps1 REAL run from the build-11 package -> binary
  installed + verified (cae 2026.12.11), PATH note correct (opt-in), global
  plugin REPLACED (221 packages, npm install ok), user config verified:
  only plugins/ added, all pre-existing files intact. install.sh: bash -n
  clean; full logic run under git bash with an isolated fake package +
  fake HOME (binary + version verified, global plugin into the fake home +
  npm install, exit 0); --help shows usage only (an ordering bug - banner
  before arg parsing - caught and fixed); --skip-plugin run + unknown-arg
  exit 2 verified. Real Linux/macOS execution still not possible here
  (honest scope, as T-039/T-041).
- scripts/install.sh committed executable (100755).

## T-044: Distribution link integrity - complete (user-reported)

- User report: the distribution did not include the images folder, so the
  packaged README.md had a broken image link.
- Programmatic audit of every relative link/image in the shipped files:
  the README also linked scripts/README.md (not shipped), and
  docs/plugin-development.md linked ../crates/cae-protocol/src/,
  ../plugins/opencode/ and ../plugins/opencode/tests/ (source-only paths).
  All other relative links resolved (docs cross-links, ../specification/*,
  plugin README, templates, specification - no relative links there).
- Fixes:
  - package.ps1 / package.sh now ship `images/` (cae-logo.png, 1.16 MB -
    the packaged README renders intact offline) and `scripts/README.md`
    (under `scripts/`, the packaging/versioning/installer docs).
  - The three source-only links in docs/plugin-development.md became
    absolute GitHub URLs (resolve in both repo and package contexts);
    `../specification/` links stay relative (specification ships).
  - Package content lists updated (script headers, scripts/README tree).
- Rebuilt: dist/cae-2026.12.11+build-15-windows-x86_64.zip (2113 KB) +
  sha256 3ff26d36f57a37ac77d18d6d271321b46ddce502609eb278c89d9ed36416bf08.
  Binary unchanged since the last full test run (build-12; docs/tooling
  changes only, so packaged with -SkipBuild); stale build-13 artifact
  removed.
- Verification: link check over the packaged README.md + docs/*.md +
  opencode-plugin/README.md -> 27 relative links/images checked,
  0 broken; zip entries verified (images/cae-logo.png and
  scripts/README.md present; sha256 file matches).

## T-045: Installer PATH setup - complete (user-reported)

- Both installers now persist the binary directory on PATH by default and
  instruct users to restart their shell. The legacy add-to-path switches
  remain accepted. Windows uses the user PATH; the Unix installer updates
  startup files for bash, zsh, fish or sh, and reports unsupported shells.
- Updated installation guidance and generated release notes. Existing
  release archives were not rebuilt and still contain the older installers.
- Verification: `pwsh -NoProfile -File scripts\tests\install-path.ps1`
  passed with user-PATH access intercepted, including repeat installs and a
  trailing separator. Git Bash `scripts/tests/install-path.sh` passed with
  isolated HOME, repeated installs, special-character paths, bash startup
  files, zsh/fish file creation and unsupported-shell errors. Real
  Linux/macOS, zsh and fish execution were not available here. Shell syntax
  and PowerShell parsing passed; no actual user PATH or OpenCode config was
  changed.

## T-046: OpenCode slash command parity - complete (user-requested)

- Added `/cae-init`, `/cae-start`, `/cae-models`, `/cae-switch`,
  `/cae-cancel-switch`, `/cae-clients`, `/cae-logs` and `/cae-doctor`.
  Existing status/stop/halt use the CLI when no controller is available.
  CLI execution uses argument arrays, the project root and a standard-install
  fallback if the server PATH lacks `cae`.
- `/cae-start` selects the invoking session, refusing to rebind an active
  controller owned by another session or client. A real OpenCode check exposed
  that synthetic output can wake the model and become model input, contrary to
  the old documentation. With the user's choice, results now use session
  forms instead; the form must be dismissed.
- Verification: `npm run typecheck` and `npm test` pass (79 tests). An isolated
  OpenCode 2.4.6 server with a real CAE binary verified command registration,
  `/cae-init`, `/cae-start` from a different session (the registered session
  matched), form creation and dismissal, `/cae-logs --limit 1`, `/cae-doctor`,
  and no model execution or inbox entries from the final form implementation.
  The empty task list led to BLOCKED as expected. Desktop/TUI rendering was not
  manually checked. The isolated controller/server were stopped and fixture
  removed. With the user's approval, the four changed source files were copied
  into the existing global plugin and hash-checked. The already-running
  OpenCode service listed `/cae-init`, `/cae-start`, `/cae-logs` and
  `/cae-doctor` for the user's project without a service restart. Existing
  release archives were not rebuilt.

## T-047: Release documentation alignment - complete (user-requested)

- Updated the root quick start, installation and OpenCode guides, client
  interface and command specifications to describe the slash commands,
  invoking-session start, forms, CLI prerequisite and verification limits.
  Corrected the older integration notes and updated both installers' next
  steps and both generated release-note templates.
- Verification: Windows and Git Bash isolated installer PATH tests passed;
  edited PowerShell scripts parsed and Bash scripts passed `bash -n`.
  Checked 26 relative links in the changed documentation (zero broken) and
  `git diff --check` passed. No release was rebuilt or published; existing
  archives remain stale. Desktop/TUI form rendering remains unverified.
