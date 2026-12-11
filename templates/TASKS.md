# TASKS.md — task list

The task list CAE works through. Rules for what counts as a task (the CAE
parser):

- A task is a list item marked `- [ ]` (open) or `- [x]` / `- [X]` (done).
- An optional leading identifier is the task id used in prompts, status and
  logs: letters, a dash, then something starting with a digit (`T-001`,
  `TASK-12`; ordinary hyphenated words do not qualify).
- Indented task lines are subtasks; they participate in document order.
- Lines inside fenced code blocks are ignored — keep every example fenced so
  it does not become a task.
- The nearest heading above a task is its section.
- The file content is the progress signal: marking tasks `[x]`, adding or
  removing tasks is what tells CAE that progress happened. A run that
  dispatches many turns without changing this file will hit the no-progress
  limit.

Work top-down. Mark a task `[x]` only when it is implemented and verified.

```text
Example (inside a fence, therefore NOT a task):
- [ ] T-999 This line is ignored by the parser.
```

## 1. Getting started

- [ ] T-001 Describe the first task clearly enough to work without asking
- [ ] T-002 Describe the second task (same rule)

## 2. Next phase

- [ ] T-003 Describe the third task