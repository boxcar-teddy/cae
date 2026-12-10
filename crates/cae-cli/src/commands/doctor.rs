//! `cae doctor` — diagnose the CAE installation.
//!
//! With a controller running, the diagnosis comes from the controller
//! (`ctl.doctor`: config, registry, runtime state, project files, task list,
//! client connection, protocol, capabilities, state consistency), extended
//! by a live "registry vs client" check (`ctl.models` performs the
//! availability check and refreshes the registry's availability hints — the
//! registry documents these as a maintained hint, not execution state).
//!
//! Without a controller, local checks run from the files alone (config,
//! registry, state.json, project files, task list, plus offline consistency
//! rules and a note about the controller's absence). Live-only checks
//! (client/protocol/capabilities) are omitted offline.
//!
//! Exit codes: 0 = all checks passed, 1 = warnings, 2 = at least one failure.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;

use cae_core::config;
use cae_core::models;
use cae_core::state::ExecutionState;
use cae_core::store::{RuntimeState, Store};
use cae_core::tasks;
use cae_protocol::messages::{Check, CheckStatus, DoctorResult, ModelsResult};

use crate::operator::{self, Operator};
use crate::util::display_path;

/// Timeout for the controller RPCs. ctl.doctor is fast; ctl.models may
/// block up to ~10s controller-side on the client availability check, so
/// one timeout covers both with headroom.
const CALL_TIMEOUT: Duration = Duration::from_secs(20);

/// Run `cae doctor`. Returns the process exit code.
pub fn run(project: &Path, json_output: bool) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;

    let (checks, note) = if operator::controller_running(&project) {
        (live_checks(&project)?, None)
    } else {
        let (checks, note) = local_checks(&project)?;
        (checks, Some(note))
    };
    let exit_code = exit_code_for(&checks);

    if json_output {
        let mut map = serde_json::Map::new();
        map.insert("project".into(), json!(display_path(&project)));
        map.insert(
            "source".into(),
            json!(if note.is_some() { "local" } else { "live" }),
        );
        map.insert(
            "ok".into(),
            json!(checks.iter().all(|c| c.status != CheckStatus::Fail)),
        );
        map.insert("exit_code".into(), json!(exit_code));
        map.insert(
            "checks".into(),
            serde_json::to_value(&checks).context("encoding checks")?,
        );
        if let Some(note) = &note {
            map.insert("note".into(), json!(note));
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::Value::Object(map))
                .context("encoding JSON output")?
        );
        return Ok(exit_code);
    }

    let fails = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Fail)
        .count();
    let warns = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Warn)
        .count();
    let header = match (fails, warns) {
        (0, 0) => format!("CAE doctor: OK ({} checks passed)", checks.len()),
        (0, w) => format!("CAE doctor: {w} warning{} (exit 1)", plural(w)),
        (f, w) => {
            let mut parts = vec![format!("{f} failure{}", plural(f))];
            if w > 0 {
                parts.push(format!("{w} warning{}", plural(w)));
            }
            format!("CAE doctor: {} (exit 2)", parts.join(", "))
        }
    };
    println!("{header}");
    for c in &checks {
        let tag = match c.status {
            CheckStatus::Pass => "PASS",
            CheckStatus::Warn => "WARN",
            CheckStatus::Fail => "FAIL",
        };
        println!("  [{tag}] {} — {}", c.name, c.detail);
    }
    if let Some(note) = &note {
        println!("  ({note})");
    }
    Ok(exit_code)
}

fn plural(n: usize) -> String {
    if n == 1 {
        String::new()
    } else {
        "s".into()
    }
}

/// 0 = no failures and no warnings, 1 = warnings only, 2 = any failure.
fn exit_code_for(checks: &[Check]) -> i32 {
    if checks.iter().any(|c| c.status == CheckStatus::Fail) {
        2
    } else if checks.iter().any(|c| c.status == CheckStatus::Warn) {
        1
    } else {
        0
    }
}

fn mk(name: &str, status: CheckStatus, detail: impl Into<String>) -> Check {
    Check {
        name: name.to_string(),
        status,
        detail: detail.into(),
    }
}

fn ok(name: &str, ok: bool, detail: impl Into<String>) -> Check {
    mk(
        name,
        if ok {
            CheckStatus::Pass
        } else {
            CheckStatus::Warn
        },
        detail,
    )
}

// ---------------------------------------------------------------------------
// Live path (controller running)
// ---------------------------------------------------------------------------

fn live_checks(project: &Path) -> Result<Vec<Check>> {
    let op = Operator::connect(project, CALL_TIMEOUT)?;
    let mut result: DoctorResult = op.call_typed("ctl.doctor", json!({}))?;
    let mut checks = std::mem::take(&mut result.checks);

    // Registry vs client: only verifiable with a connected client. ctl.models
    // performs the availability check and refreshes the registry hints.
    let client_connected = checks
        .iter()
        .any(|c| c.name == "client" && c.status == CheckStatus::Pass);
    if client_connected {
        let entry = match op
            .call_typed::<ModelsResult>("ctl.models", json!({}))
            .with_context(|| "ctl.models availability check failed")
        {
            Ok(m) if m.availability_checked => {
                let missing: Vec<&str> = m
                    .models
                    .iter()
                    .filter(|mi| mi.available == Some(false))
                    .map(|mi| {
                        mi.model
                            .alias
                            .as_deref()
                            .unwrap_or(mi.model.model_id.as_str())
                    })
                    .collect();
                if missing.is_empty() {
                    mk(
                        "registry_vs_client",
                        CheckStatus::Pass,
                        "all registered models reported available by the client",
                    )
                } else {
                    mk(
                        "registry_vs_client",
                        CheckStatus::Warn,
                        format!(
                            "registered but not reported by the client: {} (availability hints refreshed)",
                            missing.join(", ")
                        ),
                    )
                }
            }
            Ok(_) => mk(
                "registry_vs_client",
                CheckStatus::Warn,
                "cannot verify (client lacks the model_list capability)",
            ),
            Err(e) => mk(
                "registry_vs_client",
                CheckStatus::Warn,
                format!("availability check failed: {e}"),
            ),
        };
        checks.push(entry);
    }
    Ok(checks)
}

// ---------------------------------------------------------------------------
// Local path (no controller running)
// ---------------------------------------------------------------------------

fn local_checks(project: &Path) -> Result<(Vec<Check>, String)> {
    let store = Store::open(project);
    let mut checks: Vec<Check> = Vec::new();

    // Configuration.
    match config::load_config(&store) {
        Ok(Some(cfg)) => checks.push(ok(
            "config",
            true,
            format!(
                "limits: {} continuations, {}s max duration, bind {}",
                cfg.limits.max_continuations, cfg.limits.max_duration_secs, cfg.controller.bind
            ),
        )),
        Ok(None) => checks.push(ok(
            "config",
            false,
            "no config.toml; defaults in effect (run `cae init` to write one)",
        )),
        Err(e) => checks.push(mk(
            "config",
            CheckStatus::Fail,
            format!("config.toml unreadable: {e}"),
        )),
    }

    // Model registry.
    match models::load_registry(&store) {
        Ok(Some(reg)) => match reg.validate() {
            Ok(()) => checks.push(ok(
                "model_registry",
                true,
                format!("{} models", reg.models.len()),
            )),
            Err(e) => checks.push(mk("model_registry", CheckStatus::Fail, e.to_string())),
        },
        Ok(None) => checks.push(ok(
            "model_registry",
            false,
            "no models.toml (run `cae init` to seed one)",
        )),
        Err(e) => checks.push(mk(
            "model_registry",
            CheckStatus::Fail,
            format!("models.toml unreadable: {e}"),
        )),
    }

    // Runtime state.
    let state: Option<RuntimeState> = {
        let path = store.state_path();
        if !path.exists() {
            checks.push(mk(
                "runtime_state",
                CheckStatus::Pass,
                "never started (no state.json)",
            ));
            None
        } else {
            match store.load_state() {
                Ok(s) => {
                    checks.push(ok(
                        "runtime_state",
                        true,
                        format!("state {} (schema v{})", s.state, s.version),
                    ));
                    Some(s)
                }
                Err(e) => {
                    checks.push(mk(
                        "runtime_state",
                        CheckStatus::Fail,
                        format!("state.json unreadable or corrupt: {e}"),
                    ));
                    None
                }
            }
        }
    };

    // Required project files (same names the live doctor checks).
    let cfg = config::load_config_or_default(&store);
    let (agents_file, cae_file, tasks_file, progress_file) = match &cfg {
        Ok(c) => (
            c.project.agents_file.clone(),
            c.project.cae_file.clone(),
            c.project.tasks_file.clone(),
            c.project.progress_file.clone(),
        ),
        Err(_) => (
            "AGENTS.md".to_string(),
            "CAE.md".to_string(),
            "TASKS.md".to_string(),
            "PROGRESS.md".to_string(),
        ),
    };
    for (label, filename) in [
        ("agents_file", &agents_file),
        ("cae_file", &cae_file),
        ("tasks_file", &tasks_file),
        ("progress_file", &progress_file),
    ] {
        let path = project.join(filename);
        let exists = path.exists();
        checks.push(ok(
            label,
            exists,
            if exists {
                display_path(&path)
            } else {
                format!("missing {}", display_path(&path))
            },
        ));
    }

    // Task list sanity.
    let task_list = match std::fs::read_to_string(project.join(&tasks_file)) {
        Ok(text) => Some(tasks::parse_tasks(&text)),
        Err(_) => None,
    };
    match &task_list {
        Some(t) if !t.tasks.is_empty() => checks.push(ok(
            "task_list",
            true,
            format!("{} tasks, {} done", t.total(), t.done()),
        )),
        Some(_) => checks.push(ok(
            "task_list",
            false,
            "no tasks parsed (file empty or malformed)",
        )),
        None => checks.push(ok("task_list", false, "task list file missing")),
    }

    // Controller absence, in context of the persisted state.
    match &state {
        None => checks.push(mk(
            "controller",
            CheckStatus::Pass,
            "not running (never started)",
        )),
        Some(s)
            if matches!(
                s.state,
                ExecutionState::Inactive | ExecutionState::Halted | ExecutionState::Completed
            ) =>
        {
            checks.push(mk(
                "controller",
                CheckStatus::Pass,
                format!("not running (state settled: {})", s.state),
            ));
        }
        Some(s) => checks.push(mk(
            "controller",
            CheckStatus::Warn,
            format!(
                "not running, but state says {} — it may have crashed; \
                 `cae start` resumes or reconciles",
                s.state
            ),
        )),
    }

    // State consistency (offline rules; client-related rules are live-only).
    if let Some(s) = &state {
        let mut notes: Vec<String> = Vec::new();
        if s.halt_requested && !matches!(s.state, ExecutionState::Halting | ExecutionState::Halted)
        {
            notes.push("halt_requested set but state is not HALTING/HALTED".into());
        }
        checks.push(if notes.is_empty() {
            mk(
                "state_consistency",
                CheckStatus::Pass,
                "consistent (offline view)",
            )
        } else {
            mk("state_consistency", CheckStatus::Warn, notes.join("; "))
        });
    }

    Ok((
        checks,
        "the controller is not running; local checks only".to_string(),
    ))
}
