//! `cae logs` — show the controller event log (`.cae/events.jsonl`).
//!
//! Always read locally from the event log file: the controller appends
//! events immediately (they are not buffered behind state flushes), so the
//! file is identical to what `ctl.logs` would return — and this works with
//! or without a running controller. Read-only: exit code 0.

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::json;

use cae_core::store::Store;
use cae_protocol::messages::LogsResult;

use crate::util::display_path;

/// Run `cae logs`. Returns the process exit code.
pub fn run(project: &Path, limit: u32, after_seq: u64, json_output: bool) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;
    let store = Store::open(&project);
    let events = store.read_events(limit, after_seq)?;
    let last_seq = events.last().map(|e| e.seq).unwrap_or(after_seq);
    let result = LogsResult { events, last_seq };

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "project": display_path(&project),
                "result": result,
            }))
            .context("encoding JSON output")?
        );
        return Ok(0);
    }

    if result.events.is_empty() {
        if after_seq > 0 {
            println!("No events after seq {after_seq}.");
        } else {
            println!("No events recorded yet.");
        }
        return Ok(0);
    }
    println!("CAE logs ({} events):", result.events.len());
    for e in &result.events {
        println!("[{:>4}] {} {} — {}", e.seq, e.at, e.kind, e.message);
    }
    Ok(0)
}
