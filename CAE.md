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
  last_completed: T-024
  next: T-025

blockers: []
last_updated: 2026-12-11T00:00:00Z
```

## Notes

- Autonomous execution for this project has not been started (INACTIVE).
- Research phase completed; see PROGRESS.md and docs/opencode-integration-notes.md.
- Controller runtime complete and verified against a simulated client (T-003..T-018, T-033).
- CLI phase COMPLETE (T-019..T-024): init, start, stop, halt, status, models,
  switch, cancel-switch, clients, logs, doctor — all with human and `--json`
  output, tested (168 workspace tests). Conventions: exit 0 success / 1 error
  (incl. usage errors) / 2 doctor failure; success payloads on stdout, errors
  on stderr (JSON with --json). Bugs found and fixed with regression tests:
  T-020 (resume-path startup grace, prompt numbering), T-021 (Windows
  handle-inheritance leak), T-022 (test cleanup ordering; ModelInfo.available
  unverified semantics), T-024 (clap usage-error exit code colliding with
  doctor's 2).
- These are simulated-client tests, not real OpenCode verification; that is T-034.
- Next: OpenCode plugin (T-025..T-032), then the real acceptance PoC (T-034).