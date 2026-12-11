# CAE project templates

Distributable starting points for the four project files CAE works with.
Copy them into a project root, adapt the placeholders (comments mark what to
fill in), then `cae init` and `cae start`:

```sh
cp /path/to/cae/templates/{AGENTS,CAE,TASKS,PROGRESS}.md /path/to/your-project/
cd /path/to/your-project
cae init        # creates .cae/ (runtime layout, config, example model registry)
# adapt .cae/models.toml to your models (docs/models.md)
cae start       # begin autonomous execution (needs a loaded client plugin)
```

| File | Purpose | Maintained by |
|---|---|---|
| `AGENTS.md` | Instructions for AI coding agents working in the project (the CAE workflow rules + your project rules) | You (edited rarely) |
| `CAE.md` | Human-readable execution state: yaml flag block + dated notes | The AI agent, at every task boundary |
| `TASKS.md` | The task list: `- [ ]` / `- [x]` checkbox items with `T-NNN` ids — CAE's work queue, boundaries and progress signal | The AI agent (marks `[x]` when verified); you (defines the work) |
| `PROGRESS.md` | Append-only history with verification evidence | The AI agent |

Notes:

- `cae init` does **not** seed these files — they are your project's, and
  init never overwrites anything. Copy them before (or after) init; order
  does not matter.
- The controller parses **only** `TASKS.md` (checkbox lines outside fenced
  code blocks). `CAE.md`/`AGENTS.md`/`PROGRESS.md` are read by the *agent*
  (the continuation prompt instructs it to); their content shapes behavior
  but is not machine-parsed.
- File names are configurable in `.cae/config.toml` (`[project]` section) if
  your project uses different names.
- The templates were proven in the CAE acceptance project (a real OpenCode
  session: automatic continuations, STOP/HALT, restart — see the repo
  PROGRESS.md, T-034/T-038).

Further reading: `docs/opencode-integration.md` (using CAE),
`docs/models.md` (model registry), `specification/states.md` (what the
controller does with `TASKS.md`).