//! Integration tests for `cae start` (T-020).
//!
//! These drive the real binary: `run_with_exe` spawns the controller as a
//! detached `cae __controller` process (via `CARGO_BIN_EXE_cae`), exactly as
//! the shipped CLI does. One test drives a started controller with a minimal
//! simulated client to prove continuations are dispatched across tasks.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use cae_core::gateway::{self, InboxMsg, Incoming};
use cae_protocol::messages::{Capabilities, RegisterParams};
use cae_protocol::PROTOCOL_VERSION;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cae-cli-start-{}-{}-{}",
        name,
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The compiled `cae` binary for this build (integration-test convention).
fn cae_exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_cae"))
}

/// Init a project and give it a task list (like a real project would have).
fn init_project(dir: &Path) {
    cae_cli::commands::init::run(dir, false).unwrap();
    std::fs::write(
        dir.join("TASKS.md"),
        "# Tasks\n\n- [ ] T-001 first task\n- [ ] T-002 second task\n",
    )
    .unwrap();
}

fn controller_info(dir: &Path) -> Value {
    let text = std::fs::read_to_string(dir.join(".cae/controller.json"))
        .unwrap_or_else(|e| panic!("controller.json missing: {e}"));
    serde_json::from_str(&text).unwrap()
}

fn state_name(dir: &Path) -> String {
    let text = std::fs::read_to_string(dir.join(".cae/state.json")).expect("state.json");
    serde_json::from_str::<Value>(&text).unwrap()["state"]
        .as_str()
        .unwrap()
        .to_string()
}

fn start(dir: &Path) -> i32 {
    cae_cli::commands::start::run_with_exe(dir, false, Some(cae_exe())).unwrap()
}

/// Graceful shutdown via ctl.shutdown, then wait until unreachable.
fn shutdown_controller(dir: &Path) {
    if let Ok(op) = cae_cli::operator::Operator::connect(dir, Duration::from_secs(5)) {
        let _ = op.call("ctl.shutdown", json!({}));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if !cae_cli::operator::controller_running(dir) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("controller still running after shutdown");
}

/// Ensures the controller is shut down when a test ends — including on
/// panic — so a failed assertion can never orphan a detached controller
/// process. Best-effort: never panics (it may run during unwinding).
struct ControllerGuard {
    dir: PathBuf,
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

#[test]
fn start_spawns_controller_and_reports_running() {
    let dir = temp_project("fresh");
    init_project(&dir);
    assert!(!dir.join(".cae/controller.json").exists());

    let code = start(&dir);
    assert_eq!(code, 0, "cae start succeeds on a fresh project");
    let _guard = ControllerGuard { dir: dir.clone() };

    let info = controller_info(&dir);
    assert!(info["pid"].as_u64().unwrap() > 0, "controller pid recorded");
    assert!(
        info["port"].as_u64().unwrap() > 0,
        "controller port recorded"
    );
    assert_eq!(
        state_name(&dir),
        "RUNNING",
        "start flips INACTIVE -> RUNNING"
    );

    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn start_is_idempotent_when_already_running() {
    let dir = temp_project("idempotent");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    let _guard = ControllerGuard { dir: dir.clone() };
    let info1 = controller_info(&dir);

    // A second start must not spawn a second controller; it is a no-op ack.
    assert_eq!(start(&dir), 0);
    let info2 = controller_info(&dir);
    assert_eq!(info1["pid"], info2["pid"], "no new controller spawned");
    assert_eq!(info1["port"], info2["port"]);
    assert_eq!(state_name(&dir), "RUNNING");

    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn start_resumes_persisted_running_state() {
    let dir = temp_project("resume");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    let guard1 = ControllerGuard { dir: dir.clone() };
    let pid1 = controller_info(&dir)["pid"].as_u64().unwrap();

    // Controller process exits; the authorized run persists as RUNNING.
    shutdown_controller(&dir);
    drop(guard1);
    assert_eq!(state_name(&dir), "RUNNING", "run survives controller exit");

    // cae start again: spawns a fresh controller which resumes the run.
    assert_eq!(start(&dir), 0);
    let _guard2 = ControllerGuard { dir: dir.clone() };
    let info2 = controller_info(&dir);
    assert_ne!(
        info2["pid"].as_u64().unwrap(),
        pid1,
        "a new controller process was spawned"
    );
    assert_eq!(state_name(&dir), "RUNNING");

    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

/// A started controller drives a simulated client: idle -> continue for
/// T-001, turn completes, idle again -> continue for T-002. No further user
/// input in between — that is the core CAE promise, through the real CLI.
#[test]
fn started_controller_dispatches_continuations_to_client() {
    let dir = temp_project("client");
    init_project(&dir);
    assert_eq!(start(&dir), 0);

    // Minimal simulated client over the same gateway transport.
    let info = controller_info(&dir);
    let port = info["port"].as_u64().unwrap() as u16;
    let token = info["token"].as_str().unwrap().to_string();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let (conn, rx) = gateway::dial(addr).expect("dial controller");
    let _guard = ControllerGuard { dir: dir.clone() };

    let params = RegisterParams {
        protocol_version: PROTOCOL_VERSION,
        token,
        client_id: "cae-cli-test".into(),
        client_version: Some("test".into()),
        plugin_version: Some("0.1.0".into()),
        instance_id: "inst-cli-test".into(),
        project_dir: dir.display().to_string(),
        session_id: Some("ses-cli-test".into()),
        session_title: Some("cli test session".into()),
        capabilities: Capabilities::all(),
    };
    let reg = gateway::call(
        &conn,
        &rx,
        "client.register",
        serde_json::to_value(params).unwrap(),
        Duration::from_secs(10),
    )
    .expect("client.register");
    assert_eq!(reg["accepted"], true, "registration rejected: {reg}");

    let send_event = |kind: &str| {
        conn.notify(
            "client.event",
            json!({
                "instance_id": "inst-cli-test",
                "session_id": "ses-cli-test",
                "kind": kind,
            }),
        )
        .expect("send event");
    };

    // Wait for the next client.continue directive; accept it; return params.
    let wait_continue = |rx: &std::sync::mpsc::Receiver<InboxMsg>| -> Value {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                panic!("no client.continue directive arrived in time");
            }
            match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(InboxMsg {
                    msg: Incoming::Request { id, method, params },
                    ..
                }) if method == "client.continue" => {
                    conn.respond_ok(id, json!({"accepted": true, "detail": null}))
                        .expect("accept continue");
                    return params;
                }
                Ok(InboxMsg {
                    msg: Incoming::Request { id, .. },
                    ..
                }) => {
                    // Unexpected directive: answer neutrally and keep waiting.
                    conn.respond_ok(id, json!({})).ok();
                }
                Ok(_) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("controller connection closed unexpectedly")
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    };

    // First turn: idle -> continue for T-001.
    send_event("session_idle");
    let p1 = wait_continue(&rx);
    assert_eq!(
        p1["task"].as_str(),
        Some("T-001"),
        "first continuation: {p1}"
    );

    // The agent completed T-001: mark it complete in TASKS.md exactly as a
    // real agent would after implementing and verifying it.
    std::fs::write(
        dir.join("TASKS.md"),
        "# Tasks\n\n- [x] T-001 first task\n- [ ] T-002 second task\n",
    )
    .unwrap();

    // Turn completes; the session goes idle again -> continue for T-002.
    send_event("execution_started");
    send_event("execution_succeeded");
    send_event("session_idle");
    let p2 = wait_continue(&rx);
    assert_eq!(
        p2["task"].as_str(),
        Some("T-002"),
        "second continuation: {p2}"
    );

    // Still running, still autonomous — no user input between the turns.
    assert_eq!(state_name(&dir), "RUNNING");

    shutdown_controller(&dir);
    drop(conn);
    std::fs::remove_dir_all(&dir).ok();
}
