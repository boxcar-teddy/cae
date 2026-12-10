//! Continuation prompt construction.
//!
//! The controller does not inject a bare "continue". Each continuation
//! instructs the agent to re-read the project state files and work the next
//! eligible task, distinguishing inference completion from task completion.

use cae_protocol::messages::ModelRef;

use crate::config::Config;
use crate::tasks::Task;

/// Build the continuation prompt for the next eligible task.
///
/// `after_switch` marks prompts that follow a model handover, instructing the
/// incoming model to read the handover document first.
#[allow(clippy::too_many_arguments)] // pure prompt builder; callers pass one value each
pub fn build_continuation_prompt(
    next: &Task,
    state_reason: &str,
    attempt: u32,
    max_attempts: u32,
    remaining_tasks: u32,
    after_switch: bool,
    model: Option<&ModelRef>,
    config: &Config,
) -> String {
    let mut p = String::new();
    p.push_str("[CAE continuation — autonomous execution is ACTIVE]\n\n");
    if after_switch {
        let m = model
            .map(|m| format!("{} ({})", m.alias.as_deref().unwrap_or("?"), m.model_id))
            .unwrap_or_else(|| "a different model".to_string());
        p.push_str(&format!(
            "The execution model has been switched to {m}.\n\
             Before doing anything else, read .cae/handover.json and the project \
             instructions (AGENTS.md, CAE.md, TASKS.md, PROGRESS.md). Do not assume \
             access to the previous model's conversation history.\n\n"
        ));
    }
    p.push_str("You are operating under CAE (Continuous Autonomous Execution). ");
    p.push_str("Work the next task; do not stop after it if eligible tasks remain.\n\n");

    p.push_str("Steps:\n");
    p.push_str("1. Read CAE.md, TASKS.md and PROGRESS.md (AGENTS.md if not already loaded).\n");
    if let Some(section) = &next.section {
        p.push_str(&format!("2. Current section: {section}\n"));
    }
    let id_part = next
        .id
        .as_deref()
        .map(|i| format!("{i} — "))
        .unwrap_or_default();
    p.push_str(&format!(
        "{} Next task: {}{}\n",
        if next.section.is_some() { "3." } else { "2." },
        id_part,
        next.text
    ));
    p.push_str(&format!(
        "{} Implement it and run the required tests/validation.\n",
        if next.section.is_some() { "4." } else { "3." }
    ));
    p.push_str(&format!(
        "{} Update TASKS.md (mark the task complete only if verified), PROGRESS.md and CAE.md.\n",
        if next.section.is_some() { "5." } else { "4." }
    ));
    p.push_str(&format!(
        "{} Then continue automatically with the next eligible task. Remaining after this one: {}\n",
        if next.section.is_some() { "6." } else { "5." },
        remaining_tasks.saturating_sub(1)
    ));
    p.push_str("\nRules:\n");
    p.push_str(
        "- An idle response is not task completion; keep working until the task is verified.\n",
    );
    p.push_str("- If blocked, record the blocker in CAE.md and PROGRESS.md, then take the next independent task.\n");
    p.push_str("- Do not ask whether to continue; do not stop after a single task or section.\n");
    p.push_str("- Respect CAE STOP/HALT: if the controller stops dispatching, finish cleanly and update the state files.\n");

    if attempt > 1 {
        p.push_str(&format!(
            "\nAttempt {attempt} of {max_attempts} for this task. The previous attempt did not \
             complete it; reassess what went wrong and proceed differently.\n"
        ));
    }
    if !state_reason.is_empty() {
        p.push_str(&format!("\nController note: {state_reason}\n"));
    }
    if let Some(extra) = &config.continuation_prompt_extra {
        p.push_str("\nProject-specific instructions:\n");
        p.push_str(extra);
        p.push('\n');
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::{parse_tasks, TaskList};

    fn fixture() -> (TaskList, Task) {
        let list = parse_tasks(
            "## Section A\n\n- [x] T-001 done\n- [ ] T-002 the task\n- [ ] T-003 later\n",
        );
        let next = list.next_incomplete().unwrap().clone();
        (list, next)
    }

    #[test]
    fn prompt_mentions_files_task_and_continuation() {
        let (_list, next) = fixture();
        let p = build_continuation_prompt(&next, "", 1, 3, 2, false, None, &Config::default());
        assert!(p.contains("CAE.md"), "{p}");
        assert!(p.contains("TASKS.md"));
        assert!(p.contains("PROGRESS.md"));
        assert!(p.contains("T-002"));
        assert!(p.contains("the task"));
        assert!(p.contains("Section A"));
        assert!(p.contains("do not stop"));
        assert!(!p.contains("Attempt 2"));
    }

    #[test]
    fn steps_are_numbered_exactly_once() {
        let (_list, next) = fixture();
        // The fixture task sits in a section, so the section line is step 2
        // and the following steps shift by one.
        let p = build_continuation_prompt(&next, "", 1, 3, 2, false, None, &Config::default());
        for step in [
            "1. Read CAE.md",
            "2. Current section: Section A",
            "3. Next task: T-002",
            "4. Implement it",
            "5. Update TASKS.md",
            "6. Then continue automatically",
        ] {
            assert!(p.contains(step), "missing step {step:?}:\n{p}");
        }
        // No doubled numbering ("3.2.", "4.3.", ...).
        for doubled in [".2.", ".3.", ".4.", ".5."] {
            assert!(!p.contains(doubled), "doubled step number {doubled}:\n{p}");
        }
    }

    #[test]
    fn retry_prompt_includes_attempt() {
        let (_list, next) = fixture();
        let p = build_continuation_prompt(
            &next,
            "stall detected",
            2,
            3,
            2,
            false,
            None,
            &Config::default(),
        );
        assert!(p.contains("Attempt 2 of 3"));
        assert!(p.contains("stall detected"));
    }

    #[test]
    fn switch_prompt_points_at_handover() {
        let (_list, next) = fixture();
        let model = ModelRef::new("ai-box", "m2");
        let p =
            build_continuation_prompt(&next, "", 1, 3, 2, true, Some(&model), &Config::default());
        assert!(p.contains("handover.json"));
        assert!(p.contains("m2"));
        assert!(p.contains("previous model"));
    }

    #[test]
    fn extra_config_appended() {
        let (_list, next) = fixture();
        let cfg = Config {
            continuation_prompt_extra: Some("use cargo nextest".into()),
            ..Default::default()
        };
        let p = build_continuation_prompt(&next, "", 1, 3, 2, false, None, &cfg);
        assert!(p.contains("use cargo nextest"));
    }
}
