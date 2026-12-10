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
  active: Qwen4_Q8        # ai-box/Qwen4-35B-A3B-UD-Q8_K_XL (session default)
  pending: null
  previous: null

task:
  current: null
  last_completed: T-020
  next: T-021

blockers: []
last_updated: 2026-12-10T20:00:00Z
```

## Notes

- Autonomous execution for this project has not been started (INACTIVE).
- Research phase completed; see PROGRESS.md and docs/opencode-integration-notes.md.
- Controller runtime complete and verified against a simulated client (T-003..T-018, T-033).
- CLI phase: `cae init` (T-019) and `cae start` (T-020) implemented and tested;
  cae-cli is a lib+bin crate. Two bugs found and fixed during T-020 (resume-path
  startup grace, continuation-prompt step numbering), each with a regression test.
- These are simulated-client tests, not real OpenCode verification; that is T-034.
- Next: T-021..T-024 (stop/halt, status/models/switch/clients/logs, doctor,
  exit codes), then the OpenCode plugin (T-025..T-032).