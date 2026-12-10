//! Integration tests for `cae start` (T-020).
//!
//! These drive the real binary: `run_with_exe` spawns the controller as a
//! detached `cae __controller` process (via `CARGO_BIN_EXE_cae`), exactly as
//! the shipped CLI does. One test drives a started controller with a minimal
//! simulated client to prove continuations are dispatched across tasks.

mod common;

use std::io::Read;
use std::net::SocketAddr;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use cae_core::gateway::{self, InboxMsg, Incoming};
use cae_protocol::messages::{Capabilities, RegisterParams};
use cae_protocol::PROTOCOL_VERSION;

use common::{
    cae_exe, controller_info, init_project, shutdown_controller, start, state_name, temp_project,
    ControllerGuard,
};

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

/// Regression test for the detached-controller stdout handle leak.
///
/// When `cae start` runs with its stdout connected to a pipe (as in
/// `cae start | other-tool`, or any harness that captures output), the
/// detached controller must NOT inherit that pipe. Rust's `Command` spawns
/// with `bInheritHandles = TRUE`, so without the fix the controller picked
/// up the spawner's (inheritable) stdout pipe handle — unused, but open —
/// and kept the pipe's write end alive after `cae start` exited. Any
/// pipeline consumer then never saw EOF and hung until the controller
/// terminated. The fix clears the inherit flag on the spawner's standard
/// handles before spawning.
#[test]
fn detached_controller_does_not_inherit_stdout_pipe() {
    let dir = temp_project("pipe-leak");
    init_project(&dir);
    let _guard = ControllerGuard { dir: dir.clone() };

    // Spawn `cae start` with stdout piped, like a pipeline consumer would.
    let mut child = Command::new(cae_exe())
        .arg("--project")
        .arg(&dir)
        .arg("start")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn cae start");

    // Drain stdout on a helper thread; it reports when the pipe hits EOF.
    let mut stdout = child.stdout.take().expect("stdout pipe");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf).ok();
        let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
    });

    // `cae start` exits on its own (it only dispatches ctl.start).
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(s) = child.try_wait().expect("try_wait") {
            break s;
        }
        assert!(Instant::now() < deadline, "cae start did not exit");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "cae start exited with {status}");

    // The run is authorized: the controller is up and stays up.
    assert!(
        cae_cli::operator::controller_running(&dir),
        "controller should be running after start"
    );

    // The key assertion: the stdout pipe reaches EOF even though the
    // controller is still running. If the controller had inherited the
    // pipe, the write end would stay open and this would time out.
    let output = rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| {
            panic!(
                "stdout pipe did not reach EOF: the detached controller \
             inherited the spawner's stdout handle and is keeping the \
             pipe open"
            )
        });
    assert!(
        output.contains("CAE started"),
        "unexpected output: {output}"
    );

    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}
