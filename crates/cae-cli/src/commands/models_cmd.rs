//! `cae models` — list registered models, the active selection and any
//! pending switch. No side effects on execution.
//!
//! With a controller running, the controller performs a live availability
//! check against the connected client (when it supports `client.listModels`).
//! Without one, the report comes from `.cae/models.toml` and the persisted
//! state, clearly labelled. Read-only: exit code 0.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;

use cae_core::models;
use cae_core::store::Store;
use cae_protocol::messages::ModelsResult;

use crate::operator::{self, Operator};
use crate::persisted;
use crate::util::display_path;

/// Timeout for the ctl.models RPC. The controller may block up to ~10s on
/// the client availability check before answering.
const CALL_TIMEOUT: Duration = Duration::from_secs(20);

/// Run `cae models`. Returns the process exit code.
pub fn run(project: &Path, json_output: bool) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;

    // Live path: the controller can check availability against the client.
    if operator::controller_running(&project) {
        let op = Operator::connect(&project, CALL_TIMEOUT)?;
        let result: ModelsResult = op.call_typed("ctl.models", json!({}))?;
        return report(&project, "live", &result, None, json_output);
    }

    // Offline: registry file + persisted state.
    let store = Store::open(&project);
    let registry = models::load_registry(&store)?;
    let state = persisted::load_persisted_state(&store)?;
    let result = ModelsResult {
        models: registry
            .as_ref()
            .map(|r| r.models.iter().map(models::model_info).collect())
            .unwrap_or_default(),
        active: state.as_ref().and_then(|s| s.active_model.clone()),
        pending_switch: state.as_ref().and_then(|s| s.pending_switch.clone()),
        availability_checked: false,
    };
    let note = if registry.is_none() {
        Some("no model registry yet; run `cae init` to seed one")
    } else {
        Some("the controller is not running; reporting persisted state")
    };
    report(&project, "persisted", &result, note, json_output)
}

fn report(
    project: &Path,
    source: &str,
    result: &ModelsResult,
    note: Option<&str>,
    json_output: bool,
) -> Result<i32> {
    if json_output {
        let mut map = serde_json::Map::new();
        map.insert("source".into(), json!(source));
        map.insert("project".into(), json!(display_path(project)));
        map.insert(
            "result".into(),
            serde_json::to_value(result).context("encoding models result")?,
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

    let registry_missing = result.models.is_empty();
    if registry_missing {
        println!("CAE models: none registered");
    } else {
        println!("CAE models ({} registered):", result.models.len());
        for m in &result.models {
            let active = result.active.as_ref().is_some_and(|a| {
                a.model_id == m.model.model_id && a.provider_id == m.model.provider_id
            });
            let marker = if active { '*' } else { ' ' };
            let avail = match m.available {
                Some(true) => "available",
                Some(false) => "unavailable",
                None => "unverified",
            };
            let suffix = if active { "  (active)" } else { "" };
            println!(
                "  {marker} {:<14} {}/{}  [{avail}]{suffix}",
                m.model.alias.as_deref().unwrap_or("-"),
                m.model.provider_id,
                m.model.model_id
            );
        }
    }
    if let Some(p) = &result.pending_switch {
        let target = p.target.alias.as_deref().unwrap_or(&p.target.model_id);
        println!(
            "  pending switch: {target} (requested at {})",
            p.requested_at
        );
    }
    if !result.availability_checked {
        println!("  (availability not checked; no live client connection)");
    }
    if let Some(note) = note {
        println!("  ({note})");
    }
    Ok(0)
}
