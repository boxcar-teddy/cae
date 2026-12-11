# CAE.md — current execution state

This file is the human-readable CAE execution state. The AI working in the
project maintains it; the controller's `.cae/state.json` is authoritative
while CAE runs. The `state:` line below is a human-readable flag — it is not
controller state.

```yaml
cae:
  state: INACTIVE            # INACTIVE | RUNNING | STOPPING | HALTED | BLOCKED | COMPLETED (human-readable flag)
  shutdown_requested: false
  halt_requested: false
  switch_requested: false

model:
  active: null               # e.g. "provider/model-id" or a registry alias
  pending: null
  previous: null

task:
  current: null              # task key being worked, e.g. T-001
  last_completed: null       # e.g. T-000
  next: null                 # e.g. T-001

blockers: []                 # e.g. ["T-003: missing API credentials (raised 2026-01-01)"]
last_updated: 1970-01-01T00:00:00Z   # RFC 3339 UTC, update at every task boundary
```

## Notes

<!-- Free-form context for the next agent or model: decisions, gotchas,
     pointers. Keep entries dated and appended in a consistent order.
     Example:
     - 2026-01-01: project initialized; T-001..T-003 defined.
-->