//! `cae stop` / `cae halt` — end autonomous execution.
//!
//! Both commands work whether or not a controller is running:
//!
//! - **Controller running**: the command is delivered over RPC and the
//!   controller's answer is reported verbatim.
//! - **No controller, execution already settled** (INACTIVE / HALTED /
//!   COMPLETED / BLOCKED, or CAE never ran here): nothing is running, so
//!   the command succeeds as a documented no-op (exit 0).
//! - **No controller but the persisted state says execution was active**
//!   (the controller process died): a temporary controller is spawned so
//!   the request is still recorded durably — `cae halt` must never be
//!   silently lost — then the command is delivered to it and the temporary
//!   controller shuts down.
//!
//! `cae halt` never waits on the AI: the controller cancels immediately and
//! only waits (bounded, `cancel_timeout_ms`) for the client's cancellation
//! response; an unresponsive client is reported as "cancellation
//! unconfirmed", never as success.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{json, Value};

use cae_core::state::ExecutionState;
use cae_core::store::{RuntimeState, Store};
use cae_protocol::messages::{AckResult, HaltResult};

use crate::operator::{self, Operator, STARTUP_TIMEOUT};
use crate::util::display_path;

/// Timeout for the ctl.stop RPC.
const STOP_CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// Timeout for the ctl.halt RPC. The controller may block up to
/// `cancel_timeout_ms` (default 10s) waiting for the client's cancellation
/// response before answering, so this must be longer than that.
const HALT_CALL_TIMEOUT: Duration = Duration::from_secs(25);

/// Run `cae stop`. Returns the process exit code.
pub fn run_stop(project: &Path, json_output: bool) -> Result<i32> {
    execute(project, json_output, false)
}

/// Run `cae halt`. Returns the process exit code.
pub fn run_halt(project: &Path, json_output: bool) -> Result<i32> {
    execute(project, json_output, true)
}

fn execute(project: &Path, json_output: bool, halt: bool) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;
    let action = if halt { "halt" } else { "stop" };

    // Fast path: a controller is running; deliver the command to it.
    if operator::controller_running(&project) {
        let timeout = if halt {
            HALT_CALL_TIMEOUT
        } else {
            STOP_CALL_TIMEOUT
        };
        let op = Operator::connect(&project, timeout)?;
        let delivered = deliver(&op, halt)?;
        return report_delivered(&project, false, delivered, json_output);
    }

    // No controller. Decide between "nothing to do" and spawning a
    // temporary controller to record the request durably.
    let store = Store::open(&project);
    let Some(state) = load_persisted_state(&store)? else {
        // No state.json: either CAE never ran here at all, or the project
        // is initialized but has never been started (its effective state
        // is INACTIVE). Either way there is nothing to stop or halt.
        if store.root.exists() {
            let note =
                format!("CAE is initialized but has never been started; nothing to {action}.");
            return report_noop(
                &project,
                &note,
                Some("INACTIVE"),
                "not started",
                json_output,
                halt,
            );
        }
        let note = format!("CAE has not been run in this project; nothing to {action}.");
        return report_noop(&project, &note, None, "not initialized", json_output, halt);
    };
    if is_settled(&state.state) {
        let note = format!(
            "CAE is not running (state: {}); nothing to {action}.",
            state.state
        );
        return report_noop(
            &project,
            &note,
            Some(&state.state.to_string()),
            "not running",
            json_output,
            halt,
        );
    }

    // The persisted state says execution was active but no controller is
    // running: it died. Spawn a temporary controller so the request is
    // still recorded durably.
    let exe = std::env::current_exe().context("locating the cae executable")?;
    let mut spawned = operator::spawn_detached(&exe, &project)?;
    operator::wait_for_controller(&project, Some(&mut spawned), STARTUP_TIMEOUT)
        .context("temporary controller did not become ready")?;

    let timeout = if halt {
        HALT_CALL_TIMEOUT
    } else {
        STOP_CALL_TIMEOUT
    };
    let delivered = (|| -> Result<Delivered> {
        let op = Operator::connect(&project, timeout)?;
        deliver(&op, halt)
    })();

    // The temporary controller must not linger: it has recorded the request
    // (and settles/exits on its own after stop/halt); shut it down
    // best-effort. Failures are ignored — it may already be exiting.
    operator::try_shutdown(&project, Duration::from_secs(3));

    let delivered = delivered?;
    report_delivered(&project, true, delivered, json_output)
}

/// The controller's answer to a delivered stop or halt command.
enum Delivered {
    Stop(AckResult),
    Halt(HaltResult),
}

fn deliver(op: &Operator, halt: bool) -> Result<Delivered> {
    if halt {
        let r: HaltResult = op.call_typed("ctl.halt", json!({}))?;
        Ok(Delivered::Halt(r))
    } else {
        let r: AckResult = op.call_typed("ctl.stop", json!({}))?;
        Ok(Delivered::Stop(r))
    }
}

/// States in which nothing is executing: no controller is needed to honor
/// stop/halt, and both commands are no-ops.
fn is_settled(state: &ExecutionState) -> bool {
    matches!(
        state,
        ExecutionState::Inactive
            | ExecutionState::Halted
            | ExecutionState::Completed
            | ExecutionState::Blocked
    )
}

fn load_persisted_state(store: &Store) -> Result<Option<RuntimeState>> {
    let path = store.state_path();
    if !path.exists() {
        return Ok(None);
    }
    let state = store
        .load_state()
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(Some(state))
}

fn report_delivered(
    project: &Path,
    spawned: bool,
    delivered: Delivered,
    json_output: bool,
) -> Result<i32> {
    let note_spawned = spawned.then_some("the controller was not running; a temporary controller recorded the request and is shutting down");
    match delivered {
        Delivered::Stop(r) => {
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "stopped": true,
                        "action": "stop",
                        "project": display_path(project),
                        "controller_was_running": true,
                        "spawned_controller": spawned,
                        "result": r,
                    }))
                    .context("encoding JSON output")?
                );
            } else {
                println!("CAE stop: {} (state: {})", r.detail, r.state);
                if let Some(note) = note_spawned {
                    println!("  ({note})");
                }
            }
        }
        Delivered::Halt(r) => {
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "halted": true,
                        "action": "halt",
                        "project": display_path(project),
                        "controller_was_running": true,
                        "spawned_controller": spawned,
                        "result": r,
                    }))
                    .context("encoding JSON output")?
                );
            } else {
                println!("CAE halt: {} (state: {})", r.detail, r.state);
                if let Some(interrupted) = r.interrupted {
                    println!("  interrupted: {}", if interrupted { "yes" } else { "no" });
                }
                if !r.active_operations.is_empty() {
                    println!("  active operations: {}", r.active_operations.join(", "));
                }
                if let Some(note) = note_spawned {
                    println!("  ({note})");
                }
            }
        }
    }
    Ok(0)
}

fn report_noop(
    project: &Path,
    note: &str,
    json_state: Option<&str>,
    reason: &str,
    json_output: bool,
    halt: bool,
) -> Result<i32> {
    if json_output {
        let done_key = if halt { "halted" } else { "stopped" };
        let mut map = serde_json::Map::new();
        map.insert(done_key.to_string(), json!(false));
        map.insert("action".into(), json!(if halt { "halt" } else { "stop" }));
        map.insert("project".into(), json!(display_path(project)));
        map.insert("controller_was_running".into(), json!(false));
        map.insert("spawned_controller".into(), json!(false));
        map.insert(
            "state".into(),
            match json_state {
                Some(st) => json!(st),
                None => Value::Null,
            },
        );
        map.insert("reason".into(), json!(reason));
        map.insert("note".into(), json!(note));
        map.insert("result".into(), Value::Null);
        println!(
            "{}",
            serde_json::to_string_pretty(&Value::Object(map)).context("encoding JSON output")?
        );
    } else {
        println!("{note}");
    }
    Ok(0)
}
