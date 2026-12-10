# CAE — Continuous Autonomous Execution

**Keep AI agents working. Keep developers in control.**

A public, community-driven project by **Ted Neustaedter — Sooke Software**.

[Project website](https://cae.tedneustaedter.com) · [Releases](https://github.com/boxcar-teddy/cae/releases) · [Issues](https://github.com/boxcar-teddy/cae/issues) · [Developer portfolio](https://tedneustaedter.com)

## What is CAE?

CAE is an initiative to build a lightweight, model-independent and client-independent execution controller for autonomous AI agents.

AI coding agents often stop after finishing a task or a section of work, even when more tasks remain. Developers must repeatedly type `next` or `continue` to keep the work moving. CAE aims to remove that repetitive step without taking control away from the developer.

CAE began as a Markdown-based protocol for guiding AI coding agents. It is now evolving into a standalone execution controller with a Rust core, a command-line interface and plugins for different AI clients. **OpenCode is the first planned client integration.**

## Development status

CAE is in early development. The Markdown protocol defines the intended behaviour; the runtime controller and OpenCode integration are under development. Automatic continuation, immediate cancellation and automatic model switching must be demonstrated with real client sessions before being considered supported features.

Markdown instructions alone cannot start a new inference request after a client becomes idle, interrupt running tools or change the active model. The controller is intended to provide those missing capabilities.

## Why CAE?

- Reduce repeated manual continuation prompts.
- Work through a defined task list while execution is authorized.
- Preserve progress across context compression, session interruptions and model changes.
- Allow graceful shutdown at a task boundary or emergency cancellation immediately.
- Support local and cloud-based AI models without tying the project to one provider.
- Allow developers to add client integrations without changing the core execution logic.
- Respect project scope, tool permissions and required human approvals.

## How CAE works

The planned controller monitors an enrolled client session. When the client becomes idle, it checks whether execution is authorized, whether work remains and whether any stop, halt, approval or other blocking condition applies. If continuation is permitted, it submits another request to the client.

```mermaid
flowchart TD
    A[Authorized CAE session] --> B[Agent implements current task]
    B --> C[Validate work and record progress]
    C --> D[Client reports idle]
    D --> E{Controller checks state and remaining work}
    E -->|Continue permitted| F[Submit next request]
    F --> B
    E -->|Stop, halt, completion or blocker| G[Remain stopped or await input]
```

An idle client does not necessarily mean a task is finished. The controller must distinguish between a completed response, a completed agent turn and a verified task boundary. Incomplete work can be resumed without prematurely marking a task complete.

## Project files

The Markdown protocol uses four files in the root of a participating project:

| File | Purpose |
| --- | --- |
| `AGENTS.md` | Agent instructions, execution rules and CAE command semantics. |
| `CAE.md` | Current human-readable CAE execution state. |
| `TASKS.md` | Defined work, task status and completion criteria. |
| `PROGRESS.md` | Implementation notes, completed work, validation results and blockers. |

### CAE.md is a living state file

**The AI is responsible for reading and updating `CAE.md` as it works.** It is not simply a static instruction file.

It records whether CAE is active or inactive, the current execution state, the current and next tasks, the last completed task, active and pending models, shutdown requests, blockers and handover information. The agent should update it at task boundaries and when relevant state changes occur, and read it again when recovering from an interruption.

The planned controller will maintain authoritative machine-readable control state separately from these human-readable files. It will synchronize relevant status with `CAE.md`. An agent editing Markdown must not be able to cancel an operator's halt or grant itself permission to restart.

## Command reference

CAE starts inactive. The operator must explicitly authorize autonomous execution. The following commands define the intended protocol; availability and enforcement depend on the client integration.

| Command | Intended behaviour |
| --- | --- |
| `CAE START` | Enable or resume autonomous execution. |
| `CAE STOP` | Finish the current task, validate it, save progress and stop before starting another. |
| `CAE HALT` | Immediately block further autonomous requests and cancel active processing as quickly as the client supports. |
| `CAE STATUS` | Report execution state, current task, progress and pending controls. |
| `CAE MODELS` | List registered model aliases and availability. |
| `CAE SWITCH <model>` | Request a model change at the next verified task boundary. |
| `CAE CANCEL SWITCH` | Cancel a pending model change. |

### STOP versus HALT

`CAE STOP` is a graceful shutdown. It allows the current task to reach a safe checkpoint, including testing and progress updates, but does not permit the next task to start. If the task cannot finish within configured limits, the agent should record unfinished work and stop safely.

`CAE HALT` has the highest priority. It is not a request to finish the current task. The controller must prevent further autonomous dispatch, cancel queued requests and request cancellation of active inference and tools. Existing changes are preserved; there is no automatic rollback. Any operation that cannot be cancelled must be reported honestly.

Neither command should allow autonomous execution to restart without explicit operator authorization.

### Model switching

Different tasks can benefit from different models. CAE is designed to switch models at task boundaries, saving progress and preparing a handover before activating the next model.

Example aliases:

```text
CAE SWITCH Qwen4_Q4
CAE SWITCH Qwen4_Q8
CAE SWITCH Qwen4_BF16
```

These aliases are examples, not a requirement to use Qwen or any other model. Users will be able to configure their own model registry. The incoming model should read the project files and verify the current state before continuing. Automatic switching requires a client adapter that supports and confirms model selection.

## Planned architecture

```mermaid
flowchart TD
    U[Developer / CAE CLI] --> C[CAE Core - Rust]
    C --> S[Persistent runtime state]
    C <--> P[Versioned client interface]
    P <--> O[OpenCode adapter - first integration]
    P <--> X[Future client adapters]
    O <--> M[Local or cloud AI models]
    X <--> M
```

| Component | Responsibility |
| --- | --- |
| CAE Core | State machine, continuation decisions, command priority, task boundaries, retries and recovery. |
| CAE Protocol | Versioned client contract, events and capability negotiation. |
| CAE CLI | Independent operator control, including commands while an agent is busy. |
| Client plugins | Integrate with host-specific session, inference, tool and cancellation APIs. |
| Project files | Preserve instructions, task definitions, progress and human-readable state. |

The core is intended to be written in Rust, targeting Windows, Linux and macOS. Client adapters may use the language required by their host; TypeScript is the proposed choice for OpenCode. The controller does not require llama.cpp, a particular AI model or a cloud service.

The proposed runtime directory is `.cae/`, containing configuration, model aliases, authoritative state, events and recovery information. Runtime permissions and cancellation state are owned by the controller, not the model. Credentials and sensitive runtime data must not be committed to the public repository.

## Execution states

| State | Meaning |
| --- | --- |
| `INACTIVE` | Autonomous execution is disabled. |
| `RUNNING` | Authorized work is in progress. |
| `STOPPING` | Graceful shutdown requested; finish the current task only. |
| `HALTING` | Emergency cancellation is in progress. |
| `HALTED` | Execution is halted; explicit authorization is required to restart. |
| `SWITCHING` | A model transition is pending or in progress. |
| `BLOCKED` | Execution cannot safely proceed. |
| `COMPLETED` | All assigned work has been verified as complete. |

These states describe the intended controller design. Client disconnects or unconfirmed cancellation must not be reported as successful halts.

## Client integrations

| Client | Status |
| --- | --- |
| OpenCode (Desktop and terminal) | First integration; development and compatibility testing required. |
| GitHub Copilot / VS Code | Potential future integration. |
| Claude Code | Potential future integration. |
| OpenAI Codex | Potential future integration. |
| Kilo Code, Roo Code, Cursor, Gemini CLI and other agents | Potential community integrations. |

Each adapter should advertise the capabilities it actually supports, including idle detection, continuation, cancellation, model discovery and switching. Unsupported functions must be reported rather than simulated or silently ignored. Support for one interface or version of a client does not imply support for every version.

## Getting started

### Experiment with the Markdown protocol

1. Visit the [CAE website](https://cae.tedneustaedter.com) and check [GitHub Releases](https://github.com/boxcar-teddy/cae/releases) for available starter templates.
2. When the templates are available, place `AGENTS.md` and `CAE.md` in your project root. Merge instructions carefully if your project already has an `AGENTS.md`.
3. Create `TASKS.md` with the work to be completed and `PROGRESS.md` to record implementation progress.
4. Configure your AI client to read and follow the project instructions.
5. Issue `CAE STATUS`, then `CAE START` when ready.

This is a prompt-based experiment, not a guarantee of automatic continuation. Use the client's native cancellation control if immediate interruption is required. Controller installation instructions will be added when a tested integration is available.

### Follow or contribute to development

```bash
git clone https://github.com/boxcar-teddy/cae.git
cd cae
```

This is the primary public source repository, not just a release distribution location. Build and installation instructions will be documented as the implementation becomes available.

## Initial development priorities

1. Prove automatic continuation in an actual OpenCode session using a minimal Rust controller and client adapter.
2. Implement independent START, STOP, HALT and STATUS controls, with persistent state and cancellation safeguards.
3. Prevent duplicate dispatch, infinite loops and unauthorized continuation; handle errors and required approvals.
4. Add configurable model aliases, task-boundary switching and verified handovers.
5. Implement restart recovery, progress monitoring and support for independent project sessions.
6. Document and test the versioned adapter interface so contributors can build integrations for other clients.
7. Prepare cross-platform packaging and release instructions after the core functionality is verified.

Testing with simulated clients is useful, but real client integration tests are required before claiming that an integration works.

## Community contributions

CAE is being developed publicly, and participation is welcome. Developers interested in Rust, AI agent orchestration, client integrations, testing or documentation are encouraged to follow the project.

- Report problems or propose features through [GitHub Issues](https://github.com/boxcar-teddy/cae/issues).
- Discuss proposed integrations and protocol changes before undertaking large changes.
- Keep client-specific implementation out of the core.
- Include tests and describe limitations when proposing changes.
- Never include credentials, private project data or secrets in issues or pull requests.

The project license and formal contribution terms are pending. Public repository access does not itself grant an open-source license; contributors should check the published terms before submitting code or redistributing it.

## Related projects

CAE focuses on **when an AI agent should execute, continue, stop or change models**. It complements other independent Sooke Software initiatives:

- [AGATE](https://agate.tedneustaedter.com) — AI governance, assurance, testing and enforcement.
- [Bauer MCP](https://bauermcp.tedneustaedter.com) — MCP tool development and integration.
- [SHOCK](https://shock.tedneustaedter.com) — optimized local AI inference for AMD Strix Halo hardware.

These projects are not required to use CAE.

## Links

- Website: https://cae.tedneustaedter.com
- Source: https://github.com/boxcar-teddy/cae
- Releases: https://github.com/boxcar-teddy/cae/releases
- Developer: https://tedneustaedter.com

---

**CAE — Continuous Autonomous Execution**

Developed by Ted Neustaedter | Sooke Software | Vancouver Island, British Columbia, Canada
