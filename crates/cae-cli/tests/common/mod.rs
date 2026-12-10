//! Shared helpers for cae-cli integration tests.
//!
//! Each test binary compiles its own copy of this module and uses only a
//! subset of the helpers, hence the crate-wide allow.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A fresh temp directory for one test's project.
pub fn temp_project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cae-cli-{}-{}-{}",
        name,
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The compiled `cae` binary for this build (integration-test convention).
pub fn cae_exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_cae"))
}

/// Init a project and give it a task list (like a real project would have).
pub fn init_project(dir: &Path) {
    cae_cli::commands::init::run(dir, false).unwrap();
    std::fs::write(
        dir.join("TASKS.md"),
        "# Tasks\n\n- [ ] T-001 first task\n- [ ] T-002 second task\n",
    )
    .unwrap();
}

/// Init a project with a task list AND all the project files `cae doctor`
/// checks for (AGENTS.md, CAE.md, TASKS.md, PROGRESS.md) — a fully healthy
/// layout.
pub fn init_full_project(dir: &Path) {
    init_project(dir);
    std::fs::write(dir.join("AGENTS.md"), "# AGENTS\n").unwrap();
    std::fs::write(dir.join("CAE.md"), "# CAE\n").unwrap();
    std::fs::write(dir.join("PROGRESS.md"), "# PROGRESS\n").unwrap();
}

pub fn controller_info(dir: &Path) -> Value {
    let text = std::fs::read_to_string(dir.join(".cae/controller.json"))
        .unwrap_or_else(|e| panic!("controller.json missing: {e}"));
    serde_json::from_str(&text).unwrap()
}

pub fn state_name(dir: &Path) -> String {
    let text = std::fs::read_to_string(dir.join(".cae/state.json")).expect("state.json");
    serde_json::from_str::<Value>(&text).unwrap()["state"]
        .as_str()
        .unwrap()
        .to_string()
}

/// `cae start` in-process, with the real binary as the controller exe.
pub fn start(dir: &Path) -> i32 {
    cae_cli::commands::start::run_with_exe(dir, false, Some(cae_exe())).unwrap()
}

/// The captured result of running the real `cae` binary.
pub struct CaOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Run the real `cae` binary against `dir`, capturing its output.
pub fn run_cae(dir: &Path, args: &[&str]) -> CaOutput {
    let out = Command::new(cae_exe())
        .arg("--project")
        .arg(dir)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn cae");
    CaOutput {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// Graceful shutdown via ctl.shutdown, then wait until unreachable.
pub fn shutdown_controller(dir: &Path) {
    if let Ok(op) = cae_cli::operator::Operator::connect(dir, Duration::from_secs(5)) {
        let _ = op.call("ctl.shutdown", json!({}));
    }
    assert!(
        wait_until_stopped(dir, Duration::from_secs(10)),
        "controller still running after shutdown"
    );
}

/// Wait until no controller is reachable for `dir`. Returns whether it
/// stopped in time.
pub fn wait_until_stopped(dir: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !cae_cli::operator::controller_running(dir) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Hard-kill the controller process (simulating a crash), leaving
/// controller.json and state.json behind.
pub fn kill_controller(dir: &Path) {
    let pid = controller_info(dir)["pid"]
        .as_u64()
        .expect("controller pid");
    #[cfg(windows)]
    {
        let status = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("taskkill");
        assert!(status.success(), "taskkill /F failed for pid {pid}");
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        panic!("kill_controller is only implemented for Windows");
    }
}

/// Ensures the controller is shut down when a test ends — including on
/// panic — so a failed assertion can never orphan a detached controller
/// process. Best-effort: never panics (it may run during unwinding).
///
/// CONTRACT: the guard's shutdown needs `.cae/controller.json`, which lives
/// inside the project directory. A test must therefore not delete the
/// project directory while a controller may still be running. The proven
/// pattern (used by every suite here): create the guard before `start()` so
/// the panic path is covered, then stop the controller explicitly
/// (`shutdown_controller`, or the command under test) *before*
/// `remove_dir_all` in the happy path. If the directory is deleted first,
/// the guard finds no controller.json and silently gives up — orphaning the
/// controller, which then holds any inherited stdio pipe handles open.
pub struct ControllerGuard {
    pub dir: PathBuf,
}

impl Drop for ControllerGuard {
    fn drop(&mut self) {
        if let Ok(op) = cae_cli::operator::Operator::connect(&self.dir, Duration::from_secs(5)) {
            let _ = op.call("ctl.shutdown", json!({}));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if !cae_cli::operator::controller_running(&self.dir) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
