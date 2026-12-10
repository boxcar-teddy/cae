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
  last_completed: T-019
  next: T-020

blockers: []
last_updated: 2026-12-10T19:00:00Z
```

## Notes

- Autonomous execution for this project has not been started (INACTIVE).
- Research phase completed; see PROGRESS.md and docs/opencode-integration-notes.md.
- Controller runtime complete and verified against a simulated client (T-003..T-018, T-033).
- CLI phase begun: `cae init` implemented and tested (T-019). cae-cli is now a lib+bin crate.
- These are simulated-client tests, not real OpenCode verification; that is T-034.
- Next: T-020..T-024 (remaining cae-cli commands), then the OpenCode plugin (T-025..T-032).