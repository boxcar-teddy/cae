# Known Limitations

An honest inventory of what CAE does **not** do yet, what is verified only
partially, and what is deliberate design. Last reviewed: 2026-12-11 (T-037).

## Release status

- **Pre-release.** No packages are published; you build from source
  (installation.md). No software license has been chosen (deliberately
  deferred — packaging and licensing require explicit project decisions).
- The OpenCode plugin and CLI are exercised by an automated test suite
  (171 workspace tests; 74 plugin tests) and by one **real-session acceptance
  run** (T-034: OpenCode 2.4.6, dedicated server, continuations/STOP/restart/
  HALT verified end-to-end). That is one host version on one machine — treat
  broader compatibility as unproven until more runs exist.

## Security

- **The connection token is not cryptographic.** It is derived from hashed
  process/time/stack entropy. The security boundary is that the controller
  binds **loopback only** (a non-loopback bind is rejected at config load)
  and the real boundary is the local machine: any local process that can read
  `.cae/controller.json` can act as operator or client. Documented limitation
  in the code; a real auth story (if ever needed) is a protocol change.
- Commands are only accepted from authorized channels (CLI, in-client user
  commands, dedicated hooks) — AI-generated text is never parsed as a
  command. This is a design rule, but a malicious plugin could still send
  `ctl.*` over an authenticated connection; the token is the only gate.

## Scope

- **One controller per project; one active client per project.** A newer
  client registration replaces the previous one (latest wins). There is no
  multi-project daemon and no fan-out to several clients.
- **`BLOCKED` waits for a human.** By design the controller stays alive when
  blocked, but nothing auto-recovers: fix the cause and `cae start`.
- **Startup grace:** a controller that is never started exits after 300 s —
  CAE never runs unattended without being started.
- **`cae switch` requires a running controller.** A queued switch with
  nothing to commit it at a boundary is never honored; the CLI refuses.

## OpenCode integration (current plugin)

- **OpenCode V2 only** (`@opencode/plugin` >= 2.x). V1-era environments are
  not supported (V1 plugins still load in V2 servers — DCP does — but CAE
  itself targets the V2 API).
- **`task_reporting` capability is not implemented.** Progress is inferred
  from `TASKS.md` content only; the controller accepts reports from clients
  that implement them, but the OpenCode plugin does not send any yet.
- **Headless servers do not emit `session.idle`** (OpenCode 2.4.6, verified
  in T-034). CAE does not depend on it — turn-end events are the primary
  trigger — but the finding means CAE's behavior on *other* hosts depends on
  those hosts reporting turn-end events (a client-interface requirement).
- **TUI and Desktop are not machine-verified.** The plugin is server-side, so
  behavior should be identical for any client of a loading server, and the
  headless CLI path is fully verified; the interactive paths were reasoned
  about and manual verification steps documented
  (opencode-integration-notes.md), not executed.
- **Session binding details** (documented in `plugins/opencode/README.md`):
  `session.list` pagination is not followed beyond the first page; the
  pending-approval count is tracked from events (a permission already pending
  when the plugin binds is not counted until it is asked/replied again); the
  continuation guard's busy/pending state is plugin-local (a controller
  restart does not reset it; the live event stream re-syncs it); a
  continuation submitted but not yet started cannot be explicitly cancelled
  (the plugin context does not expose the session inbox — a halt while such a
  message is queued surfaces as an unconfirmed operation); model-switch
  confirmation relies on the session reflecting the new model within a ~2.4 s
  window; registry `model_id`s must equal the client's model identifiers.
- **Register-time race (known UX wrinkle).** The plugin binds at session
  creation and reports idle before any prompt is submitted, so a user's first
  prompt can land in the same turn as the first continuation. Observed in
  T-034 round 1; not a correctness bug (the model merged the instructions),
  but binding CAE to a dedicated session avoids it.

## Model behavior (observed, not a bug)

- **The AI batches work per turn.** In the acceptance runs the model
  completed several tasks in one turn despite one-task-per-turn prompts.
  CAE's contract is task-list-driven: it dispatches until everything is `[x]`
  and then completes. Per-turn granularity is the host/model's behavior.
- **`no_progress_count` counts dispatches, not failures.** It increments at
  every dispatch and resets only when `TASKS.md` changes (or a progress report
  arrives). A long run of productive turns that never edits TASKS.md will hit
  the no-progress limit — the AGENTS.md convention (mark tasks `[x]` as you
  complete them) is what keeps the counter healthy.

## Platform notes

- Developed and verified on **Windows**; the Rust code is platform-independent
  and the test suite runs on Windows. Linux/macOS packaging scripts are
  prepared in T-039 but the release artifacts themselves are untested
  (nothing is published).
- Atomic file writes use temp-file + rename; on Windows (no
  rename-over-existing) that means delete-then-rename with retries. A
  corrupted `state.json` is never silently overwritten — it is backed up and
  recovery is logged.