//! The continuation decision engine.
//!
//! Pure decision logic over the runtime state: given the current state, the
//! parsed task list, client capabilities and limits, decide what the
//! controller should do next (dispatch a continuation, transition state,
//! commit a model switch, or nothing). All IO stays in the controller; this
//! module is unit-testable without sockets or files.

use cae_protocol::messages::{Blocker, ClientInfo, ClientReport, ModelRef};

use crate::config::Config;
use crate::state::ExecutionState;
use crate::store::RuntimeState;
use crate::tasks::{Task, TaskList};

/// Inputs the engine needs beyond the mutable state.
pub struct EngineContext<'a> {
    pub tasks: &'a TaskList,
    pub config: &'a Config,
    /// The connected client (with capabilities), if any.
    pub client: Option<&'a ClientInfo>,
    /// Wall-clock seconds since the current run started (limits check).
    pub elapsed_run_secs: Option<u64>,
    /// Current UTC timestamp (for blockers / state reasons).
    pub now: String,
}

/// What the controller should do after evaluating an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to do.
    None,
    /// Transition the execution state, recording `reason`.
    Transition { to: ExecutionState, reason: String },
    /// Dispatch a continuation directive for the given task.
    DispatchContinue { task_key: String, attempt: u32 },
    /// Commit the pending model switch (controller moves to SWITCHING and
    /// sends the selectModel directive).
    CommitSwitch,
}

/// Evaluate the engine when the session reports idle.
pub fn on_idle(state: &mut RuntimeState, ctx: &EngineContext) -> Decision {
    // A recorded halt always wins: never dispatch while a halt is pending or
    // has been requested.
    if state.halt_requested {
        return Decision::None;
    }

    // Graceful stop handling.
    if state.stop_requested {
        match state.state {
            ExecutionState::Running | ExecutionState::Stopping => {
                if state.busy || state.continuation_in_flight {
                    return Decision::Transition {
                        to: ExecutionState::Stopping,
                        reason: "stop requested; current turn is finishing".into(),
                    };
                }
                return Decision::Transition {
                    to: ExecutionState::Inactive,
                    reason: "graceful stop completed".into(),
                };
            }
            _ => return Decision::None,
        }
    }

    // A stop that was not a CAE stop request (e.g. user interrupted in the
    // client) still has to settle: when nothing is running, go INACTIVE.
    if state.state == ExecutionState::Stopping {
        if !state.busy && !state.continuation_in_flight {
            return Decision::Transition {
                to: ExecutionState::Inactive,
                reason: "shutdown completed".into(),
            };
        }
        return Decision::None;
    }

    // Only RUNNING dispatches work. BLOCKED, COMPLETED, HALTED, INACTIVE and
    // SWITCHING never auto-continue; INACTIVE/HALTED require explicit start.
    if state.state != ExecutionState::Running {
        return Decision::None;
    }

    // A pending model switch commits at this task boundary.
    if state.pending_switch.is_some() {
        return Decision::CommitSwitch;
    }

    // Duplicate-idle and in-flight guards.
    if state.busy || state.continuation_in_flight {
        return Decision::None;
    }

    // Pending user approvals: wait, do not dispatch.
    if state.pending_approvals > 0 {
        return Decision::None;
    }

    // No client: nothing can be dispatched.
    let Some(client) = ctx.client else {
        return Decision::None;
    };
    if !client.capabilities.continuation {
        return Decision::Transition {
            to: ExecutionState::Blocked,
            reason: "connected client does not support automatic continuation".into(),
        };
    }

    // Task-list changes count as meaningful progress (the AI updated
    // TASKS.md); otherwise consecutive idle turns accumulate toward the
    // stall limit. The first observation only records the hash — it is not
    // evidence of progress and must not reset a pre-existing counter.
    match state.tasks_md_hash.as_deref() {
        None => state.tasks_md_hash = Some(ctx.tasks.hash.clone()),
        Some(prev) if prev != ctx.tasks.hash.as_str() => {
            state.tasks_md_hash = Some(ctx.tasks.hash.clone());
            state.no_progress_count = 0;
        }
        Some(_) => {}
    }

    // Task evaluation.
    if ctx.tasks.tasks.is_empty() {
        return Decision::Transition {
            to: ExecutionState::Blocked,
            reason: "no tasks defined (task file missing or empty)".into(),
        };
    }
    if ctx.tasks.all_complete() {
        return Decision::Transition {
            to: ExecutionState::Completed,
            reason: "all tasks completed and verified".into(),
        };
    }
    let Some(next) = next_eligible(ctx.tasks, state) else {
        return Decision::Transition {
            to: ExecutionState::Blocked,
            reason: "all remaining tasks are blocked".into(),
        };
    };

    // Limits.
    let lim = &ctx.config.limits;
    if let Some(elapsed) = ctx.elapsed_run_secs {
        if elapsed >= lim.max_duration_secs {
            return Decision::Transition {
                to: ExecutionState::Blocked,
                reason: format!(
                    "execution limit reached (max duration {}s)",
                    lim.max_duration_secs
                ),
            };
        }
    }
    if state.continuation_count >= lim.max_continuations {
        return Decision::Transition {
            to: ExecutionState::Blocked,
            reason: format!(
                "execution limit reached ({} continuations)",
                lim.max_continuations
            ),
        };
    }
    if state.no_progress_count >= lim.max_no_progress {
        return Decision::Transition {
            to: ExecutionState::Blocked,
            reason: format!(
                "no task progress for {} consecutive turns",
                state.no_progress_count
            ),
        };
    }
    if state.failure_count >= lim.max_consecutive_failures {
        return Decision::Transition {
            to: ExecutionState::Blocked,
            reason: format!("{} consecutive failed execution turns", state.failure_count),
        };
    }

    // Attempt bookkeeping for the task being dispatched.
    let key = task_key(next);
    if state.current_task.as_deref() != Some(key.as_str()) {
        state.current_task = Some(key.clone());
        state.attempt_for_task = 1;
    } else {
        state.attempt_for_task += 1;
    }
    if state.attempt_for_task > lim.max_task_attempts {
        return Decision::Transition {
            to: ExecutionState::Blocked,
            reason: format!("task {} exhausted {} attempts", key, lim.max_task_attempts),
        };
    }

    // Dispatching without a task-list change advances the stall counter.
    state.no_progress_count = state.no_progress_count.saturating_add(1);

    Decision::DispatchContinue {
        task_key: key,
        attempt: state.attempt_for_task,
    }
}

/// Record that an execution turn started.
pub fn on_execution_started(state: &mut RuntimeState) {
    state.busy = true;
    state.continuation_in_flight = false;
}

/// Record that an execution turn ended.
///
/// `user_interrupted` means the client reported an interruption that CAE did
/// not request (the user took control): the run transitions to STOPPING so a
/// later idle settles to INACTIVE, instead of CAE fighting the user.
pub fn on_execution_finished(state: &mut RuntimeState, ok: bool, user_interrupted: bool) {
    state.busy = false;
    if user_interrupted {
        return;
    }
    if ok {
        state.failure_count = 0;
    } else {
        state.failure_count = state.failure_count.saturating_add(1);
    }
}

/// True when the interrupted turn was not a CAE-requested halt.
pub fn interrupt_is_user(state: &RuntimeState) -> bool {
    !state.halt_requested
}

/// Record the pending-approval count reported by the client.
pub fn on_approvals(state: &mut RuntimeState, pending: u32) {
    state.pending_approvals = pending;
}

/// Outcome of a `model.selected` event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelSelectedOutcome {
    /// The pending switch was confirmed; state returned to RUNNING (or
    /// INACTIVE when a stop was requested meanwhile).
    SwitchConfirmed { to_inactive: bool },
    /// The active model changed without a CAE-pending switch (client UI).
    ActiveModelUpdated,
    /// Event did not match anything actionable.
    Ignored,
}

/// Record a model selection reported by the client.
pub fn on_model_selected(
    state: &mut RuntimeState,
    provider_id: &str,
    model_id: &str,
    now: &str,
) -> ModelSelectedOutcome {
    let matches_pending = state
        .pending_switch
        .as_ref()
        .map(|p| p.target.provider_id == provider_id && p.target.model_id == model_id)
        .unwrap_or(false);

    if state.state == ExecutionState::Switching && matches_pending {
        let pending = state.pending_switch.take().unwrap();
        state.previous_model = state.active_model.take();
        state.active_model = Some(pending.target);
        if state.stop_requested {
            state.state = ExecutionState::Inactive;
            state.state_reason = "model switch confirmed but stop was requested".into();
            state.state_since = now.to_string();
            return ModelSelectedOutcome::SwitchConfirmed { to_inactive: true };
        }
        state.state = ExecutionState::Running;
        state.state_reason = format!(
            "model switch to {} confirmed",
            state
                .active_model
                .as_ref()
                .map(|m| m.alias.clone().unwrap_or(m.model_id.clone()))
                .unwrap_or_default()
        );
        state.state_since = now.to_string();
        return ModelSelectedOutcome::SwitchConfirmed { to_inactive: false };
    }

    // Not a confirmed CAE switch: record the client-side change.
    if state
        .active_model
        .as_ref()
        .map(|m| m.provider_id == provider_id && m.model_id == model_id)
        .unwrap_or(false)
    {
        return ModelSelectedOutcome::Ignored;
    }
    state.previous_model = state.active_model.take();
    state.active_model = Some(ModelRef::new(provider_id, model_id));
    ModelSelectedOutcome::ActiveModelUpdated
}

/// Record a client task report; returns log notes for the controller.
pub fn on_task_report(state: &mut RuntimeState, report: &ClientReport, now: &str) -> Vec<String> {
    let mut notes = Vec::new();
    match report {
        ClientReport::TaskCompleted { task } => {
            state.last_completed_task = Some(task.clone());
            state.no_progress_count = 0;
            if state
                .current_task
                .as_deref()
                .map(|c| c == task.as_str())
                .unwrap_or(false)
            {
                state.current_task = None;
                state.attempt_for_task = 0;
            }
            notes.push(format!("task completed (reported): {task}"));
        }
        ClientReport::TaskBlocked { task, reason } => {
            let id = format!("blk-{}", now);
            state.blockers.push(Blocker {
                id,
                kind: "client_reported".into(),
                reason: reason.clone(),
                task: Some(task.clone()),
                raised_at: now.to_string(),
            });
            notes.push(format!("task blocked (reported): {task} — {reason}"));
        }
        ClientReport::Progress { note } => {
            state.no_progress_count = 0;
            notes.push(format!("progress reported: {note}"));
        }
    }
    notes
}

/// The key identifying a task for attempt bookkeeping: its id, or its text.
pub fn task_key(t: &Task) -> String {
    t.id.clone().unwrap_or_else(|| t.text.clone())
}

/// The first incomplete task that has no active blocker (document order).
pub fn next_eligible<'a>(tasks: &'a TaskList, state: &RuntimeState) -> Option<&'a Task> {
    tasks.tasks.iter().find(|t| {
        !t.completed
            && !state
                .blockers
                .iter()
                .any(|b| b.task.is_some() && t.id.is_some() && b.task.as_deref() == t.id.as_deref())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{now_rfc3339, ControllerInfo};
    use cae_protocol::messages::Capabilities;

    fn client(caps: Capabilities) -> ClientInfo {
        ClientInfo {
            client_id: "opencode".into(),
            client_version: Some("2.4.6".into()),
            plugin_version: Some("0.1.0".into()),
            instance_id: "inst-1".into(),
            session_id: Some("ses-1".into()),
            session_title: None,
            project_dir: "/proj".into(),
            connected_at: now_rfc3339(),
            capabilities: caps,
        }
    }

    fn running_state() -> RuntimeState {
        let mut s = RuntimeState::new_inactive(ControllerInfo::default());
        s.state = ExecutionState::Running;
        s.state_reason = "started".into();
        s.started_at = Some(now_rfc3339());
        s
    }

    fn ctx<'a>(
        state_tasks: &'a TaskList,
        client_opt: Option<&'a ClientInfo>,
        config: &'a Config,
        elapsed: Option<u64>,
    ) -> EngineContext<'a> {
        EngineContext {
            tasks: state_tasks,
            config,
            client: client_opt,
            elapsed_run_secs: elapsed,
            now: now_rfc3339(),
        }
    }

    const TASKS_MD: &str = "\
## Work

- [x] T-001 done
- [ ] T-002 first open
- [ ] T-003 second open
";

    #[test]
    fn idle_dispatches_next_task() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert_eq!(
            d,
            Decision::DispatchContinue {
                task_key: "T-002".into(),
                attempt: 1
            }
        );
        assert_eq!(s.current_task.as_deref(), Some("T-002"));
        assert_eq!(s.attempt_for_task, 1);
    }

    #[test]
    fn idle_does_not_dispatch_while_busy_or_in_flight() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        s.busy = true;
        assert_eq!(
            on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None)),
            Decision::None
        );
        s.busy = false;
        s.continuation_in_flight = true;
        assert_eq!(
            on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None)),
            Decision::None
        );
    }

    #[test]
    fn idle_waits_for_approvals() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        s.pending_approvals = 1;
        assert_eq!(
            on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None)),
            Decision::None
        );
    }

    #[test]
    fn halt_requested_blocks_dispatch_even_if_idle() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        s.halt_requested = true;
        assert_eq!(
            on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None)),
            Decision::None
        );
    }

    #[test]
    fn stop_while_busy_goes_stopping_then_inactive() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        s.stop_requested = true;
        s.busy = true;
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert_eq!(
            d,
            Decision::Transition {
                to: ExecutionState::Stopping,
                reason: "stop requested; current turn is finishing".into()
            }
        );
        // Turn finished, idle again.
        s.busy = false;
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert_eq!(
            d,
            Decision::Transition {
                to: ExecutionState::Inactive,
                reason: "graceful stop completed".into()
            }
        );
    }

    #[test]
    fn stop_while_idle_goes_inactive_immediately() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        s.stop_requested = true;
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert_eq!(
            d,
            Decision::Transition {
                to: ExecutionState::Inactive,
                reason: "graceful stop completed".into()
            }
        );
    }

    #[test]
    fn stopping_without_stop_request_settles_to_inactive() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        s.state = ExecutionState::Stopping; // e.g. user interrupted in client
        s.busy = false;
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert_eq!(
            d,
            Decision::Transition {
                to: ExecutionState::Inactive,
                reason: "shutdown completed".into()
            }
        );
    }

    #[test]
    fn pending_switch_commits_at_boundary() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        s.pending_switch = Some(cae_protocol::messages::PendingSwitch {
            target: ModelRef::new("ai-box", "m2"),
            requested_at: now_rfc3339(),
            committed: false,
        });
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert_eq!(d, Decision::CommitSwitch);
    }

    #[test]
    fn no_client_means_no_dispatch() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let mut s = running_state();
        assert_eq!(
            on_idle(&mut s, &ctx(&tasks, None, &Config::default(), None)),
            Decision::None
        );
    }

    #[test]
    fn client_without_continuation_capability_blocks() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities {
            continuation: false,
            ..Capabilities::all()
        });
        let mut s = running_state();
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert!(
            matches!(
                d,
                Decision::Transition {
                    to: ExecutionState::Blocked,
                    ..
                }
            ),
            "{d:?}"
        );
    }

    #[test]
    fn all_tasks_complete_completes_run() {
        let tasks = crate::tasks::parse_tasks("- [x] T-001 a\n- [x] T-002 b\n");
        let c = client(Capabilities::all());
        let mut s = running_state();
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert_eq!(
            d,
            Decision::Transition {
                to: ExecutionState::Completed,
                reason: "all tasks completed and verified".into()
            }
        );
    }

    #[test]
    fn empty_task_list_blocks() {
        let tasks = crate::tasks::parse_tasks("");
        let c = client(Capabilities::all());
        let mut s = running_state();
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert!(matches!(
            d,
            Decision::Transition {
                to: ExecutionState::Blocked,
                ..
            }
        ));
    }

    #[test]
    fn all_remaining_blocked_blocks() {
        let tasks = crate::tasks::parse_tasks("- [ ] T-002 a\n");
        let c = client(Capabilities::all());
        let mut s = running_state();
        s.blockers.push(Blocker {
            id: "b1".into(),
            kind: "user".into(),
            reason: "waiting for api key".into(),
            task: Some("T-002".into()),
            raised_at: now_rfc3339(),
        });
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert!(matches!(
            d,
            Decision::Transition {
                to: ExecutionState::Blocked,
                ..
            }
        ));
    }

    #[test]
    fn blocked_task_is_skipped_but_others_dispatch() {
        let tasks = crate::tasks::parse_tasks("- [ ] T-002 a\n- [ ] T-003 b\n");
        let c = client(Capabilities::all());
        let mut s = running_state();
        s.blockers.push(Blocker {
            id: "b1".into(),
            kind: "user".into(),
            reason: "waiting".into(),
            task: Some("T-002".into()),
            raised_at: now_rfc3339(),
        });
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert_eq!(
            d,
            Decision::DispatchContinue {
                task_key: "T-003".into(),
                attempt: 1
            }
        );
    }

    #[test]
    fn limits_block_dispatch() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());

        let mut s = running_state();
        s.continuation_count = 500;
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert!(matches!(
            d,
            Decision::Transition {
                to: ExecutionState::Blocked,
                ..
            }
        ));

        let mut s = running_state();
        s.no_progress_count = 4;
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert!(matches!(
            d,
            Decision::Transition {
                to: ExecutionState::Blocked,
                ..
            }
        ));

        let mut s = running_state();
        s.failure_count = 3;
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert!(matches!(
            d,
            Decision::Transition {
                to: ExecutionState::Blocked,
                ..
            }
        ));

        let mut s = running_state();
        let d = on_idle(
            &mut s,
            &ctx(&tasks, Some(&c), &Config::default(), Some(999_999)),
        );
        assert!(matches!(
            d,
            Decision::Transition {
                to: ExecutionState::Blocked,
                ..
            }
        ));
    }

    #[test]
    fn repeated_failures_block_via_idle() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        for _ in 0..3 {
            on_execution_started(&mut s);
            on_execution_finished(&mut s, false, false);
        }
        assert_eq!(s.failure_count, 3);
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert!(matches!(
            d,
            Decision::Transition {
                to: ExecutionState::Blocked,
                ..
            }
        ));
    }

    #[test]
    fn success_resets_failure_count() {
        let mut s = running_state();
        on_execution_started(&mut s);
        on_execution_finished(&mut s, false, false);
        on_execution_started(&mut s);
        on_execution_finished(&mut s, true, false);
        assert_eq!(s.failure_count, 0);
        assert!(!s.busy);
    }

    #[test]
    fn user_interrupt_moves_to_stopping_on_next_idle() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let mut s = running_state();
        on_execution_started(&mut s);
        on_execution_finished(&mut s, false, true);
        // The controller transitions to STOPPING on user interrupt:
        s.state = ExecutionState::Stopping;
        s.state_reason = "user interrupted".into();
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None));
        assert_eq!(
            d,
            Decision::Transition {
                to: ExecutionState::Inactive,
                reason: "shutdown completed".into()
            }
        );
    }

    #[test]
    fn model_switch_confirmation() {
        let mut s = running_state();
        s.active_model = Some(ModelRef::new("ai-box", "m1"));
        s.pending_switch = Some(cae_protocol::messages::PendingSwitch {
            target: ModelRef {
                provider_id: "ai-box".into(),
                model_id: "m2".into(),
                alias: Some("Qwen4_Q8".into()),
                display_name: None,
            },
            requested_at: now_rfc3339(),
            committed: true,
        });
        s.state = ExecutionState::Switching;
        let out = on_model_selected(&mut s, "ai-box", "m2", &now_rfc3339());
        assert_eq!(
            out,
            ModelSelectedOutcome::SwitchConfirmed { to_inactive: false }
        );
        assert_eq!(s.state, ExecutionState::Running);
        assert_eq!(s.active_model.clone().unwrap().model_id, "m2");
        assert_eq!(s.previous_model.clone().unwrap().model_id, "m1");
        assert!(s.pending_switch.is_none());
    }

    #[test]
    fn model_switch_confirmation_with_stop_goes_inactive() {
        let mut s = running_state();
        s.pending_switch = Some(cae_protocol::messages::PendingSwitch {
            target: ModelRef::new("ai-box", "m2"),
            requested_at: now_rfc3339(),
            committed: true,
        });
        s.state = ExecutionState::Switching;
        s.stop_requested = true;
        let out = on_model_selected(&mut s, "ai-box", "m2", &now_rfc3339());
        assert_eq!(
            out,
            ModelSelectedOutcome::SwitchConfirmed { to_inactive: true }
        );
        assert_eq!(s.state, ExecutionState::Inactive);
    }

    #[test]
    fn model_selected_without_pending_switch_updates_active() {
        let mut s = running_state();
        let out = on_model_selected(&mut s, "ai-box", "other", &now_rfc3339());
        assert_eq!(out, ModelSelectedOutcome::ActiveModelUpdated);
        assert_eq!(s.active_model.clone().unwrap().model_id, "other");
        // Repeating the same selection is ignored.
        let out2 = on_model_selected(&mut s, "ai-box", "other", &now_rfc3339());
        assert_eq!(out2, ModelSelectedOutcome::Ignored);
    }

    #[test]
    fn task_report_completed_resets_attempts() {
        let mut s = running_state();
        s.current_task = Some("T-002".into());
        s.attempt_for_task = 2;
        s.no_progress_count = 2;
        let notes = on_task_report(
            &mut s,
            &ClientReport::TaskCompleted {
                task: "T-002".into(),
            },
            &now_rfc3339(),
        );
        assert_eq!(s.last_completed_task.as_deref(), Some("T-002"));
        assert_eq!(s.no_progress_count, 0);
        assert!(s.current_task.is_none());
        assert_eq!(s.attempt_for_task, 0);
        assert!(!notes.is_empty());
    }

    #[test]
    fn task_report_blocked_adds_blocker() {
        let mut s = running_state();
        on_task_report(
            &mut s,
            &ClientReport::TaskBlocked {
                task: "T-002".into(),
                reason: "needs credential".into(),
            },
            "2026-12-10T00:00:00Z",
        );
        assert_eq!(s.blockers.len(), 1);
        assert_eq!(s.blockers[0].task.as_deref(), Some("T-002"));
    }

    #[test]
    fn attempt_escalation_blocks_after_max() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        let cfg = Config {
            limits: crate::config::Limits {
                max_task_attempts: 2,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut s = running_state();
        // Attempt 1.
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &cfg, None));
        assert!(matches!(d, Decision::DispatchContinue { attempt: 1, .. }));
        // Simulate: turn ran, made no progress, idle again (same task).
        s.continuation_in_flight = false;
        s.no_progress_count = 1;
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &cfg, None));
        assert!(matches!(d, Decision::DispatchContinue { attempt: 2, .. }));
        // Third idle on the same task: attempts exhausted.
        s.continuation_in_flight = false;
        s.no_progress_count = 2;
        let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &cfg, None));
        assert!(
            matches!(
                d,
                Decision::Transition {
                    to: ExecutionState::Blocked,
                    ..
                }
            ),
            "{d:?}"
        );
    }

    #[test]
    fn no_progress_counter_increments_and_resets() {
        let c = client(Capabilities::all());
        let cfg = Config::default();

        // Same task file every idle: counter climbs on each dispatch.
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let mut s = running_state();
        for expected in 1..=3 {
            s.continuation_in_flight = false;
            let d = on_idle(&mut s, &ctx(&tasks, Some(&c), &cfg, None));
            assert!(matches!(d, Decision::DispatchContinue { .. }), "{d:?}");
            assert_eq!(s.no_progress_count, expected);
        }

        // Task file changed (progress): counter resets, then climbs again.
        let tasks2 = crate::tasks::parse_tasks(
            "- [x] T-001 done\n- [x] T-002 first open\n- [ ] T-003 second open\n",
        );
        s.continuation_in_flight = false;
        let d = on_idle(&mut s, &ctx(&tasks2, Some(&c), &cfg, None));
        assert!(matches!(d, Decision::DispatchContinue { .. }));
        assert_eq!(
            s.no_progress_count, 1,
            "task-file change resets the stall counter"
        );

        // Completion report also resets it.
        on_task_report(
            &mut s,
            &ClientReport::TaskCompleted {
                task: "T-003".into(),
            },
            &now_rfc3339(),
        );
        assert_eq!(s.no_progress_count, 0);
    }

    #[test]
    fn non_running_states_never_dispatch() {
        let tasks = crate::tasks::parse_tasks(TASKS_MD);
        let c = client(Capabilities::all());
        for st in [
            ExecutionState::Inactive,
            ExecutionState::Halted,
            ExecutionState::Blocked,
            ExecutionState::Completed,
            ExecutionState::Halting,
        ] {
            let mut s = running_state();
            s.state = st;
            assert_eq!(
                on_idle(&mut s, &ctx(&tasks, Some(&c), &Config::default(), None)),
                Decision::None,
                "state {st} must not dispatch"
            );
        }
    }
}
