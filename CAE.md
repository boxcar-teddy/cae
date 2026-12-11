# CAE — Current execution state (CAE.md)

This file is the human-readable CAE execution state for the CAE project itself.
The AI maintains it; the controller's `.cae/state.json` is authoritative.

```yaml
cae:
  state: INACTIVE
  shutdown_requested: false
  halt_requested: false
  switch_requested: false

model:
  active: ai-box/Qwen4-35B-A3B
  pending: null
  previous: null

task:
  current: null
  last_completed: T-047
  next: null

blockers: []
last_updated: 2026-12-11T22:42:05Z
```

## Notes

- The `state: INACTIVE` above is a human-readable development-session flag,
  NOT controller state. The CAE controller has never been run on this
  project (no `.cae/`, no state.json, no controller process), so this
  project is not dogfooding CAE yet - consistent with the decision to keep
  building the plugin before running it for real. Autonomous execution IS
  now demonstrated end-to-end against a real OpenCode session (T-034 PASS:
  continuation, STOP, restart, HALT all verified; see PROGRESS.md), though
  this project itself still does not run under CAE.
  Starting CAE for real is `cae init` + `cae start` (a control command through
  the controller), not an edit to this file.
- Research phase completed; see PROGRESS.md and docs/opencode-integration-notes.md.
- Controller runtime complete and verified against a simulated client (T-003..T-018, T-033).
- CLI phase COMPLETE (T-019..T-024): init, start, stop, halt, status, models,
  switch, cancel-switch, clients, logs, doctor — all with human and `--json`
  output, tested (168 workspace tests). Conventions: exit 0 success / 1 error
  (incl. usage errors) / 2 doctor failure; success payloads on stdout, errors
  on stderr (JSON with --json).
- OpenCode plugin phase underway. T-025 skeleton: `plugins/opencode`
  package (package.json @opencode/plugin@2.5.1, ESM, exports →
  src/index.ts, strict tsconfig, README). T-026 controller client:
  `protocol.ts` (mirror of cae-protocol client surface), `controller-client.ts`
  (connect/reconnect w/ backoff, token auth from .cae/controller.json,
  controller-lifecycle watching, directive dispatch loop w/ honest
  CAPABILITY_UNSUPPORTED, built-in client.ping heartbeat, session-guarded
  event/report sending, `rebindSession`). T-027 event forwarding + session
  identity: `opencode-events.ts` (SDK-free pure mapper; 14 curated event
  types verified against the real EventType union), `session-binder.ts`
  (auto-bind active→most-recent + override, defensive session mapping),
  lazy bind + re-register, `ctx.event.subscribe` forwarding filtered to the
  bound session, pending-approval counting, post-register state report;
  `approval_state` capability now true. Typecheck clean; verified by
  typecheck-vs-real-SDK + a fake-OpenCode-context runtime smoke (bind,
  register-with-session, forward+filter+count, lazy bind, override; 5/5
  stable). T-028 continuation execution: `continuation.ts`
  (duplicate-continuation guard — no double prompt, no prompting a busy
  session; event-driven busy/pending state + 45s pending expiry above the
  controller's 30s watchdog) and a `client.continue` handler that submits the
  controller's structured prompt via `ctx.session.prompt` (seed guard at bind,
  feed guard from the live event stream); `continuation` capability now true.
  Typecheck clean; verified by a fake-ctx + stub-controller smoke that sends
  real `client.continue` directives (accept / dup-in-flight / busy / retry /
  busy-at-bind; 5/5 stable). T-029 cancellation: a `client.cancel` handler that
  interrupts the bound session via `ctx.session.interrupt` (resume never set)
  with honest reporting — a confirmed interrupt clears the guard; a
  busy-vs-OpenCode-idle discrepancy or an interrupt failure is surfaced as an
  unconfirmed `active_operations` entry + note, not hidden; `cancellation`
  capability now true. Typecheck clean; verified by a fake-ctx + stub-controller
  smoke sending real `client.cancel` directives (success / nothing-running /
  discrepancy / failure; 5/5 stable). Known gap: the plugin context does not
  expose the session inbox, so a not-yet-started queued continuation cannot be
  cancelled explicitly (T-034 question). T-030 model selection: a
  `client.selectModel` handler that switches via `ctx.session.switchModel` and
  confirms against `ctx.session.get` before reporting `activated` (a switch
  that never shows up is reported not-confirmed, never silently trusted), plus
  a `client.listModels` handler snapshotting `ctx.model.list` for availability
  (a listing failure surfaces as an RPC error, not "no models");
  `model_switch`/`model_list` capabilities now true. Typecheck clean; verified
  by a fake-ctx + stub-controller smoke (list+map / list-failure / switch+
  confirm / not-confirmed / switch-failure; 5/5 stable). T-027/T-028/T-029
  smokes re-run: no regression. T-031 in-client commands: `operator.ts`
  (one-shot operator RPC — `ctl.auth` then a single `ctl.*` request; the
  controller gates `ctl.*` behind the Operator role, and the plugin holds the
  token from `.cae/controller.json`, so no protocol change) and `commands.ts`
  registering /cae-status, /cae-stop, /cae-halt via `ctx.command.transform`
  (bare names; executed server-side, never through the model) with results
  posted as control-only `ctx.session.synthetic` messages (never model input);
  `controllerTarget()` fresh-reads the controller file; `in_client_commands`
  capability now true. Typecheck clean; verified by a fake-ctx + stub-controller
  smoke (status/stop/halt routing + formatting, no-controller message, RPC
  error + auth failure surfaced, zero model prompts; 5/5 stable) and the
  T-027..T-030 smokes re-run (no regression; command-registration failure is
  non-fatal by design). T-032 plugin unit tests: `plugins/opencode/tests/`
  with `node --test` + native TypeScript (no test-framework dependency;
  `npm test` added, typecheck now covers tests; suite needs Node >= 23.6,
  documented). Stub TCP controller (client protocol + operator `ctl.*`,
  per-method responders, wire-junk/drop simulation) + fake OpenCode ctx +
  74 tests across guards, event mapping, session binding, controller-client
  message handling (registration/directives/session-guard/honest errors/
  fatal-vs-retry register semantics), operator RPC, /cae-* commands, and
  real-`setup()` integration. Typecheck clean; 74/74 pass, 6 consecutive
  green runs, no orphans; src/ untouched.
- These are simulated-client / simulated-context tests, not real OpenCode
  verification; that is T-034. Session-list/bus runtime shapes are handled
  defensively and confirmed there.
- T-034 COMPLETE (acceptance PoC, real OpenCode session): acceptance project
  `C:\code\sooke-software\cae-acceptance` (dedicated `opencode serve` on port
  28901; the user's own service on 28894 untouched). Round 1 exposed a real
  gap: OpenCode 2.4.6 server mode does not emit `session.idle` in the headless
  flow, so the controller's only post-turn trigger never fired (runs stalled
  after turn 1; STOP during a busy turn could hang in STOPPING). Fixed by
  treating turn-end events (execution_succeeded/failed/interrupted) as
  first-class evaluation triggers (commit ae92872; 3 new regression tests;
  171/171 workspace tests green). Rounds 2-3 then verified every criterion
  against the real session: automatic continuation across turns without user
  input (two-phase tasks redispatched at turn end), STOP mid-task (STOPPING ->
  turn end -> INACTIVE), restart (INACTIVE -> RUNNING -> auto-dispatch), HALT
  mid-task (interrupted=yes -> HALTED -> controller exit), no further
  dispatch, no auto-restart. Evidence in PROGRESS.md and the acceptance
  project's `.cae/` records.
- T-035 COMPLETE: DCP coexistence verified (DCP + tps-meter loaded in the
  same server process as the CAE plugin during the whole acceptance run; no
  plugin errors; user config untouched, content re-verified; user's 28894
  service healthy and untouched). Desktop/TUI: reasoned + documented (server
  plugin = identical behavior for all clients; headless CLI machine-verified;
  TUI/Desktop need manual verification - steps written in
  docs/opencode-integration-notes.md). No code changes.
- T-036 COMPLETE: `specification/` created with protocol.md, commands.md,
  states.md, client-interface.md - all written from the implementation and
  fact-checked against source (three spec errors caught and fixed during the
  pass: ctl.shutdown result shape, cancel-switch temporary-controller
  behavior, switch no-controller refusal). client.getStatus/client.ping
  documented as reserved/responder-only (controller does not initiate them in
  protocol v1). README gains a Documentation section. No code changes.
- T-037 COMPLETE: user documentation set in `docs/` - installation.md,
  opencode-integration.md, models.md, plugin-development.md,
  troubleshooting.md, known-limitations.md; README Documentation section
  links specs + guides; plugin README stale T-034 references fixed with
  explicit marks for what the acceptance run did not exercise (model
  switching, /cae-* commands). Fact-check caught one real pitfall: the model
  registry loads once at controller startup and hints persist back, so
  registry edits during a run can be overwritten - documented.
- T-038 COMPLETE: `templates/` created (AGENTS.md, CAE.md, TASKS.md,
  PROGRESS.md + README). Verified end-to-end with the real binary in a
  scratch project (init -> start -> template TASKS.md parses to exactly 3
  tasks, fenced example ignored -> stop -> INACTIVE -> offline status still
  parses); acceptance project AGENTS.md is now a template instance and its
  CAE.md records the alignment. No code changes.
- T-039 COMPLETE: `scripts/package.ps1` + `scripts/package.sh` + README -
  build/bundle/zip-or-tar/checksum, plugin shipped as source bundle
  (node_modules excluded), RELEASE-NOTES with the NOT-PUBLISHED status,
  optional test gates; nothing is published (standing rule). Windows path
  fully verified end-to-end (tests green, artifact built, packaged binary
  runs, plugin bundle fresh-installs + typechecks); Linux/macOS script
  syntax-verified + version-extraction/tar checked under git bash, real
  Linux/macOS run not possible here (honest scope). README layout tree
  corrected; Status updated (PoC complete, pre-release).
- T-040 COMPLETE (user-directed addition after T-039): project versioning
  scheme - calendar-versioned semver `YYYY.M.D+build-<N>` in a root VERSION
  file, refreshed on every build and every check-in. `scripts/update-version
  .ps1/.sh` bump the build number and sync the date part into Cargo.toml,
  Cargo.lock and the plugin package; `scripts/install-hooks.ps1/.sh` install
  a pre-commit hook that refreshes + stages the version on each check-in;
  packaging scripts refresh the version on every build and ship VERSION in
  the package (artifact names carry the full version). Verified: both
  update-version scripts executed (ps1 builds 1-4, sh build 5 under git
  bash, `bash -n` clean on both sh scripts), 171 workspace tests green,
  `cae --version` -> `cae 2026.12.11`, plugin typecheck + 74 tests green,
  hook installed. Two bugs found and fixed during verification (doubled
  quote in the Cargo.toml regex replacement; a false "no change" error on
  idempotent reruns).
- T-041 COMPLETE (user-directed addition): one-command release build
  scripts. `scripts/release.ps1` + `scripts/release.sh` delegate to the
  package scripts (version refresh -> tests -> build -> package) and then
  ENFORCE the SEMVER requirement on the finished release: artifact name,
  VERSION file inside the package (must match the repo VERSION),
  RELEASE-NOTES.txt, and the packaged binary (`cae <date part>` - cargo
  cannot carry build metadata) must all carry `YYYY.M.D+build-<N>`; a
  failed check aborts with a PROBLEM list. `-SkipTests`/`-SkipBuild`
  (ps1) / `--skip-tests`/`--skip-build` (sh). Never publishes. Also fixed:
  the .sh scripts were committed non-executable (100644) - modes set to
  100755 so they run directly on Linux/macOS. Verified: release.ps1 run
  end-to-end (all tests green, release build as v2026.12.11, artifact
  dist/cae-2026.12.11+build-7-windows-x86_64.zip 1216 KB + sha256, all
  four SEMVER checks passed, VERSION inside the zip matches); release.sh
  `bash -n` clean (real Linux/macOS run not possible here - honest scope,
  same as T-039). Two bugs caught during development: array-vs-hashtable
  splatting (switches cannot bind positionally) and an inverted
  skip-build condition in the sh version.
- T-042 COMPLETE (user question: can the plugin install globally for
  OpenCode?): YES - machine-verified against OpenCode 2.4.6 using sandboxed
  config homes (XDG_CONFIG_HOME / USERPROFILE overrides; user config never
  touched). Global config dir ``<root>/opencode/plugins/`` discovery works
  (``loading plugin`` log evidence); project-local discovery is
  start-directory-based; global+local copies both load (install one way
  only); ``opencode plugin list`` queries the running service, so the
  definitive check is the ``[cae] plugin ... loaded`` server-log line. The
  plugin needs no change (projectDir is per-instance via
  ctx.location.project.canonical). Docs updated (plugin README Install
  section, installation.md, troubleshooting.md, integration notes). An
  actual global install on this machine awaits user OK (touches
  ~/.config/opencode).
- Global plugin install PERFORMED (user-approved, 2026-12-11): the plugin
  now lives at `C:\Users\tedn\.config\opencode\plugins\cae` (v2026.12.11,
  npm install done). Discovery verified on the real config (loading-plugin
  log line alongside DCP/tps-meter; clean run). The 28894 service picks it
  up on its next restart (not restarted - active session may depend on it).
  Only the new plugins\ subdirectory was added to the user's config dir.
- T-043 COMPLETE (user-directed): release package installers.
  `scripts/install.ps1` + `scripts/install.sh` ship at the package root:
  one command installs the cae binary (default dir + optional PATH add) and
  the OpenCode plugin GLOBALLY (config-dir plugins/, replacing any existing
  copy, npm install; global-only by user instruction). RELEASE-NOTES quick
  start + docs restructured global-first. Release rebuilt:
  dist/cae-2026.12.11+build-13-windows-x86_64.zip (1193 KB, sha256
  0127a695...), all SEMVER checks passed. Verified: install.ps1 real run
  (binary + global plugin replace + npm install; user config intact - only
  plugins/ added); install.sh logic-verified under git bash with an isolated
  fake home (an arg-ordering bug in --help caught and fixed); real
  Linux/macOS run not possible here (honest scope). This machine now has
  the binary at %LOCALAPPDATA%\cae\bin and the global plugin (build-11
  install; identical source to build-13).
- T-044 COMPLETE (user-reported): distribution link integrity. The release
  package now ships `images/` (the README logo) and `scripts/README.md`;
  the three source-only links in docs/plugin-development.md became absolute
  GitHub URLs. Rebuilt dist/cae-2026.12.11+build-15-windows-x86_64.zip
  (2113 KB, sha256 3ff26d36...); programmatic link check over the packaged
  README + docs + plugin README: 27 relative links/images, 0 broken.
- "CAE MODELS" (user, 2026-12-11): this project has NO .cae/ and no
  controller has ever run here - there is no live model registry for the cae
  repo itself. The only CAE-initialized project on this machine is the
  acceptance project; `cae models` there (installed global binary) reports
  its persisted registry: Qwen4_Q4 / Qwen4_Q8 / Qwen4_BF16 (ai-box
  Qwen4-35B-A3B variants, unverified, no live client, controller not
  running). Dogfooding CAE on this repo would need `cae init` + `cae start`
  (explicit user direction).
- T-045 COMPLETE: installers persist the binary directory on the user PATH
  by default and ask for a shell restart; see PROGRESS.md for verification.
  Existing release archives have not been rebuilt.
- T-046 COMPLETE: all public CAE operations have OpenCode slash commands;
  start targets the invoking session, and results use forms. Real OpenCode
  API verification passed; Desktop/TUI form rendering remains unverified.
  The global plugin source was updated with user approval; the running
  service lists the new commands. Existing release archives remain unchanged.
- ALL TASKS.md ITEMS COMPLETE (T-001..T-046). The project is at a release
  decision point: publication and licensing require explicit user
  authorization. Registry name checks done (crates.io: cae-core/cae-protocol/
  cae-cli available, "cae" taken; npm: cae-opencode + @sooke-software/
  cae-opencode available); gh CLI absent, cargo/npm not logged in -
  publication still blocked on credentials + authorization.