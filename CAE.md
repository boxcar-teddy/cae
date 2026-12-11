# CAE — Current execution state (CAE.md)

This file is the human-readable CAE execution state for the CAE project itself.
The AI maintains it; the controller's `.cae/state.json` is authoritative.

```yaml
cae:
  state: ACTIVE
  shutdown_requested: false
  halt_requested: false
  switch_requested: false

model:
  active: ai-box/Qwen4-35B-A3B
  pending: null
  previous: null

task:
  current: null
  last_completed: T-026
  next: T-027

blockers: []
last_updated: 2026-12-11T03:06:24Z
```

## Notes

- The `state: ACTIVE` above is a human-readable development-session flag,
  NOT controller state. The CAE controller has never been run on this
  project (no `.cae/`, no state.json, no controller process). Autonomous
  execution is not yet functional: the OpenCode plugin the controller
  dispatches to does not implement continuation / cancellation / model
  switching yet (T-027..T-032 in progress); real acceptance proof is T-034.
  Starting CAE for real is `cae init` + `cae start` (a control command
  through the controller), not an edit to this file.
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
  event/report sending), `capabilities.ts` (all false until each feature
  task lands), `logger.ts`. Typecheck clean; verified by a 4-phase stub-TCP
  smoke (register fields, ping→pong, unsupported→-32005, wrong-session→
  -32003, event notification, kill→backoff→generation-change reconnect,
  -32001 permanent-no-retry + file-change recovery, file-appears-later).
- These are simulated-client tests, not real OpenCode verification; that is T-034.
- Next: T-027..T-032 (plugin event forwarding, continuation execution,
  cancellation, model selection, in-client commands, unit tests with a stub
  controller), then the real acceptance PoC (T-034).