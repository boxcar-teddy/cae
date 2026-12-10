# CAE — Continuous Autonomous Execution

**A controlled, persistent approach to autonomous AI-assisted software development.**

A Sooke Software project.

[Project Website](https://cae.tedneustaedter.com) | [Developer Portfolio](https://tedneustaedter.com)

## What is CAE?

Continuous Autonomous Execution (CAE) is an opt-in execution protocol that allows an AI coding agent to work through a project's task list continuously, while maintaining persistent execution state and giving the developer control over when execution starts, stops or changes models.

Instead of repeatedly asking an AI to continue, the developer defines the work and authorizes CAE to proceed through it. The agent records its progress as it works, making it easier to resume after an interruption or a new session.

CAE is designed to support long-running development workflows with local and cloud-based AI models without requiring a particular model provider.

## Why CAE?

- Reduce repetitive prompting and manual intervention.
- Keep task definitions and implementation progress outside the AI's conversation context.
- Support recovery after interrupted sessions or context resets.
- Give developers explicit start, graceful stop and emergency halt controls.
- Allow model changes at task boundaries where supported by the host.
- Keep project instructions and execution state readable and versionable.

## Project structure

CAE uses four Markdown files in the project root:

```text
project/
├── AGENTS.md     # Agent instructions and execution protocol
├── CAE.md        # Persistent execution state
├── TASKS.md      # Work to be completed
└── PROGRESS.md   # Implementation and progress record
```

| File | Purpose |
| --- | --- |
| `AGENTS.md` | Defines how the agent operates, including the CAE command protocol. |
| `CAE.md` | Records execution state and pending execution controls. |
| `TASKS.md` | Defines the tasks the agent is expected to complete. |
| `PROGRESS.md` | Records completed work, validation results and relevant implementation notes. |

## Execution commands

CAE is inactive by default. Continuous execution must be explicitly authorized using `CAE START`.

| Command | Intended behaviour |
| --- | --- |
| `CAE START` | Start or resume continuous execution. |
| `CAE STOP` | Finish the current task or section, record progress and stop gracefully. |
| `CAE HALT` | Halt processing as soon as possible without intentionally finishing the current task. |
| `CAE STATUS` | Report the current execution state and progress. |
| `CAE MODELS` | Report the configured model choices. |
| `CAE SWITCH Qwen4_Q4` | Request the Q4 model for the next task. |
| `CAE SWITCH Qwen4_Q8` | Request the Q8 model for the next task. |
| `CAE SWITCH Qwen4_BF16` | Request the BF16 model for the next task. |
| `CAE CANCEL SWITCH` | Cancel a pending model change. |

`CAE STOP` is intended for a controlled shutdown. `CAE HALT` is intended for situations requiring immediate intervention.

## How it works

1. Define the project requirements and tasks in `TASKS.md`.
2. Establish agent instructions in `AGENTS.md` and initialize `CAE.md` as inactive.
3. Open the project in a compatible AI coding client and issue `CAE START`.
4. The agent selects the next eligible task, implements it and performs the required validation.
5. The agent updates `PROGRESS.md` and persistent execution state before proceeding.
6. Execution continues while authorized and work remains, subject to the host's capabilities and any blockers.

When a session is interrupted, the agent can inspect the project files to determine what has been completed and what remains. It should not treat an incomplete task as completed or assume that a new session is authorized to run indefinitely.

## Model switching

Different tasks may benefit from different models or quantization levels. CAE defines a mechanism for requesting a model change at the next task boundary rather than interrupting work in progress.

The initial model aliases are `Qwen4_Q4`, `Qwen4_Q8` and `Qwen4_BF16`. These are configuration identifiers, not a requirement to use Qwen models.

Actual model switching requires integration with an AI client or execution controller capable of selecting the requested model. A Markdown instruction alone cannot change the model serving an active session.

## Getting started

- Add the CAE versions of `AGENTS.md` and `CAE.md` to your project root.
- Create a `TASKS.md` containing your project tasks and a `PROGRESS.md` for implementation records.
- Configure your AI coding client to read and follow the project instructions.
- Issue `CAE STATUS` to inspect the initial state, then `CAE START` when ready to authorize continuous execution.

## Client compatibility and limitations

CAE is a protocol, not an inference engine or a standalone execution scheduler. Its effectiveness depends on the AI client, model, tool permissions and execution environment.

The Markdown files provide a common foundation for agent behaviour, but do not independently enforce permissions, interrupt running tools, guarantee task correctness or switch models. Reliable out-of-band command handling and emergency cancellation require host-level support. Use appropriate sandboxing, version control, backups and human review for sensitive changes.

## Project direction

CAE aims to make continuous AI-assisted development more predictable, recoverable and controllable, while keeping the developer in charge of execution.

Potential areas for further development include client integrations, automated execution control, model routing, improved recovery and more reliable command handling.

## Links

- Project website: https://cae.tedneustaedter.com
- Developer portfolio: https://tedneustaedter.com
- Developer GitHub: https://github.com/boxcar-teddy

---

**CAE — Continuous Autonomous Execution**  
Developed by Ted Neustaedter | Sooke Software | Vancouver Island, British Columbia, Canada
