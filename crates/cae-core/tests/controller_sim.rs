//! Integration tests: the real controller driven by a simulated client.
//!
//! These tests exercise the full stack (gateway + controller + engine +
//! store) without OpenCode or any AI model. A `SimClient` speaks the client
//! interface over TCP; an `Operator` speaks the ctl.* interface. State is
//! verified through the persisted `.cae/state.json` (the authoritative
//! artifact) and through directive records on the simulated client.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cae_core::controller::Controller;
use cae_core::gateway::{self, Connection, InboxMsg, Incoming};
use cae_protocol::messages::{Capabilities, RegisterParams, RemoteModel};
use cae_protocol::rpc::{RpcError, PROTOCOL_MISMATCH};
use cae_protocol::PROTOCOL_VERSION;
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

fn temp_project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cae-sim-{}-{}-{}",
        name,
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Minimal project files.
    std::fs::write(
        dir.join("TASKS.md"),
        "# Tasks\n\n- [ ] T-001 first task\n- [ ] T-002 second task\n- [ ] T-003 third task\n",
    )
    .unwrap();
    std::fs::write(dir.join("AGENTS.md"), "# Agents\n").unwrap();
    std::fs::write(
        dir.join("CAE.md"),
        "# CAE state\n\nTest project for CAE simulation.\n",
    )
    .unwrap();
    std::fs::write(dir.join("PROGRESS.md"), "# Progress\n").unwrap();
    dir
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Initialize `.cae` for a project the way `cae init` would (layout + config
/// + seeded registry), then spawn the controller on a thread.
///
/// Waits until the controller has written `controller.json` (or 10s elapsed).
fn spawn_controller(project: &Path) -> std::thread::JoinHandle<()> {
    spawn_controller_with(project, &cae_core::config::Config::default())
}

/// As `spawn_controller`, with an explicit config (written before the
/// controller starts so it is loaded at prepare time).
fn spawn_controller_with(
    project: &Path,
    config: &cae_core::config::Config,
) -> std::thread::JoinHandle<()> {
    let store = cae_core::store::Store::open(project);
    store.ensure_layout().unwrap();
    cae_core::config::save_config(&store, config).unwrap();
    cae_core::models::load_registry_or_seed(&store).unwrap();
    let project_for_thread = project.to_path_buf();
    let handle = std::thread::spawn(move || {
        let mut controller = Controller::prepare(&project_for_thread).expect("controller prepare");
        controller.run().expect("controller run");
    });
    // Wait for readiness.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if project.join(".cae/controller.json").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        project.join(".cae/controller.json").exists(),
        "controller did not become ready (prepare failed?)"
    );
    handle
}

fn controller_info(project: &Path) -> Value {
    let text =
        std::fs::read_to_string(project.join(".cae/controller.json")).expect("controller.json");
    serde_json::from_str(&text).unwrap()
}

fn read_state(project: &Path) -> Value {
    let text = std::fs::read_to_string(project.join(".cae/state.json")).expect("state.json");
    serde_json::from_str(&text).unwrap()
}

fn state_name(project: &Path) -> String {
    read_state(project)["state"].as_str().unwrap().to_string()
}

fn wait_for_state(project: &Path, state: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(s) = std::fs::read_to_string(project.join(".cae/state.json")) {
            if let Ok(v) = serde_json::from_str::<Value>(&s) {
                if v["state"].as_str() == Some(state) {
                    return true;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

fn wait_for_controller_exit(project: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !project.join(".cae/controller.json").exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

/// Poll `rx` until an RPC error response arrives; return its code. Success
/// responses and timeouts are skipped until the deadline passes.
fn next_rpc_error_code(rx: &std::sync::mpsc::Receiver<InboxMsg>, timeout: Duration) -> Option<i32> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let msg = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if let Incoming::Response(_, Ok(_)) = msg.msg {
            continue; // success response; keep waiting for an error
        }
        if let Incoming::Response(_, Err(e)) = msg.msg {
            return Some(e.code);
        }
    }
    None
}

/// Operator connection: authenticates and issues ctl.* commands.
struct Operator {
    conn: Connection,
    rx: std::sync::mpsc::Receiver<InboxMsg>,
}

impl Operator {
    fn new(project: &Path) -> Self {
        let info = controller_info(project);
        let port = info["port"].as_u64().unwrap() as u16;
        let token = info["token"].as_str().unwrap().to_string();
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let (conn, rx) = gateway::dial(addr).expect("dial controller");
        let op = Self { conn, rx };
        let res = op
            .call("ctl.auth", json!({"token": token}))
            .expect("ctl.auth");
        assert_eq!(res["authorized"], true);
        op
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        match gateway::call(
            &self.conn,
            &self.rx,
            method,
            params,
            Duration::from_secs(15),
        ) {
            Ok(v) => Ok(v),
            Err(e) => Err(RpcError {
                code: -1,
                message: format!("{e}"),
                data: None,
            }),
        }
    }

    /// Call expecting success; panics with the RPC error otherwise.
    fn ok(&self, method: &str, params: Value) -> Value {
        match self.call(method, params) {
            Ok(v) => v,
            Err(e) => panic!("{method} failed: RPC {} {}", e.code, e.message),
        }
    }

    fn shutdown(&self) {
        let _ = self.call("ctl.shutdown", json!({}));
    }
}

/// A simulated client plugin: registers, forwards events, answers directives.
#[derive(Clone)]
struct SimClient {
    conn: Arc<Connection>,
    rx: Arc<Mutex<std::sync::mpsc::Receiver<InboxMsg>>>,
    directives: Arc<Mutex<Vec<Recorded>>>,
    running: Arc<AtomicBool>,
    instance_id: String,
    session_id: String,
}

#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    params: Value,
}

/// Behavior switches for the simulated client (set before starting).
#[derive(Clone)]
struct SimBehavior {
    accept_continue: bool,
    cancel_interrupted: bool,
    activate_model: bool,
    remote_models: Vec<RemoteModel>,
    /// When true, the client ignores cancel directives (simulates a hung
    /// client) — used to test unconfirmed-cancellation reporting.
    ignore_cancel: bool,
}

impl Default for SimBehavior {
    fn default() -> Self {
        Self {
            accept_continue: true,
            cancel_interrupted: true,
            activate_model: true,
            remote_models: vec![RemoteModel {
                provider_id: "ai-box".into(),
                model_id: "Qwen4-35B-A3B".into(),
                name: None,
            }],
            ignore_cancel: false,
        }
    }
}

impl SimClient {
    fn connect(project: &Path, caps: Capabilities, behavior: SimBehavior) -> Self {
        let info = controller_info(project);
        let port = info["port"].as_u64().unwrap() as u16;
        let token = info["token"].as_str().unwrap().to_string();
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let (conn, rx) = gateway::dial(addr).expect("dial controller");
        let conn = Arc::new(conn);
        let rx = Arc::new(Mutex::new(rx));
        let directives: Arc<Mutex<Vec<Recorded>>> = Arc::new(Mutex::new(Vec::new()));
        let running = Arc::new(AtomicBool::new(true));
        let instance_id = format!("inst-{}", COUNTER.fetch_add(1000, Ordering::SeqCst));
        let session_id = format!("ses-{}", COUNTER.load(Ordering::SeqCst));

        // Register.
        let params = RegisterParams {
            protocol_version: PROTOCOL_VERSION,
            token,
            client_id: "sim".into(),
            client_version: Some("test".into()),
            plugin_version: Some("0.1.0".into()),
            instance_id: instance_id.clone(),
            project_dir: project.display().to_string(),
            session_id: Some(session_id.clone()),
            session_title: Some("sim session".into()),
            capabilities: caps,
        };
        let reg = gateway::call(
            &conn,
            &rx.lock().unwrap(),
            "client.register",
            serde_json::to_value(params).unwrap(),
            Duration::from_secs(10),
        )
        .expect("client.register");
        assert_eq!(reg["accepted"], true, "registration rejected: {reg}");

        // Reader/answerer thread.
        let client = SimClient {
            conn: Arc::clone(&conn),
            rx: Arc::clone(&rx),
            directives: Arc::clone(&directives),
            running: Arc::clone(&running),
            instance_id: instance_id.clone(),
            session_id: session_id.clone(),
        };
        let behavior = Arc::new(Mutex::new(behavior));
        {
            let c = client.clone();
            let b = Arc::clone(&behavior);
            std::thread::spawn(move || c.serve(b));
        }
        // Keep the behavior handle reachable for tests via the client clone.
        client
    }

    fn serve(&self, behavior: Arc<Mutex<SimBehavior>>) {
        let rx = self.rx.lock().unwrap();
        while self.running.load(Ordering::SeqCst) {
            let msg = match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(m) => m,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if let Incoming::Request { id, method, params } = msg.msg {
                let b = behavior.lock().unwrap().clone();
                self.directives.lock().unwrap().push(Recorded {
                    method: method.clone(),
                    params: params.clone(),
                });
                let response = match method.as_str() {
                    "client.continue" => json!({"accepted": b.accept_continue, "detail": null}),
                    "client.cancel" => {
                        if b.ignore_cancel {
                            // Never answer: simulate a hung client.
                            continue;
                        }
                        json!({
                            "interrupted": b.cancel_interrupted,
                            "active_operations": if b.cancel_interrupted { vec![] } else { vec!["turn"] },
                            "note": null,
                        })
                    }
                    "client.selectModel" => {
                        json!({"activated": b.activate_model, "detail": null})
                    }
                    "client.listModels" => json!({"models": b.remote_models}),
                    other => {
                        self.conn
                            .respond_err(id, -32601, &format!("unknown {other}"))
                            .ok();
                        continue;
                    }
                };
                self.conn.respond_ok(id, response).ok();
            }
        }
    }

    fn send_event(&self, event: Value) {
        let mut params = json!({
            "instance_id": self.instance_id,
            "session_id": self.session_id,
        });
        {
            let obj = params.as_object_mut().unwrap();
            for (k, v) in event.as_object().unwrap() {
                obj.insert(k.clone(), v.clone());
            }
        }
        self.conn.notify("client.event", params).ok();
    }

    fn idle(&self) {
        self.send_event(json!({"kind": "session_idle"}));
    }

    fn execution_started(&self) {
        self.send_event(json!({"kind": "execution_started"}));
    }

    fn execution_succeeded(&self) {
        self.send_event(json!({"kind": "execution_succeeded"}));
    }

    fn execution_failed(&self, error: Option<&str>) {
        self.send_event(json!({"kind": "execution_failed", "error": error}));
    }

    #[allow(dead_code)] // halt/interrupt scenarios (spec §15 matrix)
    fn execution_interrupted(&self) {
        self.send_event(json!({"kind": "execution_interrupted"}));
    }

    fn permission_asked(&self, pending: u32) {
        self.send_event(json!({"kind": "permission_asked", "pending": pending}));
    }

    fn permission_resolved(&self, pending: u32) {
        self.send_event(json!({"kind": "permission_resolved", "pending": pending}));
    }

    #[allow(dead_code)] // model-selection events (spec §15 matrix)
    fn model_selected(&self, provider: &str, model: &str) {
        self.send_event(json!({
            "kind": "model_selected",
            "provider_id": provider,
            "model_id": model,
        }));
    }

    #[allow(dead_code)] // client.report task-completion reports (spec §15 matrix)
    fn report(&self, report: Value) {
        let mut params = json!({
            "instance_id": self.instance_id,
            "session_id": self.session_id,
        });
        {
            let obj = params.as_object_mut().unwrap();
            for (k, v) in report.as_object().unwrap() {
                obj.insert(k.clone(), v.clone());
            }
        }
        self.conn.notify("client.report", params).ok();
    }

    fn wait_for_directive(&self, method: &str, timeout: Duration) -> Option<Recorded> {
        self.wait_for_directive_n(method, 1, timeout)
    }

    /// Wait until at least `n` directives of `method` have been recorded and
    /// return the nth one (1-based).
    fn wait_for_directive_n(&self, method: &str, n: usize, timeout: Duration) -> Option<Recorded> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let recs = self.directives.lock().unwrap();
            let matching: Vec<Recorded> = recs
                .iter()
                .filter(|r| r.method == method)
                .cloned()
                .collect();
            if matching.len() >= n {
                return Some(matching[n - 1].clone());
            }
            drop(recs);
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    fn directive_count(&self, method: &str) -> usize {
        self.directives
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.method == method)
            .count()
    }

    fn disconnect(&self) {
        self.running.store(false, Ordering::SeqCst);
        // Drop the write side: closing the connection.
        self.conn.close();
    }
}

fn all_caps() -> Capabilities {
    Capabilities::all()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn initial_state_is_inactive_and_start_requires_authorization() {
    let dir = temp_project("inactive");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    assert_eq!(state_name(&dir), "INACTIVE");

    // Start is the explicit authorization; it flips to RUNNING.
    let res = op.ok("ctl.start", json!({}));
    assert_eq!(res["state"], "RUNNING");
    assert_eq!(state_name(&dir), "RUNNING");

    // Without a client, status reports no client.
    let status = op.ok("ctl.status", json!({}));
    assert!(status["client"].is_null());
    assert_eq!(status["tasks_total"], 3);
    assert_eq!(status["next_task"], "T-001");

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn start_dispatches_continuation_and_turn_end_drives_next_task() {
    let dir = temp_project("continuation");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());

    op.ok("ctl.start", json!({}));

    // The controller kicks on registration: first continuation for T-001.
    let cont = client
        .wait_for_directive("client.continue", Duration::from_secs(10))
        .expect("continuation dispatched");
    let prompt = cont.params["prompt"].as_str().unwrap();
    assert!(
        prompt.contains("T-001"),
        "prompt should target T-001: {prompt}"
    );
    assert!(prompt.contains("CAE.md"));
    assert_eq!(cont.params["task"], "T-001");
    assert_eq!(cont.params["attempt"], 1);

    // The turn runs; the AI marks T-001 complete in TASKS.md as part of the
    // turn (as instructed by the prompt), then the turn ends.
    client.execution_started();
    let tasks_path = dir.join("TASKS.md");
    let tasks = std::fs::read_to_string(&tasks_path).unwrap();
    std::fs::write(&tasks_path, tasks.replace("- [ ] T-001", "- [x] T-001")).unwrap();
    client.execution_succeeded();

    // Turn end is the primary dispatch trigger (T-034: OpenCode 2.4.6 does
    // not emit session.idle in the headless flow) — T-002 is dispatched
    // automatically with no idle event and no user "next".
    let cont2 = client
        .wait_for_directive_n("client.continue", 2, Duration::from_secs(10))
        .expect("second continuation");
    assert_eq!(cont2.params["task"], "T-002");

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn all_tasks_complete_completes_run_and_controller_exits() {
    let dir = temp_project("complete");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));

    let tasks_path = dir.join("TASKS.md");
    for (i, task) in ["T-001", "T-002", "T-003"].into_iter().enumerate() {
        let cont = client
            .wait_for_directive_n("client.continue", i + 1, Duration::from_secs(10))
            .unwrap_or_else(|| panic!("continuation for {task} never dispatched"));
        assert_eq!(cont.params["task"], task);
        client.execution_started();
        // The AI marks the task complete as part of the turn, then the turn
        // ends; turn-end evaluation dispatches the next task (or completes).
        let tasks = std::fs::read_to_string(&tasks_path).unwrap();
        std::fs::write(
            &tasks_path,
            tasks.replace(&format!("- [ ] {task}"), &format!("- [x] {task}")),
        )
        .unwrap();
        client.execution_succeeded();
    }
    // A late idle event is harmless once COMPLETED (state guards).
    client.idle();

    // After the last task: COMPLETED, and the controller exits on its own.
    assert!(wait_for_state(&dir, "COMPLETED", Duration::from_secs(10)));
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(10)));
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn graceful_stop_finishes_current_turn_then_deactivates() {
    let dir = temp_project("stop");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));

    // Turn in progress; stop requested.
    client.execution_started();
    let res = op.ok("ctl.stop", json!({}));
    assert_eq!(res["state"], "STOPPING");
    assert_eq!(state_name(&dir), "STOPPING");

    // Idle during STOPPING does not dispatch new work.
    client.execution_succeeded();
    client.idle();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        client.directive_count("client.continue"),
        1,
        "no new work after stop"
    );
    assert!(wait_for_state(&dir, "INACTIVE", Duration::from_secs(10)));
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(10)));

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn halt_cancels_active_execution_and_reports_honestly() {
    let dir = temp_project("halt");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    client.execution_started();

    // HALT while a turn is active: cancel directive must be sent and the
    // result reported.
    let halt_res = op.ok("ctl.halt", json!({}));
    assert_eq!(halt_res["state"], "HALTED");
    assert_eq!(halt_res["interrupted"], true);
    assert_eq!(state_name(&dir), "HALTED");
    let cancel = client
        .wait_for_directive("client.cancel", Duration::from_secs(5))
        .expect("cancel directive");
    assert_eq!(cancel.params["reason"], "CAE HALT");

    // No further continuations after halt.
    client.idle();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(client.directive_count("client.continue"), 1);
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(10)));

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn halt_with_unresponsive_client_reports_unconfirmed() {
    let dir = temp_project("halt-hang");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let behavior = SimBehavior {
        ignore_cancel: true,
        ..Default::default()
    };
    let client = SimClient::connect(&dir, all_caps(), behavior);
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    client.execution_started();

    // Use a short cancel timeout via config to keep the test fast.
    let store = cae_core::store::Store::open(&dir);
    let mut cfg = cae_core::config::load_config(&store).unwrap().unwrap();
    cfg.limits.cancel_timeout_ms = 500;
    cfg.limits.tick_ms = 50;
    cae_core::config::save_config(&store, &cfg).unwrap();
    // NOTE: the running controller already loaded its config, so the cancel
    // timeout in effect is the default. The assertion below is what matters:
    // an unanswered cancel must never be reported as success.
    let halt_res = op.ok("ctl.halt", json!({}));
    assert_eq!(halt_res["state"], "HALTED");
    // The client never answered; cancellation must NOT be reported as success.
    assert_ne!(halt_res["interrupted"], json!(true));
    let detail = halt_res["detail"].as_str().unwrap_or("");
    assert!(
        detail.contains("unconfirmed") || detail.contains("no response"),
        "detail must be honest about unconfirmed cancellation: {detail}"
    );
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(20)));

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn halt_prevents_queued_continuation_dispatch() {
    let dir = temp_project("halt-queued");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    // continuation_in_flight is true (no execution.started yet).
    // Halt now: nothing was "running" client-side, but a continuation is in
    // flight; halt must settle and never dispatch again.
    let halt_res = op.ok("ctl.halt", json!({}));
    assert_eq!(halt_res["state"], "HALTED");
    client.idle();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(client.directive_count("client.continue"), 1);
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(10)));

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn halted_run_does_not_restart_without_explicit_start() {
    let dir = temp_project("no-autorestart");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    op.ok("ctl.halt", json!({}));
    assert_eq!(state_name(&dir), "HALTED");

    // Repeated idle events must not resurrect execution.
    for _ in 0..3 {
        client.idle();
    }
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(state_name(&dir), "HALTED");
    assert_eq!(client.directive_count("client.continue"), 1);

    op.shutdown();
    let _ = ctl.join();
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(5)));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn duplicate_idle_events_do_not_duplicate_continuations() {
    let dir = temp_project("dup-idle");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));

    // Burst of duplicate idle events while the continuation is in flight.
    for _ in 0..5 {
        client.idle();
    }
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(client.directive_count("client.continue"), 1);

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------
// T-034 regressions: OpenCode 2.4.6 server mode does not emit session.idle
// in the headless flow (verified against a real session: the event stream
// ends at session.execution.succeeded). Turn-end events alone must drive the
// whole loop — dispatch, stop settling, and user-interrupt settling.
// ---------------------------------------------------------------------------

#[test]
fn turn_end_without_idle_events_drives_continuations() {
    let dir = temp_project("no-idle-events");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));

    let tasks_path = dir.join("TASKS.md");
    // Three full task cycles; NO session_idle event is ever sent.
    for (i, task) in ["T-001", "T-002", "T-003"].into_iter().enumerate() {
        let cont = client
            .wait_for_directive_n("client.continue", i + 1, Duration::from_secs(10))
            .unwrap_or_else(|| {
                panic!("continuation for {task} never dispatched without idle events")
            });
        assert_eq!(cont.params["task"], task);
        client.execution_started();
        let tasks = std::fs::read_to_string(&tasks_path).unwrap();
        std::fs::write(
            &tasks_path,
            tasks.replace(&format!("- [ ] {task}"), &format!("- [x] {task}")),
        )
        .unwrap();
        client.execution_succeeded();
    }

    // The run completes on turn end alone.
    assert!(wait_for_state(&dir, "COMPLETED", Duration::from_secs(10)));

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn stop_during_busy_turn_settles_at_turn_end_without_idle() {
    let dir = temp_project("stop-no-idle");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));

    client.execution_started();
    let res = op.ok("ctl.stop", json!({}));
    assert_eq!(res["state"], "STOPPING");

    // The turn ends; with no session_idle event the stop must still settle
    // (previously STOPPING could hang forever waiting for an idle).
    client.execution_succeeded();
    assert!(wait_for_state(&dir, "INACTIVE", Duration::from_secs(10)));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        client.directive_count("client.continue"),
        1,
        "no new work after stop"
    );
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(10)));

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn user_interrupt_settles_stopping_at_turn_end() {
    let dir = temp_project("user-interrupt");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));

    // The user interrupts in the client (no CAE halt): dispatch stops, and
    // the run settles to INACTIVE at turn end — no idle event required.
    client.execution_started();
    client.execution_interrupted();
    assert!(wait_for_state(&dir, "INACTIVE", Duration::from_secs(10)));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(client.directive_count("client.continue"), 1);
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(10)));

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn pending_approvals_block_continuation() {
    let dir = temp_project("approvals");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    // The agent asks permission mid-turn; the turn ends with the approval
    // still pending. Turn-end evaluation must wait, not dispatch.
    client.execution_started();
    client.permission_asked(1);
    client.execution_succeeded();
    client.idle();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        client.directive_count("client.continue"),
        1,
        "must wait for approval"
    );

    // Approval resolved: continuation proceeds.
    client.permission_resolved(0);
    client.idle();
    let _ = client
        .wait_for_directive_n("client.continue", 2, Duration::from_secs(10))
        .expect("continuation after approval resolved");
    assert_eq!(client.directive_count("client.continue"), 2);

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn model_switch_at_task_boundary_with_handover() {
    let dir = temp_project("switch");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let mut caps = all_caps();
    caps.model_list = true;
    let client = SimClient::connect(&dir, caps, SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));

    // Request a switch mid-turn; it must queue for the boundary.
    let res = op.ok("ctl.switch", json!({"alias": "Qwen4_Q4"}));
    assert_eq!(res["pending"], true);

    // Turn finishes; idle commits the switch.
    client.execution_started();
    client.execution_succeeded();
    client.idle();

    let sel = client
        .wait_for_directive("client.selectModel", Duration::from_secs(10))
        .expect("selectModel directive");
    assert_eq!(sel.params["provider_id"], "ai-box");
    assert_eq!(sel.params["model_id"], "Qwen4-35B-A3B");

    // Handover must be persisted before the switch.
    let handover_path = dir.join(".cae/handover.json");
    assert!(handover_path.exists(), "handover.json must exist");
    let handover: Value =
        serde_json::from_str(&std::fs::read_to_string(&handover_path).unwrap()).unwrap();
    assert_eq!(handover["to_model"]["model_id"], "Qwen4-35B-A3B");

    // After confirmation, execution resumes with the handover-aware prompt.
    let cont = client
        .wait_for_directive_n("client.continue", 2, Duration::from_secs(10))
        .expect("continuation after switch");
    let prompt = cont.params["prompt"].as_str().unwrap();
    assert!(
        prompt.contains("handover.json"),
        "post-switch prompt references handover: {prompt}"
    );

    let status = op.ok("ctl.status", json!({}));
    assert_eq!(status["state"], "RUNNING");
    assert_eq!(status["active_model"]["model_id"], "Qwen4-35B-A3B");
    assert!(status["pending_switch"].is_null());

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn failed_model_switch_blocks_and_never_substitutes() {
    let dir = temp_project("switch-fail");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let mut caps = all_caps();
    caps.model_list = false; // skip availability pre-check
    let behavior = SimBehavior {
        activate_model: false,
        ..Default::default()
    };
    let client = SimClient::connect(&dir, caps, behavior);
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    op.ok("ctl.switch", json!({"alias": "Qwen4_BF16"}));
    client.execution_started();
    client.execution_succeeded();
    client.idle();

    assert!(wait_for_state(&dir, "BLOCKED", Duration::from_secs(10)));
    let status = op.ok("ctl.status", json!({}));
    let reason = status["state_reason"].as_str().unwrap();
    assert!(reason.contains("model switch failed"), "{reason}");
    // No continuation was dispatched with a different model.
    assert_eq!(client.directive_count("client.continue"), 1);
    // Blockers recorded.
    assert!(!status["blockers"].as_array().unwrap().is_empty());

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cancel_switch_removes_pending_request() {
    let dir = temp_project("cancel-switch");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let mut caps = all_caps();
    caps.model_list = false; // skip the availability pre-check (not under test here)
    let client = SimClient::connect(&dir, caps, SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    op.ok("ctl.switch", json!({"alias": "Qwen4_Q8"}));
    let res = op.ok("ctl.cancel_switch", json!({}));
    assert!(res["detail"].as_str().unwrap().contains("cancelled"));

    // Idle must NOT trigger a switch.
    client.execution_started();
    client.execution_succeeded();
    client.idle();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(client.directive_count("client.selectModel"), 0);
    // Normal continuation proceeds instead.
    assert_eq!(client.directive_count("client.continue"), 2);

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn switch_to_unavailable_model_is_refused() {
    let dir = temp_project("switch-unavailable");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let mut caps = all_caps();
    caps.model_list = true;
    // Client reports a model list that does NOT include Qwen4_Q4's id.
    let behavior = SimBehavior {
        remote_models: vec![RemoteModel {
            provider_id: "other".into(),
            model_id: "model-x".into(),
            name: None,
        }],
        ..Default::default()
    };
    let client = SimClient::connect(&dir, caps, behavior);
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));

    // Raw call to observe the RPC error code.
    let info = controller_info(&dir);
    let port = info["port"].as_u64().unwrap() as u16;
    let token = info["token"].as_str().unwrap().to_string();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let (conn, rx) = gateway::dial(addr).unwrap();
    gateway::call(
        &conn,
        &rx,
        "ctl.auth",
        json!({"token": token}),
        Duration::from_secs(5),
    )
    .unwrap();
    let _id = conn
        .send_request("ctl.switch", json!({"alias": "Qwen4_Q4"}))
        .unwrap();
    let code = next_rpc_error_code(&rx, Duration::from_secs(10));
    assert_eq!(code, Some(cae_protocol::rpc::MODEL_NOT_FOUND));
    // Nothing was queued.
    let status = op.ok("ctl.status", json!({}));
    assert!(status["pending_switch"].is_null());

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn client_without_continuation_capability_blocks() {
    let dir = temp_project("no-continuation");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let caps = Capabilities {
        continuation: false,
        ..all_caps()
    };
    let client = SimClient::connect(&dir, caps, SimBehavior::default());
    op.ok("ctl.start", json!({}));
    // Registration kick evaluates idle -> blocked (no continuation capability).
    assert!(wait_for_state(&dir, "BLOCKED", Duration::from_secs(10)));
    let status = op.ok("ctl.status", json!({}));
    assert!(
        status["state_reason"]
            .as_str()
            .unwrap()
            .contains("continuation"),
        "{status}"
    );
    assert_eq!(client.directive_count("client.continue"), 0);

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn repeated_failures_block_the_run() {
    let dir = temp_project("failures");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));

    // Three consecutive failed turns (default max_consecutive_failures = 3).
    for _ in 0..3 {
        client.execution_started();
        client.execution_failed(Some("test failure"));
        client.idle();
        std::thread::sleep(Duration::from_millis(150));
    }
    assert!(wait_for_state(&dir, "BLOCKED", Duration::from_secs(10)));
    let status = op.ok("ctl.status", json!({}));
    assert!(
        status["state_reason"].as_str().unwrap().contains("failed"),
        "{status}"
    );

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn lack_of_progress_blocks_the_run() {
    let dir = temp_project("stall");
    // Isolate the stall detector: with default limits the per-task attempt cap
    // (3) trips before the no-progress limit (4) on a static task list, so
    // raise the attempt cap to let the stall detector fire first.
    let mut cfg = cae_core::config::Config::default();
    cfg.limits.max_task_attempts = 20;
    let ctl = spawn_controller_with(&dir, &cfg);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));

    // Turns succeed but the task list never changes (max_no_progress = 4).
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    for _ in 0..4 {
        client.execution_started();
        client.execution_succeeded();
        client.idle();
        std::thread::sleep(Duration::from_millis(150));
    }
    assert!(wait_for_state(&dir, "BLOCKED", Duration::from_secs(10)));
    let status = op.ok("ctl.status", json!({}));
    assert!(
        status["state_reason"]
            .as_str()
            .unwrap()
            .contains("progress"),
        "{status}"
    );

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn client_disconnect_and_reconnect_resumes() {
    let dir = temp_project("reconnect");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));

    // Disconnect mid-run.
    client.disconnect();
    std::thread::sleep(Duration::from_millis(300));
    let status = op.ok("ctl.status", json!({}));
    assert!(status["client"].is_null());
    assert_eq!(
        status["state"], "RUNNING",
        "state persists across disconnect"
    );

    // Reconnect: a fresh client registers; the kick re-dispatches.
    let client2 = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    let _ = client2
        .wait_for_directive("client.continue", Duration::from_secs(10))
        .expect("continuation after reconnect");

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn controller_restart_recovers_persisted_state() {
    let dir = temp_project("restart");
    // First run: start, halt, controller exits.
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    op.ok("ctl.halt", json!({}));
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(10)));
    let _ = ctl.join();
    assert_eq!(state_name(&dir), "HALTED");

    // Restart: state must survive as HALTED (no automatic resume).
    let ctl2 = spawn_controller(&dir);
    let op2 = Operator::new(&dir);
    let status = op2.ok("ctl.status", json!({}));
    assert_eq!(status["state"], "HALTED");
    assert_eq!(status["halt_requested"], true);

    // Explicit start is required and works from HALTED.
    let res = op2.ok("ctl.start", json!({}));
    assert_eq!(res["state"], "RUNNING");
    assert_eq!(state_name(&dir), "RUNNING");

    op2.shutdown();
    let _ = ctl2.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn corrupted_state_is_recovered_on_prepare() {
    let dir = temp_project("corrupt");
    // Create layout and corrupt state.json before the controller starts.
    let store = cae_core::store::Store::open(&dir);
    store.ensure_layout().unwrap();
    std::fs::write(store.state_path(), b"{corrupted!!").unwrap();

    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    // Fresh INACTIVE state after recovery.
    assert_eq!(state_name(&dir), "INACTIVE");
    let events = store.read_events(0, 0).unwrap();
    assert!(
        events.iter().any(|e| e.kind == "recovery"),
        "recovery must be logged: {events:?}"
    );
    // Backup file exists.
    let backups = std::fs::read_dir(dir.join(".cae"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("state.json.corrupt-")
        })
        .count();
    assert_eq!(backups, 1);

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn unauthorized_operator_and_client_are_rejected() {
    let dir = temp_project("unauthorized");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);

    // Unauthenticated connection cannot issue commands.
    let info = controller_info(&dir);
    let port = info["port"].as_u64().unwrap() as u16;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let (conn, rx) = gateway::dial(addr).unwrap();
    let _id = conn.send_request("ctl.start", json!({})).unwrap();
    let code = next_rpc_error_code(&rx, Duration::from_secs(5));
    assert_eq!(code, Some(cae_protocol::rpc::UNAUTHORIZED));

    // Bad token on register is rejected.
    let params = RegisterParams {
        protocol_version: PROTOCOL_VERSION,
        token: "wrong-token".into(),
        client_id: "evil".into(),
        client_version: None,
        plugin_version: None,
        instance_id: "evil-1".into(),
        project_dir: dir.display().to_string(),
        session_id: None,
        session_title: None,
        capabilities: all_caps(),
    };
    let res = gateway::call(
        &conn,
        &rx,
        "client.register",
        serde_json::to_value(params).unwrap(),
        Duration::from_secs(5),
    );
    assert!(res.is_err(), "bad token must be rejected");

    // Protocol mismatch is rejected: fresh connection, valid token, wrong
    // protocol version.
    let (conn2, rx2) = gateway::dial(addr).unwrap();
    let params = RegisterParams {
        protocol_version: PROTOCOL_VERSION + 99,
        token: info["token"].as_str().unwrap().to_string(),
        client_id: "future".into(),
        client_version: None,
        plugin_version: None,
        instance_id: "future-1".into(),
        project_dir: dir.display().to_string(),
        session_id: None,
        session_title: None,
        capabilities: all_caps(),
    };
    let res = gateway::call(
        &conn2,
        &rx2,
        "client.register",
        serde_json::to_value(params).unwrap(),
        Duration::from_secs(5),
    );
    let msg = format!("{}", res.unwrap_err());
    assert!(
        msg.contains(&PROTOCOL_MISMATCH.to_string()),
        "expected protocol mismatch error, got: {msg}"
    );
    drop(conn2);

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn two_projects_run_independently() {
    let dir_a = temp_project("proj-a");
    let dir_b = temp_project("proj-b");
    let ctl_a = spawn_controller(&dir_a);
    let ctl_b = spawn_controller(&dir_b);
    let op_a = Operator::new(&dir_a);
    let op_b = Operator::new(&dir_b);

    op_a.ok("ctl.start", json!({}));
    assert_eq!(state_name(&dir_a), "RUNNING");
    assert_eq!(state_name(&dir_b), "INACTIVE", "B is unaffected by A");

    op_b.ok("ctl.start", json!({}));
    op_a.ok("ctl.halt", json!({}));
    assert_eq!(state_name(&dir_a), "HALTED");
    assert_eq!(state_name(&dir_b), "RUNNING");

    op_a.shutdown();
    op_b.shutdown();
    let _ = ctl_a.join();
    let _ = ctl_b.join();
    std::fs::remove_dir_all(&dir_a).ok();
    std::fs::remove_dir_all(&dir_b).ok();
}

#[test]
fn start_cannot_bypass_in_progress_halt() {
    let dir = temp_project("start-during-halt");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    // No client: halt from INACTIVE goes straight to HALTED... to test the
    // HALTING window we need an active run with a hanging cancel.
    let behavior = SimBehavior {
        ignore_cancel: true,
        ..Default::default()
    };
    let client = SimClient::connect(&dir, all_caps(), behavior);
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));
    client.execution_started();

    // Issue halt from a second operator connection; while HALTING is in
    // progress (cancel pending, client hung), a start must be refused.
    let info = controller_info(&dir);
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], info["port"].as_u64().unwrap() as u16));
    let (halt_conn, halt_rx) = gateway::dial(addr).unwrap();
    let token = info["token"].as_str().unwrap().to_string();
    gateway::call(
        &halt_conn,
        &halt_rx,
        "ctl.auth",
        json!({"token": token}),
        Duration::from_secs(5),
    )
    .unwrap();
    // Send halt asynchronously (do not wait for the response).
    halt_conn.send_request("ctl.halt", json!({})).unwrap();

    // While HALTING, start from the first operator is refused. Poll until the
    // state is HALTING, then issue start.
    let mut tried = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if state_name(&dir) == "HALTING" && !tried {
            tried = true;
            let id = op.conn.send_request("ctl.start", json!({})).unwrap();
            let _ = id;
            // Read the refusal.
            let code = next_rpc_error_code(&op.rx, Duration::from_secs(5));
            assert_eq!(
                code,
                Some(cae_protocol::rpc::STATE_CONFLICT),
                "start during HALTING must be refused"
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(tried, "never observed HALTING state");

    // Let the halt finish (client hung -> unconfirmed after cancel timeout).
    let dl = Instant::now() + Duration::from_secs(15);
    let mut final_state = None;
    while Instant::now() < dl {
        let s = state_name(&dir);
        if s == "HALTED" {
            final_state = Some(s);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(final_state.as_deref(), Some("HALTED"));

    op.shutdown();
    let _ = halt_conn; // drops -> closes
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------
// T-008: single-controller enforcement
// ---------------------------------------------------------------------------

#[test]
fn second_controller_on_same_project_is_refused() {
    let dir = temp_project("dual-controller");
    let ctl = spawn_controller(&dir);

    // A second prepare against the same project must fail: the recorded
    // controller is live (its port answers a dial).
    let msg = match Controller::prepare(&dir) {
        Ok(_) => panic!("second controller on the same project must be refused"),
        Err(e) => format!("{e}"),
    };
    assert!(
        msg.contains("already running"),
        "second controller must be refused, got: {msg}"
    );

    let op = Operator::new(&dir);
    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------
// T-011 / T-014: stop cancels an uncommitted pending switch
// ---------------------------------------------------------------------------

#[test]
fn stop_cancels_uncommitted_pending_switch() {
    let dir = temp_project("stop-switch");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let mut caps = all_caps();
    caps.model_list = false; // skip the availability pre-check
    let client = SimClient::connect(&dir, caps, SimBehavior::default());
    op.ok("ctl.start", json!({}));
    let _ = client.wait_for_directive("client.continue", Duration::from_secs(10));

    // Queue a switch mid-turn, then request a graceful stop.
    op.ok("ctl.switch", json!({"alias": "Qwen4_Q4"}));
    let res = op.ok("ctl.stop", json!({}));
    assert_eq!(res["state"], "STOPPING");

    // The uncommitted switch was cancelled by the stop itself (check now:
    // once the stop settles, the controller exits and connections close).
    let status = op.ok("ctl.status", json!({}));
    assert!(
        status["pending_switch"].is_null(),
        "stop must cancel the switch"
    );

    // The boundary must not commit the (now cancelled) switch.
    client.execution_started();
    client.execution_succeeded();
    client.idle();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        client.directive_count("client.selectModel"),
        0,
        "switch must not commit after stop"
    );
    assert!(wait_for_state(&dir, "INACTIVE", Duration::from_secs(10)));

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------
// T-013: models reporting with live availability
// ---------------------------------------------------------------------------

#[test]
fn models_command_reports_registry_and_live_availability() {
    let dir = temp_project("models-cmd");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let client = SimClient::connect(&dir, all_caps(), SimBehavior::default());

    let res = op.ok("ctl.models", json!({}));
    assert_eq!(res["availability_checked"], true, "live check must run");
    let models = res["models"].as_array().unwrap();
    assert!(!models.is_empty(), "registry must be seeded");

    // ModelInfo flattens its ModelRef: model_id is top-level.
    // The simulated client reports only ai-box/Qwen4-35B-A3B.
    let q4 = models
        .iter()
        .find(|m| m["model_id"] == json!("Qwen4-35B-A3B"))
        .expect("Qwen4-35B-A3B in registry");
    assert_eq!(q4["available"], true, "reported by client => available");
    let q8 = models
        .iter()
        .find(|m| m["model_id"] == json!("Qwen4-35B-A3B-UD-Q8_K_XL"))
        .expect("Qwen4_Q8 entry in registry");
    assert_eq!(q8["available"], false, "not reported by client");

    // The directive actually reached the client.
    assert!(client.directive_count("client.listModels") >= 1);

    op.shutdown();
    let _ = ctl.join();
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------
// T-017: restart reconciliation of unfinished states
// ---------------------------------------------------------------------------

/// Shut the controller down, rewrite `state.json` through `forge` (as if the
/// process had died in that state), and start a fresh controller.
fn forge_and_restart(
    dir: &Path,
    ctl: std::thread::JoinHandle<()>,
    op: Operator,
    forge: impl FnOnce(&mut Value),
) -> (std::thread::JoinHandle<()>, Operator) {
    op.shutdown();
    assert!(wait_for_controller_exit(dir, Duration::from_secs(10)));
    let _ = ctl.join();
    let path = dir.join(".cae/state.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    forge(&mut v);
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    let ctl2 = spawn_controller(dir);
    let op2 = Operator::new(dir);
    (ctl2, op2)
}

#[test]
fn restart_reconciles_halting_to_halted() {
    let dir = temp_project("reconcile-halting");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let (ctl2, op2) = forge_and_restart(&dir, ctl, op, |v| {
        v["state"] = json!("HALTING");
        v["halt_requested"] = json!(true);
    });

    assert!(wait_for_state(&dir, "HALTED", Duration::from_secs(5)));
    let st = read_state(&dir);
    let note = st["halt_result"]["note"].as_str().unwrap_or("");
    assert!(
        note.contains("unconfirmed"),
        "halt result must be honest about the lost cancellation: {note}"
    );

    op2.shutdown();
    let _ = ctl2.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn restart_reconciles_stopping_to_inactive() {
    let dir = temp_project("reconcile-stopping");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let (ctl2, op2) = forge_and_restart(&dir, ctl, op, |v| {
        v["state"] = json!("STOPPING");
        v["stop_requested"] = json!(true);
    });

    assert!(wait_for_state(&dir, "INACTIVE", Duration::from_secs(5)));
    let st = read_state(&dir);
    assert_eq!(st["stop_requested"], false, "settled stop must be cleared");

    op2.shutdown();
    let _ = ctl2.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn restart_reconciles_switching_to_blocked() {
    let dir = temp_project("reconcile-switching");
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    let (ctl2, op2) = forge_and_restart(&dir, ctl, op, |v| {
        v["state"] = json!("SWITCHING");
        // PendingSwitch flattens its ModelRef target on the wire.
        v["pending_switch"] = json!({
            "provider_id": "ai-box",
            "model_id": "Qwen4-35B-A3B",
            "alias": "Qwen4_Q4",
            "requested_at": "2026-12-10T00:00:00Z",
            "committed": true,
        });
    });

    // An unconfirmed switch must never silently resume execution.
    assert!(wait_for_state(&dir, "BLOCKED", Duration::from_secs(5)));
    let st = read_state(&dir);
    assert!(st["pending_switch"].is_null());
    let reason = st["state_reason"].as_str().unwrap_or("");
    assert!(reason.contains("unconfirmed"), "{reason}");

    op2.shutdown();
    let _ = ctl2.join();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn resumed_start_survives_startup_grace() {
    let dir = temp_project("grace-resume");
    // First run: start, then shut down. The run was authorized, so the
    // persisted state stays RUNNING; only the controller process exits.
    let ctl = spawn_controller(&dir);
    let op = Operator::new(&dir);
    op.ok("ctl.start", json!({}));
    op.shutdown();
    assert!(wait_for_controller_exit(&dir, Duration::from_secs(10)));
    let _ = ctl.join();
    assert_eq!(
        state_name(&dir),
        "RUNNING",
        "shutdown must not settle the run"
    );

    // Restart with a very short startup grace. A `ctl.start` against the
    // resumed (already RUNNING) run must mark the run as started — otherwise
    // the controller exits on the grace despite the authorized run.
    let mut controller = Controller::prepare(&dir).expect("prepare resumed controller");
    controller.set_startup_grace(Duration::from_secs(1));
    let ctl2 = std::thread::spawn(move || controller.run().expect("resumed controller run"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !dir.join(".cae/controller.json").exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        dir.join(".cae/controller.json").exists(),
        "resumed controller ready"
    );

    let op2 = Operator::new(&dir);
    let res = op2.ok("ctl.start", json!({}));
    assert_eq!(res["state"], "RUNNING");
    assert!(
        res["detail"].as_str().unwrap_or("").contains("already"),
        "resumed run reports already-running: {res}"
    );

    // Outlive the (short) grace: the controller must still be serving.
    std::thread::sleep(Duration::from_millis(2500));
    op2.ok("ctl.ping", json!({}));

    op2.shutdown();
    let _ = ctl2.join();
    std::fs::remove_dir_all(&dir).ok();
}
