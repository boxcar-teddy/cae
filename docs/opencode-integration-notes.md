# OpenCode Integration Notes (verified research)

Verified against the environment on 2026-12-10:

- OpenCode CLI: `v2.4.6` (V2 plugin API).
- npm package `@opencode/plugin`: latest `2.5.1` (V2 SDK). Dist-tags: latest/beta/dev.
- Node `v26.13.0`, npm `11.20.0`, Rust `1.92.0`.

## Plugin system (V2)

Source: https://opencode.ai/docs/plugins/ and /docs/build/plugins (+ /server), fetched 2026-12-10.

- A plugin is a package with parts; the **server part** (`.` or `./server` export) runs inside the
  OpenCode server with `@opencode/plugin`. TUI part (`./tui`), GUI part (`./gui-experimental`), RPC part (`./rpc`).
- Server plugin shape:

```ts
import { Plugin } from "@opencode/plugin"
export default Plugin.define({
  id: "cae",
  async setup(ctx) { /* returns optional cleanup fn */ },
})
```

- Discovery: OpenCode loads `.ts`/`.js` files and immediate plugin package directories from every
  discovered `.opencode/plugins/` directory. Global = the config directory's `plugins/` subdirectory
  (config dir = `~/.config/opencode`, or `$XDG_CONFIG_HOME/opencode` where XDG is honored — the CLI
  honors `XDG_CONFIG_HOME`, verified 2026-12-11). Project-local discovery scans the directory
  OpenCode is started from (verified: a project passed only as a directory argument was not scanned
  in `run --standalone` mode). A package directory present BOTH globally and project-local loads
  twice (verified) — install one way only. A local plugin directory with `package.json` `name` +
  `exports` loads parts through them; without
  them it uses root file names `server` (else `index`), `tui`, `rpc` with `.ts`/`.tsx`/`.js`.
- Plugin config in `opencode.json(c)` `plugins` array; object form passes `options` read via `ctx.options`.
- `ctx.location` = `{ directory, workspaceID?, project: { id, directory, canonical } }` — the location
  this plugin instance is loaded for (not every session it can access).
- V1 plugins still load (DCP etc. are V1-era packages). V1 support requires OpenCode >= 1.18.29.
  CAE targets V2 only (OpenCode >= 2.x); documented as a limitation for V1 users.
- Desktop: GUI part adds panels/commands/settings; server part works for any client connected to the
  same server. TUI-only plugins go in `cli.json`. A server-part plugin is used by both TUI and Desktop
  as long as the server loads it (global config recommended for Desktop).

## Plugin context API (verified from /docs/build/plugins/server)

- Events: `ctx.event.subscribe({ types?: EventType[], signal?: AbortSignal }): AsyncIterable<event>`;
  each event `{ id, created, metadata?, type, durable?, location?, data }`. Plugins never receive
  `server.connected`. Unknown type names ignored with warning.
- Sessions:
  - `ctx.session.list({ directory, limit })` (paginated, `cursor.next`)
  - `ctx.session.active()` — "sessions whose agent is running right now; sessions missing are idle"
  - `ctx.session.get({ sessionID })`, `ctx.session.create({ title })`
  - `ctx.session.prompt({ sessionID, text, delivery?: "steer"|"queue" })` — returns once queued,
    not when finished. Starts the agent (unless resume=false). **This is the continuation mechanism.**
  - `ctx.session.interrupt({ sessionID, resume?: boolean })` → `{ interrupted: boolean }`
    (`interrupted=false` means nothing was running). **Native cancellation.**
  - `ctx.session.switchModel({ sessionID, model: { providerID, id } })` — applies from next model
    call on. **Model selection.** Also `switchAgent`.
  - `ctx.session.context({ sessionID })`, `ctx.session.wait({ sessionID })` (experimental),
    `ctx.session.remove`, `ctx.session.compact`, `ctx.session.synthetic`, `ctx.session.command`.
  - `ctx.session.form.*` (structured user input), `ctx.session.instructions.entry.*`.
- Permissions: `ctx.permission.list({ sessionID })`, `ctx.permission.get`, `ctx.permission.reply`,
  `ctx.permission.hook("evaluate", ...)`. **Pending-approval detection.**
- Models: `ctx.model.list()` (available models snapshot), `ctx.model.default()`.
- Commands: `ctx.command.transform(editor => editor.add({ name, description, execute({sessionID, prompt, delivery}) }))`
  — registers slash commands runnable by the user in a session; executor runs server-side,
  independent of the model. **User control command path inside OpenCode.**
- Tools: `ctx.tool.transform(...)` — register custom tools (alternative control path).
- Storage: `ctx.storage.get/set/remove/scan` — durable JSON scoped to the plugin.
- Hooks (interception): `ctx.session.hook("prompt"|"context"|"compaction"|"generate"|"title"|
  "retry"|"http.request"|"http.response"| "model.request" | ...)`, `ctx.tool.hook("execute.before"/"after")`,
  `ctx.permission.hook("evaluate")`, `ctx.shell.hook("create.before")`.
- `ctx.app.version`, `ctx.options`, `ctx.storage`, `ctx.vcs`, `ctx.mcp`, `ctx.agent`, `ctx.provider`,
  `ctx.plugin.list()`, `ctx.worktree`, `ctx.websearch`, `ctx.experimental.generate.*`, `ctx.experimental.push`.
- Registration/disposal: transforms return `Registration` with `dispose()`; unloading plugin disposes all.

## Event types (verified from OpenAPI reference, /docs/build/api)

Full list (GET /api/event `types` filter): location.shutdown, models-dev.refreshed,
credential.updated/switched, integration.updated, provider.updated, model.updated, agent.updated,
session.created, session.agent.selected, **session.model.selected**, session.moved, session.renamed,
session.metadata.updated, session.permissions, session.viewed, session.archived/unarchived,
session.usage.updated, session.deleted, session.forked, **session.inbox.delivered/enqueued/cancelled/
delivery.changed**, **session.execution.started/succeeded/failed/interrupted**,
session.instructions.updated, session.synthetic, session.skill.activated, session.shell.started/ended,
**session.step.started/first-token/streamed/ended/failed**, session.text.*, session.reasoning.*,
session.tool.input.started/delta/ended, **session.tool.called/durable/progress/success/failed**,
session.retry.scheduled, session.compaction.started/delta/ended/failed, session.revert.*,
filesystem.changed, reference.updated, **permission.asked/replied**, plugin.updated, project.updated,
worktree.updated/resolved, command.updated, config.updated, skill.updated, pty.*, persistent-pty.*,
shell.created/exited/deleted, experimental.job.updated, form.created/replied/cancelled,
websearch.updated, experimental.push.updated, artifact.updated, env_secret.updated,
**session.status**, **session.idle**, tui.prompt.append, tui.command.execute, tui.toast.show,
tui.session.select, installation.updated/update-available, vcs.branch.updated, mcp.status.changed,
mcp.resources.change.

Event envelope: `{ id: Event.ID, created: number, metadata?: object, type: "<type>", durable?: object,
location?: Location.Ref, data: object }` (data shape is SDK-typed; inspect `@opencode/plugin` types).

Key HTTP routes (for CLI-side diagnostics/tests, not core logic):
- `POST /api/session` create, `GET /api/session/active`, `POST /api/session/:id/prompt`,
  `POST /api/session/:id/interrupt?resume=`, `POST /api/session/:id/model` (switchModel),
  `POST /api/experimental/session/:id/wait`, `GET /api/session/:id/message?type=idle`,
  `GET /api/model`, `GET /api/event`.

## CLI facts

- `opencode run [message...]`: one-shot; `-s/--session <id>` continues or creates that session ID,
  `--model provider/model#variant`, `--auto` auto-approves non-denied permissions,
  `--standalone` private server, `--server <url>` else background service, `--format json`.
- `opencode plugin add|list|check|update|remove`; `opencode service restart`.
- Acceptance-test path: persistent background service (or `opencode serve`) keeps the session and
  plugin alive after `opencode run` exits; CAE controller drives subsequent turns via the plugin's
  `ctx.session.prompt`.

## Local environment config (must be preserved)

`~/.config/opencode/`:
- `opencode.jsonc` (V2 schema): provider `ai-box` (`@opencode/ai/providers/openai-compatible`,
  baseURL `http://10.0.0.249:1235/v1`) with models — **verified identifiers**:
  - `Qwen4-35B-A3B` (name "Qwen4 35B A3B")
  - `Qwen4-35B-A3B-UD-Q8_K_XL` (name "Qwen4 35B A3B Q8 XL") — current default model
  - `Qwen4-35B-A3B-BF16` (name "Qwen4 35B A3B BF16") — **BF16 identifier confirmed to exist**
  - plus `qwen/qwen3.6-35b-a3b`, `qwen/qwen3.6-27b`, `google/gemma-4-*`, embedding model.
  All Qwen4 entries: context 1048576, output 32768, tools+reasoning supported.
- `opencode.json` (older V1-style file, also present; ai-box on port 1234, different model set).
- `cli.json`: TUI plugins (`opencode-tps-meter@latest`).
- `plugins`: `@tarquinen/opencode-dcp@latest` (Dynamic Context Pruning — CAE must coexist),
  `opencode-tps-meter@latest`.
- `package.json` deps: `@opencode-ai/plugin@1.15.13` (V1 SDK, used by installed plugins).
- `dcp.jsonc`, `service.json` present.

Implication for CAE model registry defaults (examples, user-configurable):
`Qwen4_Q4 = ai-box/Qwen4-35B-A3B`, `Qwen4_Q8 = ai-box/Qwen4-35B-A3B-UD-Q8_K_XL`,
`Qwen4_BF16 = ai-box/Qwen4-35B-A3B-BF16`. Availability must still be verified against the live
client at runtime (doctor command).

## Coexistence and client modes (T-035, verified 2026-12-11)

### DCP / tps-meter coexistence - VERIFIED

- The T-034 acceptance server (`opencode serve --port 28901`, run `b3e4704b`) loaded the user's
  global plugins in the same process as the CAE plugin: `@tarquinen/opencode-dcp@latest` and
  `opencode-tps-meter` (confirmed in `~/.local/share/opencode/log/opencode.log`, "loading plugin"
  entries; no plugin-related ERROR/WARN lines at any point).
- The entire acceptance run (multiple turns, automatic continuations, STOP, HALT, restart) executed
  with DCP active; no interference observed. CAE uses no DCP hooks; DCP prunes context, and a CAE
  continuation prompt is an ordinary prompt subject to the same pruning.
- No config damage: every file under `~/.config/opencode/` predates the CAE work (mtimes Dec 8-9,
  before the first CAE run). CAE installs as a PROJECT plugin (`<project>/.opencode/plugins/cae`)
  and requires no global registration; the user's background service (port 28894, `service.json`)
  was never touched and remained healthy (listening, PID verified after the acceptance run).
- Note: DCP is a V1-era package running under V2 compatibility. CAE targets V2 only; V1-only
  environments remain a documented limitation.

### Desktop vs TUI - reasoned, not machine-verified (honest scope)

- The CAE plugin is a SERVER plugin: every client connected to a server that loads it (headless CLI
  `opencode run`, TUI, Desktop) gets identical CAE behavior - the controller talks to the plugin in
  the server process, never to a client UI.
- VERIFIED here: headless CLI against a dedicated server (all of T-034).
- NOT verified here: TUI and Desktop. Launching the TUI needs an interactive terminal, and a default
  launch would attach to the user's existing background service (port 28894), which CAE work must not
  touch; Desktop needs the GUI app. These require manual verification:
  1. TUI: in a terminal, `opencode` in a project with the CAE plugin installed (or attached to a
     server that loads it); confirm `[cae] plugin ... loaded` in the server log and that `/cae-status`
     appears as a slash command and returns controller state.
  2. Desktop: open the project in Desktop (server loads project plugins); same checks. Per OpenCode
     docs, for Desktop use across arbitrary projects a global plugin install
     (`~/.config/opencode/plugins/`) is recommended. Global plugin DISCOVERY is machine-verified
     (2026-12-11, sandboxed `XDG_CONFIG_HOME`, OpenCode 2.4.6: `loading plugin ... plugins/cae`);
     CAE itself was acceptance-tested project-scoped (T-034) — a global install needs no CAE-side
     change (the plugin resolves each project's `.cae/controller.json` per instance).
- `opencode-tps-meter` is a TUI plugin (`cli.json`); it is independent of CAE's server plugin and the
  two coexist by design.
- Known headless-flow finding from T-034 (applies to all client modes): OpenCode 2.4.6 does not emit
  `session.idle` in the server-side headless flow; CAE therefore evaluates at turn-end events
  (execution.started/succeeded/failed/interrupted) and treats any `session.idle` as a harmless
  redundant trigger.

## Decisions derived

1. Transport: newline-delimited JSON-RPC 2.0 over TCP 127.0.0.1; port + token in `.cae/controller.json`;
   controller binds localhost only. Replaceable transport behind a trait.
2. Plugin is a thin client: forwards events, executes controller directives (continue/cancel/
   switchModel), and registers user-invoked `/cae-*` commands without routing them through the
   model. Status, stop and halt use direct authenticated controller calls when available; other
   operations use the CLI. See [opencode-integration.md](opencode-integration.md).
3. Core owns authoritative state (`.cae/state.json`); TASKS.md checkbox parsing gives task
   boundaries and progress signal; CAE.md stays AI-maintained human-readable state.
4. CAE plugin targets V2 (`@opencode/plugin`); runtime code avoids hard SDK imports where practical
   so a missing/blocked npm install degrades gracefully.