//! `cae init` — initialize CAE in a project directory.
//!
//! Creates the `.cae/` runtime layout, writes a default `config.toml` and
//! seeds `models.toml` when absent (never overwrites existing user files),
//! and reports whether a controller is already running. This command does not
//! require (or start) a controller.

use std::net::SocketAddr;
use std::path::Path;

use anyhow::{Context, Result};
use serde_json::json;

use cae_core::gateway;
use cae_core::store::Store;
use cae_core::{config, models};

/// Run `cae init`. Returns the process exit code.
pub fn run(project: &Path, json_output: bool) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;
    let store = Store::open(&project);

    // Lock check: is a controller already running for this project?
    let controller_running = match store.read_controller_info() {
        Some(info) if info.port > 0 => {
            let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
            gateway::dial(addr).is_ok()
        }
        _ => false,
    };

    let already_initialized = store.state_path().exists() || store.config_path().exists();

    // Runtime layout (.cae/, checkpoints/, events.jsonl).
    store.ensure_layout()?;

    // Default config — only when absent, so an existing config is preserved.
    let config_created = if config::load_config(&store)?.is_none() {
        config::save_config(&store, &config::Config::default())?;
        true
    } else {
        false
    };

    // Model registry — seed the example aliases only when absent.
    let registry_seeded = !store.models_path().exists();
    models::load_registry_or_seed(&store)?;

    // Record the event only when no controller is running (single-writer rule
    // for events.jsonl).
    if !controller_running {
        let _ = store.append_event("init", "cae init", None);
    }

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "initialized": true,
                "already_initialized": already_initialized,
                "project": display_path(&project),
                "config_created": config_created,
                "registry_seeded": registry_seeded,
                "controller_running": controller_running,
            }))
            .context("encoding JSON output")?
        );
    } else {
        print_human(
            &project,
            already_initialized,
            config_created,
            registry_seeded,
            controller_running,
        );
    }
    Ok(0)
}

/// Render a path for display, stripping the Windows extended-length prefix
/// (`\\?\`) that `canonicalize` adds.
fn display_path(p: &Path) -> String {
    let s = p.display().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(stripped) => stripped.to_string(),
        None => s,
    }
}

fn print_human(
    project: &Path,
    already_initialized: bool,
    config_created: bool,
    registry_seeded: bool,
    controller_running: bool,
) {
    if already_initialized {
        println!("CAE already initialized: {}", display_path(project));
        println!("  (ensured .cae/ layout; existing config and registry left untouched)");
    } else {
        println!("Initialized CAE: {}", display_path(project));
        if config_created {
            println!("  .cae/config.toml   default configuration (created)");
        }
        if registry_seeded {
            println!("  .cae/models.toml   model registry (seeded)");
        }
        println!("  .cae/               runtime layout");
    }
    if controller_running {
        println!("Note: a CAE controller is already running for this project.");
    }
    println!("Next: `cae start` to begin autonomous execution.");
}
