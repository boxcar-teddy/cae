# Model Registration

CAE is model-independent: it knows nothing about specific providers or models
beyond an example seed registry. Your models live in the project's
**`.cae/models.toml`** — a simple alias → provider/model mapping that CAE uses
for display, switching and availability checks.

## The registry file

`cae init` seeds an example registry. Every entry:

```toml
[[models]]
alias = "Qwen4_Q8"                              # required; simple identifier
display_name = "Qwen4 35B A3B Q8 XL"            # optional; shown in listings
provider = "ai-box"                             # required; client-specific provider namespace
model_id = "Qwen4-35B-A3B-UD-Q8_K_XL"           # required; client-specific model identifier
context_capacity = 1048576                      # optional
output_capacity = 32768                         # optional
capabilities = ["tools", "reasoning"]           # optional
availability = "unverified"                     # optional: unverified | verified | unavailable
notes = "quantization notes"                    # optional
```

Rules (enforced by `cae doctor` and the controller):

- **Aliases** must be simple identifiers: ASCII letters, digits, `_`, `.`,
  `-`. No spaces, no punctuation that could carry payloads into shells or
  paths. Aliases must be unique.
- **`provider` / `model_id` are client-specific.** For OpenCode they are the
  provider ID and the model `id` from your OpenCode configuration (the same
  identifiers the model list reports and `switchModel` accepts). Availability
  is always verified against the live client — never assumed.
- The seeded example entries are **examples only**; adapt them to your
  setup. The seed values were verified against one local OpenCode
  configuration and will be wrong for most users.

## Availability

Each entry's `availability` is a hint that survives restarts:

- `unverified` (default) — never checked.
- `verified` — the connected client reported it available (the controller
  persists this after a successful check).
- `unavailable` — the client reported it missing, or you marked it so.

`cae models` refreshes availability live whenever a controller is running
with a `model_list`-capable client; entries show `available: true/false`, or
unknown when it could not be checked. `cae doctor` verifies the registry
against the live client and flags mismatches.

## Switching models

- `cae models` — list the registry, the active model, and any pending switch.
- `cae switch <alias>` — queue a switch. It commits at the **next task
  boundary** (never mid-turn): the controller writes a handover document
  (`.cae/handover.json`), asks the client to activate the model, and only
  continues on a **confirmed** activation. Requirements: a running
  controller, an active execution, and a client with the `model_switch`
  capability. If the client reports the target unavailable, the switch is
  refused up front.
- `cae cancel-switch` — cancel a queued (not yet committing) switch.
- `cae start` accepts a model alias to activate at start (start is a task
  boundary, so it can commit immediately).

**CAE never silently substitutes a different model.** If a switch cannot be
confirmed, the run blocks with the reason; it does not fall back to whatever
model happens to be available.

The same commands exist as control commands (`CAE MODELS`,
`CAE SWITCH <alias>`, `CAE CANCEL SWITCH`) for authorized channels
(`specification/commands.md`).

## Adding a model

1. Add a `[[models]]` entry to `.cae/models.toml` with the exact
   `provider`/`model_id` your client uses (check with `cae doctor` or the
   client's own model list).
2. `cae models` (with a controller running) to verify availability against
   the live client.
3. `cae switch <alias>` when you want to use it.

**Edit the registry while no controller is running.** The controller loads
`models.toml` once at startup and keeps its own copy; it persists availability
hints back to the file after model checks, which would overwrite edits made
while it runs. If you edit during a run, restart the controller
(`cae stop`, then `cae start`) — or simply make registry edits between runs.