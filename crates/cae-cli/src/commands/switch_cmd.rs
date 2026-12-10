//! `cae switch <alias>` / `cae cancel-switch` — model switch control.
//!
//! A switch is queued by the controller and commits at the next task
//! boundary; `cancel-switch` removes a queued (not yet committed) request.
//!
//! Both require an active execution, so both need a controller:
//!
//! - **`cae switch`**: refused when no controller is running (a queued
//!   switch with nothing to commit it at a boundary is never honored —
//!   start first, then switch). The controller's own refusals (unknown
//!   alias, client reporting the model unavailable, no active execution)
//!   are surfaced as errors; nothing is ever silently substituted.
//! - **`cae cancel-switch`**: like stop/halt, a cancel request is never
//!   silently lost. If no controller is running but the persisted state
//!   still carries a pending switch, a temporary controller is spawned to
//!   record the cancellation durably, then shut down. With no pending
//!   switch it is a documented no-op (exit 0).

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;

use cae_core::store::Store;
use cae_protocol::messages::{AckResult, SwitchResult};

use crate::operator::{self, Operator, STARTUP_TIMEOUT};
use crate::persisted;
use crate::util::display_path;

/// Timeout for the ctl.switch RPC. The controller may block up to ~10s on
/// the client availability pre-check before answering.
const SWITCH_CALL_TIMEOUT: Duration = Duration::from_secs(20);
/// Timeout for the ctl.cancel_switch RPC.
const CANCEL_CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// Run `cae switch <alias>`. Returns the process exit code.
pub fn run_switch(project: &Path, alias: &str, json_output: bool) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;

    if !operator::controller_running(&project) {
        let store = Store::open(&project);
        let state_desc = match persisted::load_persisted_state(&store)? {
            Some(s) => format!(" (persisted state: {})", s.state),
            None => String::new(),
        };
        anyhow::bail!(
            "the CAE controller is not running; a model switch needs an active execution — \
             run `cae start` first{state_desc}"
        );
    }

    let op = Operator::connect(&project, SWITCH_CALL_TIMEOUT)?;
    let result: SwitchResult = op.call_typed("ctl.switch", json!({ "alias": alias }))?;

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "switched": result.pending,
                "action": "switch",
                "project": display_path(&project),
                "alias": alias,
                "result": result,
            }))
            .context("encoding JSON output")?
        );
    } else {
        println!("CAE switch: {}", result.detail);
    }
    Ok(0)
}

/// Run `cae cancel-switch`. Returns the process exit code.
pub fn run_cancel_switch(project: &Path, json_output: bool) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;

    // Fast path: a controller is running; deliver the command to it.
    if operator::controller_running(&project) {
        let op = Operator::connect(&project, CANCEL_CALL_TIMEOUT)?;
        let result: AckResult = op.call_typed("ctl.cancel_switch", json!({}))?;
        return report(&project, false, &result, json_output);
    }

    // No controller: only worth a temporary controller if a pending switch
    // was persisted; otherwise there is nothing to cancel (no-op, exit 0).
    let store = Store::open(&project);
    let Some(state) = persisted::load_persisted_state(&store)? else {
        let note = if store.root.exists() {
            "CAE is initialized but has never been started; no pending switch."
        } else {
            "CAE has not been run in this project; no pending switch."
        };
        return report_note(&project, note, json_output);
    };
    if state.pending_switch.is_none() {
        let note = format!(
            "CAE is not running (state: {}); no pending switch to cancel.",
            state.state
        );
        return report_note(&project, &note, json_output);
    }

    // A pending switch is persisted but no controller is running: spawn a
    // temporary controller so the cancellation is recorded durably.
    let exe = std::env::current_exe().context("locating the cae executable")?;
    let mut spawned = operator::spawn_detached(&exe, &project)?;
    operator::wait_for_controller(&project, Some(&mut spawned), STARTUP_TIMEOUT)
        .context("temporary controller did not become ready")?;

    let delivered = (|| -> Result<AckResult> {
        let op = Operator::connect(&project, CANCEL_CALL_TIMEOUT)?;
        op.call_typed("ctl.cancel_switch", json!({}))
    })();

    // The temporary controller must not linger; shut it down best-effort.
    operator::try_shutdown(&project, Duration::from_secs(3));

    let result = delivered?;
    report(&project, true, &result, json_output)
}

fn report(project: &Path, spawned: bool, result: &AckResult, json_output: bool) -> Result<i32> {
    if json_output {
        // The controller answers cancel-switch with an AckResult whose detail
        // is one of "pending switch to X cancelled" / "switch already
        // committing ...; cannot cancel" / "no pending switch"; the derived
        // flag keys off the success wording. The raw result is included for
        // consumers that prefer the verbatim detail.
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "cancelled": result.detail.contains("cancelled"),
                "action": "cancel_switch",
                "project": display_path(project),
                "controller_was_running": true,
                "spawned_controller": spawned,
                "result": result,
            }))
            .context("encoding JSON output")?
        );
    } else {
        println!(
            "CAE cancel switch: {} (state: {})",
            result.detail, result.state
        );
        if spawned {
            println!(
                "  (the controller was not running; a temporary controller recorded \
                 the request and is shutting down)"
            );
        }
    }
    Ok(0)
}

fn report_note(project: &Path, note: &str, json_output: bool) -> Result<i32> {
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "cancelled": false,
                "action": "cancel_switch",
                "project": display_path(project),
                "controller_was_running": false,
                "spawned_controller": false,
                "result": serde_json::Value::Null,
                "note": note,
            }))
            .context("encoding JSON output")?
        );
    } else {
        println!("{note}");
    }
    Ok(0)
}
