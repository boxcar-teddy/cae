//! `cae clients` — list connected clients and the last known client.
//!
//! With a controller running the report is live. Without one, no client can
//! be connected, so the report shows the last known client from the
//! persisted state. Read-only: exit code 0.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;

use cae_core::store::Store;
use cae_protocol::messages::{Capabilities, ClientInfo, ClientsResult};

use crate::operator::{self, Operator};
use crate::persisted;
use crate::util::display_path;

/// Timeout for the ctl.clients RPC.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// Run `cae clients`. Returns the process exit code.
pub fn run(project: &Path, json_output: bool) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;

    if operator::controller_running(&project) {
        let op = Operator::connect(&project, CALL_TIMEOUT)?;
        let result: ClientsResult = op.call_typed("ctl.clients", json!({}))?;
        return report(&project, "live", &result, None, json_output);
    }

    let store = Store::open(&project);
    let state = persisted::load_persisted_state(&store)?;
    let result = ClientsResult {
        connected: Vec::new(),
        last_known: state.as_ref().and_then(|s| s.last_client.clone()),
    };
    let note = match &state {
        None if !store.root.exists() => {
            Some("CAE has not been initialized in this project; run `cae init`.")
        }
        None => Some("CAE is initialized but has never been started."),
        Some(_) => Some("the controller is not running; no client can be connected"),
    };
    report(&project, "persisted", &result, note, json_output)
}

fn report(
    project: &Path,
    source: &str,
    result: &ClientsResult,
    note: Option<&str>,
    json_output: bool,
) -> Result<i32> {
    if json_output {
        let mut map = serde_json::Map::new();
        map.insert("source".into(), json!(source));
        map.insert("project".into(), json!(display_path(project)));
        map.insert(
            "result".into(),
            serde_json::to_value(result).context("encoding clients result")?,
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

    if result.connected.is_empty() {
        println!("CAE clients: none connected");
    } else {
        println!("CAE clients: {} connected", result.connected.len());
        for c in &result.connected {
            print_client(c, "  ");
        }
    }
    if let Some(last) = &result.last_known {
        if result.connected.is_empty() {
            println!("CAE clients: last known (not connected):");
        } else {
            println!("  last known (also listed above if still connected):");
        }
        print_client(last, "  ");
    }
    if let Some(note) = note {
        println!("  ({note})");
    }
    Ok(0)
}

fn print_client(c: &ClientInfo, indent: &str) {
    let version = c
        .client_version
        .as_deref()
        .zip(c.plugin_version.as_deref())
        .map(|(cv, pv)| format!(" v{cv} (plugin {pv})"))
        .or_else(|| c.client_version.as_deref().map(|cv| format!(" v{cv}")))
        .unwrap_or_default();
    let session = c.session_id.as_deref().unwrap_or("-");
    let title = c
        .session_title
        .as_deref()
        .map(|t| format!(" \"{t}\""))
        .unwrap_or_default();
    println!(
        "{indent}{}{version} — session {session}{title}",
        c.client_id
    );
    println!("{indent}  project: {}", c.project_dir);
    println!("{indent}  connected at: {}", c.connected_at);
    println!(
        "{indent}  capabilities: {}",
        format_capabilities(&c.capabilities)
    );
}

fn format_capabilities(c: &Capabilities) -> String {
    let mut v = Vec::new();
    if c.continuation {
        v.push("continuation");
    }
    if c.cancellation {
        v.push("cancellation");
    }
    if c.model_switch {
        v.push("model_switch");
    }
    if c.model_list {
        v.push("model_list");
    }
    if c.approval_state {
        v.push("approval_state");
    }
    if c.in_client_commands {
        v.push("in_client_commands");
    }
    if c.task_reporting {
        v.push("task_reporting");
    }
    if v.is_empty() {
        "(none)".to_string()
    } else {
        v.join(", ")
    }
}
