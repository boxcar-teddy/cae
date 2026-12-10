//! `cae start` — begin (or resume) autonomous execution.
//!
//! This is the explicit user authorization CAE requires to run. If no
//! controller is running for the project, a detached one is spawned (the same
//! executable in its hidden `__controller` mode); then `ctl.start` is sent to
//! the controller, which resumes from persisted state or starts fresh.

use std::path::Path;
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;

use cae_protocol::messages::StartResult;

use crate::operator::{self, Operator};

/// How long to wait for a freshly spawned controller to become reachable.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Timeout for the ctl.start call itself.
const CALL_TIMEOUT: Duration = Duration::from_secs(15);

/// Run `cae start`. Returns the process exit code.
pub fn run(project: &Path, json_output: bool) -> Result<i32> {
    run_with_exe(project, json_output, None)
}

/// As [`run`], with the controller executable injectable for tests
/// (defaults to the current executable).
pub fn run_with_exe(project: &Path, json_output: bool, exe_override: Option<&Path>) -> Result<i32> {
    let project = std::fs::canonicalize(project)
        .with_context(|| format!("project directory not found: {}", project.display()))?;

    // Spawn a detached controller when none is running. The Child handle is
    // only needed to detect early exit during startup; dropping it does not
    // affect the detached process (std::process::Child never kills on drop).
    let mut we_spawned = false;
    if !operator::controller_running(&project) {
        let exe = match exe_override {
            Some(p) => p.to_path_buf(),
            None => std::env::current_exe().context("locating the cae executable")?,
        };
        let mut spawned = spawn_detached(&exe, &project)?;
        operator::wait_for_controller(&project, Some(&mut spawned), STARTUP_TIMEOUT)?;
        we_spawned = true;
    }

    // The explicit authorization: ask the controller to start (or resume).
    let started = (|| -> Result<StartResult> {
        let op = Operator::connect(&project, CALL_TIMEOUT)?;
        op.call_typed("ctl.start", json!({}))
    })();

    let result: StartResult = match started {
        Ok(r) => r,
        Err(e) => {
            if we_spawned {
                // Do not leave a controller we just spawned running without
                // a started run: best-effort shutdown; if that fails it
                // settles via the startup grace on its own.
                operator::try_shutdown(&project, Duration::from_secs(3));
            }
            return Err(e);
        }
    };

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "started": true,
                "project": display_path(&project),
                "start": result,
            }))
            .context("encoding JSON output")?
        );
    } else {
        print_human(&result);
    }
    Ok(0)
}

/// Spawn `cae --project <dir> __controller` detached from this process.
fn spawn_detached(exe: &Path, project: &Path) -> Result<Child> {
    let mut cmd = ProcessCommand::new(exe);
    cmd.arg("--project")
        .arg(project)
        .arg("__controller")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Detach: no console, own process group, survives CLI exit.
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    let child = cmd
        .spawn()
        .with_context(|| format!("spawning the CAE controller ({})", exe.display()))?;
    Ok(child)
}

fn print_human(result: &StartResult) {
    println!("CAE started: {}", result.state);
    let next = result.next_task.as_deref().unwrap_or("-");
    println!(
        "  tasks: {} of {} complete, next: {}",
        result.tasks_done, result.tasks_total, next
    );
    println!("  {}", result.detail);
}

/// Render a path for display, stripping the Windows extended-length prefix.
fn display_path(p: &Path) -> String {
    let s = p.display().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(stripped) => stripped.to_string(),
        None => s,
    }
}
