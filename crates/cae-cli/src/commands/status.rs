//! `cae status` — report execution status. No side effects on execution.
//!
//! With a controller running the report comes live from the controller
//! (`ctl.status`). Without one it is reconstructed from the persisted
//! `.cae/state.json` plus a fresh parse of the task list, clearly labelled
//! as persisted. Read-only: works in any state, exit code 0.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;

use cae_core::config;
use cae_core::store::{RuntimeState, Store};
use cae_core::tasks::{self, TaskList};
use cae_protocol::commands::CaeCommand;
use cae_protocol::messages::StatusResult;

use crate::operator::{self, Operator};
use crate::persisted;
use crate::util::display_path;

/// Timeout for the ctl.status RPC.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// Run `cae status`. Returns the process exit code.
pub fn run(project: &Path, json_output: bool) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;

    // Live path: a controller is running and authoritative.
    if operator::controller_running(&project) {
        let op = Operator::connect(&project, CALL_TIMEOUT)?;
        let status: StatusResult = op.call_typed("ctl.status", json!({}))?;
        return report(&project, "live", Some(&status), None, json_output);
    }

    // Offline: reconstruct from persisted state (read-only, no controller).
    let store = Store::open(&project);
    let Some(state) = persisted::load_persisted_state(&store)? else {
        let note = if store.root.exists() {
            "CAE is initialized but has never been started."
        } else {
            "CAE has not been initialized in this project; run `cae init`."
        };
        return report(&project, "none", None, Some(note), json_output);
    };
    let tasks = parse_project_tasks(&project, &store);
    let status = offline_status(&state, &tasks);
    report(
        &project,
        "persisted",
        Some(&status),
        Some("the controller is not running; reporting persisted state"),
        json_output,
    )
}

fn report(
    project: &Path,
    source: &str,
    status: Option<&StatusResult>,
    note: Option<&str>,
    json_output: bool,
) -> Result<i32> {
    if json_output {
        let mut map = serde_json::Map::new();
        map.insert("source".into(), json!(source));
        map.insert("project".into(), json!(display_path(project)));
        map.insert(
            "status".into(),
            match status {
                Some(s) => serde_json::to_value(s).context("encoding status")?,
                None => serde_json::Value::Null,
            },
        );
        if let Some(note) = note {
            map.insert("note".into(), json!(note));
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::Value::Object(map))
                .context("encoding JSON output")?
        );
        return Ok(0);
    }

    match status {
        Some(s) => print_human(s, note),
        None => println!("{}", note.unwrap_or("no status")),
    }
    Ok(0)
}

fn print_human(s: &StatusResult, note: Option<&str>) {
    println!("CAE status: {} (since {})", s.state, s.state_since);
    if !s.state_reason.is_empty() {
        println!("  reason: {}", s.state_reason);
    }
    println!(
        "  tasks: {} of {} complete{}",
        s.tasks_done,
        s.tasks_total,
        match (&s.current_task, &s.next_task) {
            (Some(cur), _) => format!("; current: {cur}"),
            (None, Some(next)) => format!("; next: {next}"),
            _ => String::new(),
        }
    );
    if let Some(model) = &s.active_model {
        let label = model.alias.as_deref().unwrap_or(&model.model_id);
        println!(
            "  model: {label} ({}/{})",
            model.provider_id, model.model_id
        );
    }
    if let Some(p) = &s.pending_switch {
        let target = p.target.alias.as_deref().unwrap_or(&p.target.model_id);
        println!(
            "  pending switch: {target} (requested at {})",
            p.requested_at
        );
    }
    if let Some(client) = &s.client {
        let session = client.session_id.as_deref().unwrap_or("-");
        println!("  client: {} (session {session})", client.client_id);
    }
    if !s.pending_commands.is_empty() {
        let names: Vec<&str> = s.pending_commands.iter().map(|c| c.name()).collect();
        println!("  pending commands: {}", names.join(", "));
    }
    println!(
        "  counters: {} continuations, {} no-progress, {} failures",
        s.continuation_count, s.no_progress_count, s.failure_count
    );
    for b in &s.blockers {
        println!("  blocker [{}]: {}", b.id, b.reason);
    }
    if let Some(note) = note {
        println!("  ({note})");
    }
}

/// Reconstruct a status report from the persisted state plus a fresh task
/// parse. Fields that only a live controller knows (client capabilities) are
/// left unset.
fn offline_status(state: &RuntimeState, tasks: &TaskList) -> StatusResult {
    let pending_commands = {
        let mut v = Vec::new();
        if state.halt_requested {
            v.push(CaeCommand::Halt);
        }
        if state.stop_requested {
            v.push(CaeCommand::Stop);
        }
        if let Some(p) = &state.pending_switch {
            v.push(CaeCommand::Switch {
                alias: p
                    .target
                    .alias
                    .clone()
                    .unwrap_or_else(|| p.target.model_id.clone()),
            });
        }
        v
    };
    StatusResult {
        state: state.state.to_string(),
        state_reason: state.state_reason.clone(),
        state_since: state.state_since.clone(),
        stop_requested: state.stop_requested,
        halt_requested: state.halt_requested,
        client: state.client.clone(),
        active_model: state.active_model.clone(),
        pending_switch: state.pending_switch.clone(),
        current_task: state.current_task.clone(),
        last_completed_task: state.last_completed_task.clone(),
        tasks_total: tasks.total(),
        tasks_done: tasks.done(),
        next_task: tasks.next_incomplete().map(|t| t.label()),
        pending_commands,
        blockers: state.blockers.clone(),
        last_activity: state.last_activity_at.clone(),
        last_state_update: state.last_state_update.clone(),
        continuation_count: state.continuation_count,
        no_progress_count: state.no_progress_count,
        failure_count: state.failure_count,
        started_at: state.started_at.clone(),
        capabilities: None,
    }
}

/// Parse the project's task list from disk (same file the controller reads).
fn parse_project_tasks(project: &Path, store: &Store) -> TaskList {
    let tasks_file = config::load_config_or_default(store)
        .map(|c| c.project.tasks_file)
        .unwrap_or_else(|_| "TASKS.md".to_string());
    match std::fs::read_to_string(project.join(tasks_file)) {
        Ok(text) => tasks::parse_tasks(&text),
        Err(_) => TaskList::empty(),
    }
}
