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
  last_completed: T-023
  next: T-024

blockers: []
last_updated: 2026-12-10T23:30:00Z
```

## Notes

- Autonomous execution for this project has not been started (INACTIVE).
- Research phase completed; see PROGRESS.md and docs/opencode-integration-notes.md.
- Controller runtime complete and verified against a simulated client (T-003..T-018, T-033).
- CLI phase: `cae init` (T-019), `cae start` (T-020), `cae stop`/`cae halt`
  (T-021), `cae status`/`models`/`switch`/`cancel-switch`/`clients`/`logs`
  (T-022), and `cae doctor` (T-023) implemented and tested; cae-cli is a
  lib+bin crate with shared test helpers in tests/common/. Bugs found and
  fixed with regression tests: T-020 (resume-path startup grace,
  continuation-prompt step numbering), T-021 (Windows handle-inheritance
  leak), T-022 (test cleanup ordering; ModelInfo.available now None while
  unverified).
- These are simulated-client tests, not real OpenCode verification; that is T-034.
- Next: T-024 (exit codes and error conventions across all commands), then
  the OpenCode plugin (T-025..T-032).