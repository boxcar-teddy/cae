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