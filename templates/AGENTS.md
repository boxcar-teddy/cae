# AGENTS.md — project instructions for AI coding agents

Instructions for AI coding agents working in this project. CAE (Continuous
Autonomous Execution) may drive this project: when it does, the controller
resumes you automatically after each turn and dispatches work from
`TASKS.md`.

<!-- Replace this comment with a short project description: purpose, layout,
     build/test/run commands. -->

## Working rules

1. Read `CAE.md` (current execution state), `TASKS.md` (task list) and
   `PROGRESS.md` (history) before starting work.
2. Work on the next incomplete task in `TASKS.md`, top-down order. Completing
   several tasks in one turn is fine — each must be fully done and verified.
3. Mark a task `[x]` in `TASKS.md` only when it is implemented **and**
   verified (tests run, or documented manual verification). Never mark
   placeholder work as complete.
4. Append what was done, decisions made, and verification evidence (commands
   and outcomes) to `PROGRESS.md`.
5. Update `CAE.md` at every task boundary: state, current / last_completed /
   next task, blockers, timestamp.
6. Do not wait for, or ask the user for, a "next" instruction. If CAE is
   running, the controller redispatches you at the end of your turn; if you
   can keep working, keep working.
7. Respect CAE control commands (CAE START / STOP / HALT / STATUS / MODELS /
   SWITCH / CANCEL SWITCH) if they appear in your instructions or session. A
   STOP or HALT recorded by the controller ends work at the current task
   boundary — finish cleanly and update the state files. Never override the
   controller by editing `CAE.md` or `TASKS.md` to fake state.
8. Do not run `cae` commands and do not modify anything under `.cae/` — the
   controller owns that directory.
9. If blocked, record the blocker in `CAE.md` and `PROGRESS.md`, then take
   the next independent eligible task.
10. Do not push to remotes, publish packages, create releases, or choose a
    software license without explicit user authorization.

<!-- Add project-specific rules below: code conventions, verification
     commands, scope limits, files the agent must never touch (secrets,
     configurations, infrastructure). -->