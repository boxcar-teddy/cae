//! The CAE controller: authoritative runtime, command processing and the
//! decision loop that drives autonomous execution.
//!
//! Architecture (see PROGRESS.md decisions D1–D4):
//!
//! - One decision loop (this thread) processes everything: accepted
//!   connections, client events, client reports, directive responses and
//!   operator commands. There is no shared mutable state beyond the loop.
//! - Per-connection reader threads (gateway) feed one shared inbox channel.
//! - The controller owns `.cae/state.json`; clients and the AI never write it.
//! - Directive responses are correlated by (connection, request id);
//!   synchronous commands (halt cancellation, availability checks) use a
//!   bounded nested wait that keeps processing the inbox, so a HALT arriving
//!   during a wait is still handled immediately.
//! - The controller exits (after flushing state and releasing
//!   `controller.json`) once a stop/halt/completion has settled the state at
//!   INACTIVE, HALTED or COMPLETED, or on explicit `ctl.shutdown`, or if no
//!   start command arrives within the startup grace period.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::{json, Value};

use cae_protocol::commands::CaeCommand;
use cae_protocol::messages::{
    self as m, Blocker, ClientEvent, ClientInfo, ClientReport, ModelRef, PendingSwitch,
};
use cae_protocol::rpc::{
    RpcError, INVALID_PARAMS, METHOD_NOT_FOUND, MODEL_NOT_FOUND, PROTOCOL_MISMATCH, STATE_CONFLICT,
    UNAUTHORIZED,
};
use cae_protocol::PROTOCOL_VERSION;

use crate::config::{self, Config};
use crate::engine::{self, Decision, EngineContext};
use crate::gateway::{self, Connection, InboxMsg, Incoming, Listener};
use crate::models::{self, ModelRegistry};
use crate::prompt::build_continuation_prompt;
use crate::state::{self, ExecutionState};
use crate::store::{self, now_rfc3339, ControllerInfo, Handover, RuntimeState, Store, StoreError};
use crate::tasks::{self, TaskList};

/// How long a freshly spawned controller waits for a start command before
/// exiting (nothing should run unattended indefinitely).
const STARTUP_GRACE: Duration = Duration::from_secs(300);

/// A registered client connection.
#[derive(Clone)]
struct ClientSession {
    conn_id: u64,
    info: ClientInfo,
}

/// What a connection is used for.
#[derive(Debug, Clone, PartialEq)]
enum ConnRole {
    /// Connected, not yet identified.
    Unknown,
    /// Operator (CLI) connection; `authed` after a successful `ctl.auth`.
    Operator { authed: bool },
    /// Client plugin connection (registered).
    Client,
}

/// A directive awaiting its response.
struct PendingDirective {
    kind: DirectiveKind,
    sent_at: Instant,
    task: Option<String>,
    attempt: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectiveKind {
    Continue,
    Cancel,
    SelectModel,
    ListModels,
}

type DirectiveKey = (u64, u64);

/// The controller.
pub struct Controller {
    project_dir: PathBuf,
    store: Store,
    config: Config,
    registry: ModelRegistry,
    state: RuntimeState,
    dirty: bool,

    listener: Listener,
    inbox_rx: Receiver<InboxMsg>,
    token: String,

    connections: HashMap<u64, Arc<Connection>>,
    roles: HashMap<u64, ConnRole>,
    clients: HashMap<u64, ClientSession>,
    active_client_conn: Option<u64>,

    pending: HashMap<DirectiveKey, PendingDirective>,
    directive_results: HashMap<DirectiveKey, Result<Value, String>>,

    run_started: Option<Instant>,
    run_ever_started: bool,
    /// When a `client.continue` directive was accepted by the client. The
    /// turn has not necessarily started yet; a watchdog in `tick_timeouts`
    /// fails the turn if no `execution.started` arrives in time.
    continuation_accepted_at: Option<Instant>,
    /// True once a stop/halt/completion has settled the state; combined with
    /// a settled state this ends the controller process.
    settle_exit: bool,
    controller_started: Instant,
    /// Startup grace: without a start command the controller exits after this
    /// (spec: never run unattended). Overridable in tests via
    /// [`Controller::set_startup_grace`].
    startup_grace: Duration,
    resume_after_switch: bool,
    shutdown: bool,
    exit_reason: Option<String>,

    next_blocker_id: AtomicU64,
}

impl Controller {
    /// Prepare a controller for a project: load (or initialize) runtime
    /// state, bind the listener, write `controller.json`.
    ///
    /// Refuses to start when another live controller owns the project
    /// (detected by dialing the recorded port).
    pub fn prepare(project_dir: &Path) -> Result<Self> {
        let store = Store::open(project_dir);
        store.ensure_layout()?;

        // Single-controller enforcement.
        if let Some(info) = store.read_controller_info() {
            if info.port > 0 {
                let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
                if gateway::dial(addr).is_ok() {
                    anyhow::bail!(
                        "another CAE controller is already running for this project (port {})",
                        info.port
                    );
                }
                // Stale: previous controller died without cleanup.
                store.clear_controller_info();
            }
        }

        let config = config::load_config_or_default(&store)?;
        let registry = models::load_registry_or_seed(&store)?;

        // Load or recover state.
        let token = generate_token();
        let controller = ControllerInfo {
            pid: std::process::id(),
            port: 0, // filled after bind
            token: token.clone(),
            started_at: now_rfc3339(),
            controller_version: crate::VERSION.to_string(),
        };
        let mut state = match store.load_state() {
            Ok(s) => s,
            Err(StoreError::Io { .. }) if !store.state_path().exists() => {
                // No state file yet (fresh layout): initialize INACTIVE.
                RuntimeState::new_inactive(controller.clone())
            }
            Err(StoreError::Corrupted { path, detail }) => {
                let recovered = store
                    .recover_state(controller.clone())
                    .context("recovering corrupted state")?;
                store.append_event(
                    "recovery",
                    &format!(
                        "corrupted state.json recovered ({}); started fresh INACTIVE (backup: {})",
                        detail,
                        path.display()
                    ),
                    None,
                )?;
                recovered
            }
            Err(e) => return Err(e.into()),
        };
        // A controller that starts fresh must not inherit stale in-flight flags.
        state.busy = false;
        state.continuation_in_flight = false;
        state.pending_approvals = 0;

        // Reconcile states the previous controller could not have finished
        // (spec: restart recovery). Whatever was mid-flight died with the old
        // controller, so it is definitively not in progress anymore.
        let mut reconciled: Option<String> = None;
        match state.state {
            ExecutionState::Halting => {
                // The cancellation process is gone: the halt settles as
                // HALTED with an explicitly unconfirmed cancellation.
                let now = now_rfc3339();
                state.halt_result = Some(store::HaltResultRecord {
                    interrupted: None,
                    active_operations: vec![],
                    note: Some(
                        "controller restarted while halting; cancellation unconfirmed".into(),
                    ),
                    at: now.clone(),
                });
                state.state = ExecutionState::Halted;
                state.state_reason =
                    "halt completed with unconfirmed cancellation (controller restart)".into();
                state.state_since = now.clone();
                state.last_state_update = now.clone();
                state.halted_at = Some(now);
                reconciled = Some("HALTING reconciled to HALTED (cancellation unconfirmed)".into());
            }
            ExecutionState::Stopping => {
                // No turn is in flight anymore (busy was cleared above): the
                // graceful stop settles.
                let now = now_rfc3339();
                state.state = ExecutionState::Inactive;
                state.state_reason = "graceful stop completed across controller restart".into();
                state.state_since = now.clone();
                state.last_state_update = now.clone();
                state.stop_requested = false;
                reconciled = Some("STOPPING reconciled to INACTIVE".into());
            }
            ExecutionState::Switching => {
                // The switch was never confirmed by the client, and activation
                // only happens on confirmation — the controller cannot verify
                // which model is actually active. Never silently resume on an
                // unverified model: block for explicit operator review.
                let now = now_rfc3339();
                state.state = ExecutionState::Blocked;
                state.state_reason =
                    "model switch unconfirmed across controller restart; verify models, then \
                     start explicitly"
                        .into();
                state.state_since = now.clone();
                state.last_state_update = now.clone();
                state.pending_switch = None;
                reconciled = Some("SWITCHING reconciled to BLOCKED (switch unconfirmed)".into());
            }
            _ => {}
        }
        if let Some(note) = &reconciled {
            store.append_event("recovery", note, None)?;
        }

        // Bind the listener (ephemeral port by default).
        let (inbox_tx, inbox_rx) = mpsc::channel();
        let listener = Listener::bind(&config.controller.bind, config.controller.port, inbox_tx)?;
        let addr = listener.local_addr()?;

        let mut controller_info = controller;
        controller_info.port = addr.port();
        state.controller = controller_info.clone();
        store.write_controller_info(&controller_info)?;
        store.append_event(
            "controller",
            &format!(
                "controller started (pid {}, port {}, state {})",
                controller_info.pid,
                addr.port(),
                state.state
            ),
            None,
        )?;

        Ok(Self {
            project_dir: project_dir.to_path_buf(),
            store,
            config,
            registry,
            state,
            dirty: true,
            listener,
            inbox_rx,
            token,
            connections: HashMap::new(),
            roles: HashMap::new(),
            clients: HashMap::new(),
            active_client_conn: None,
            pending: HashMap::new(),
            directive_results: HashMap::new(),
            run_started: None,
            run_ever_started: false,
            continuation_accepted_at: None,
            settle_exit: false,
            controller_started: Instant::now(),
            startup_grace: STARTUP_GRACE,
            resume_after_switch: false,
            shutdown: false,
            exit_reason: None,
            next_blocker_id: AtomicU64::new(0),
        })
    }

    /// The bound address.
    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// The auth token (in-process CLI use and tests).
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Current state snapshot (tests / diagnostics).
    pub fn state(&self) -> &RuntimeState {
        &self.state
    }

    // -- main loop ----------------------------------------------------------

    /// Run the decision loop until exit conditions are met.
    pub fn run(&mut self) -> Result<()> {
        loop {
            // 1. Accept new connections.
            while let Some(res) = self.listener.try_accept() {
                match res {
                    Ok(conn) => {
                        let id = conn.id();
                        let conn = Arc::new(conn);
                        self.connections.insert(id, Arc::clone(&conn));
                        self.roles.insert(id, ConnRole::Unknown);
                        self.log_event("connection", &format!("connection {id} opened"), None);
                    }
                    Err(e) => self.log_event("error", &format!("accept failed: {e}"), None),
                }
            }

            // 2. Process one inbox message (blocking up to one tick).
            let tick = Duration::from_millis(self.config.limits.tick_ms.max(10));
            match self.inbox_rx.recv_timeout(tick) {
                Ok(msg) => {
                    if let Err(e) = self.handle_inbox(msg) {
                        self.log_event("error", &format!("message handling failed: {e}"), None);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }

            // 3. Drain any further pending messages.
            while let Ok(msg) = self.inbox_rx.try_recv() {
                if let Err(e) = self.handle_inbox(msg) {
                    self.log_event("error", &format!("message handling failed: {e}"), None);
                }
            }

            // 4. Time-based checks.
            self.tick_timeouts();

            // 5. Persist when dirty.
            self.flush_state();

            // 6. Exit conditions.
            if self.should_exit() {
                break;
            }
        }
        self.finalize()
    }

    fn should_exit(&self) -> bool {
        if self.shutdown {
            return true;
        }
        let settled = matches!(
            self.state.state,
            ExecutionState::Inactive | ExecutionState::Halted | ExecutionState::Completed
        );
        if self.settle_exit && settled {
            return true;
        }
        // Never run unattended without being started.
        !self.run_ever_started && self.controller_started.elapsed() > self.startup_grace
    }

    /// Override the startup grace period. Test hook: the production value is
    /// [`STARTUP_GRACE`]; tests shorten it to verify grace behavior quickly.
    pub fn set_startup_grace(&mut self, grace: Duration) {
        self.startup_grace = grace;
    }

    /// Flush state, release controller.json, close connections, log exit.
    fn finalize(&mut self) -> Result<()> {
        let reason = self.exit_reason.clone().unwrap_or_else(|| {
            if self.shutdown {
                "shutdown requested".to_string()
            } else if !self.run_ever_started {
                "startup grace expired without a start command".to_string()
            } else {
                format!("state settled at {}", self.state.state)
            }
        });
        self.store.save_state(&self.state)?;
        self.store
            .append_event("controller", &format!("controller exiting: {reason}"), None)?;
        self.store.clear_controller_info();
        self.clients.clear();
        self.roles.clear();
        self.connections.clear(); // dropping connections closes sockets
        self.pending.clear();
        Ok(())
    }

    // -- inbox handling -------------------------------------------------------

    fn handle_inbox(&mut self, msg: InboxMsg) -> Result<()> {
        match msg.msg {
            Incoming::Disconnected(reason) => {
                self.on_disconnected(msg.conn_id, reason);
                Ok(())
            }
            Incoming::Request { id, method, params } => {
                self.on_request(msg.conn_id, id, &method, params)
            }
            Incoming::Notification { method, params } => {
                self.on_notification(msg.conn_id, &method, params)
            }
            Incoming::Response(rid, result) => {
                self.on_response(msg.conn_id, rid, result);
                Ok(())
            }
        }
    }

    fn on_disconnected(&mut self, conn_id: u64, reason: Option<String>) {
        self.roles.remove(&conn_id);
        self.connections.remove(&conn_id);
        if let Some(session) = self.clients.remove(&conn_id) {
            let detail = reason.unwrap_or_else(|| "peer closed".to_string());
            self.log_event(
                "client",
                &format!(
                    "client disconnected ({}): {detail}",
                    session.info.instance_id
                ),
                None,
            );
            if self.active_client_conn == Some(conn_id) {
                self.active_client_conn = None;
                self.state.client = None;
                self.state.busy = false;
                self.state.continuation_in_flight = false;
                self.continuation_accepted_at = None;
                self.state.pending_approvals = 0;
                // A stop in progress cannot complete without a client; settle
                // it rather than hang in STOPPING.
                if self.state.state == ExecutionState::Stopping {
                    self.settle_exit = true;
                    self.transition(ExecutionState::Inactive, "client disconnected during stop");
                }
                self.dirty = true;
            }
        }
    }

    fn on_request(&mut self, conn_id: u64, id: u64, method: &str, params: Value) -> Result<()> {
        // Client registration authenticates; allowed on any connection.
        if method == "client.register" {
            return self.handle_register(conn_id, id, params);
        }
        if method == "ctl.auth" {
            return self.handle_auth(conn_id, id, params);
        }

        let role = self
            .roles
            .get(&conn_id)
            .cloned()
            .unwrap_or(ConnRole::Unknown);

        // Client connections may send event/report requests leniently.
        if role == ConnRole::Client {
            match method {
                "client.event" => {
                    self.handle_client_event(conn_id, params)?;
                    return self.respond_ok(conn_id, id, json!({}));
                }
                "client.report" => {
                    self.handle_client_report(conn_id, params)?;
                    return self.respond_ok(conn_id, id, json!({}));
                }
                _ => {
                    return self.respond_err(
                        conn_id,
                        id,
                        METHOD_NOT_FOUND,
                        "client connections may not issue ctl.* commands",
                    )
                }
            }
        }

        match &role {
            ConnRole::Operator { authed: true } => {}
            ConnRole::Operator { authed: false } => {
                return self.respond_err(conn_id, id, UNAUTHORIZED, "authenticate first (ctl.auth)")
            }
            ConnRole::Unknown => {
                return self.respond_err(conn_id, id, UNAUTHORIZED, "unidentified connection")
            }
            ConnRole::Client => unreachable!("handled above"),
        }

        match method {
            "ctl.start" => self.cmd_start(conn_id, id, params),
            "ctl.stop" => self.cmd_stop(conn_id, id),
            "ctl.halt" => self.cmd_halt(conn_id, id),
            "ctl.status" => self.cmd_status(conn_id, id),
            "ctl.models" => self.cmd_models(conn_id, id),
            "ctl.switch" => self.cmd_switch(conn_id, id, params),
            "ctl.cancel_switch" => self.cmd_cancel_switch(conn_id, id),
            "ctl.clients" => self.cmd_clients(conn_id, id),
            "ctl.logs" => self.cmd_logs(conn_id, id, params),
            "ctl.doctor" => self.cmd_doctor(conn_id, id),
            "ctl.shutdown" => self.cmd_shutdown(conn_id, id),
            "ctl.ping" => self.respond_ok(
                conn_id,
                id,
                json!({"pong": true, "controller_version": crate::VERSION}),
            ),
            _ => self.respond_err(
                conn_id,
                id,
                METHOD_NOT_FOUND,
                &format!("unknown method {method}"),
            ),
        }
    }

    fn on_notification(&mut self, conn_id: u64, method: &str, params: Value) -> Result<()> {
        match method {
            "client.event" => self.handle_client_event(conn_id, params),
            "client.report" => self.handle_client_report(conn_id, params),
            "__parse_error" => {
                self.log_event("error", &format!("unparseable message: {params}"), None);
                Ok(())
            }
            _ => Ok(()), // ignore unknown notifications
        }
    }

    fn on_response(&mut self, conn_id: u64, rid: u64, result: Result<Value, RpcError>) {
        let key = (conn_id, rid);
        let Some(directive) = self.pending.get(&key) else {
            return; // stale or unknown response
        };
        let kind = directive.kind;
        let task = directive.task.clone();
        let attempt = directive.attempt;
        self.pending.remove(&key);

        match kind {
            // Buffered for a synchronous waiter (cmd_halt / cmd_models /
            // cmd_doctor / cmd_switch).
            DirectiveKind::ListModels | DirectiveKind::Cancel => {
                let mapped = result.map_err(|e| format!("RPC error {}: {}", e.code, e.message));
                self.directive_results.insert(key, mapped);
            }
            DirectiveKind::Continue => match result {
                Ok(v) => {
                    let parsed: m::ContinueResult =
                        serde_json::from_value(v).unwrap_or(m::ContinueResult {
                            accepted: false,
                            detail: Some("unparseable response".into()),
                        });
                    if parsed.accepted {
                        // Accepted: the client will start a turn, but it has
                        // not started yet. Keep continuation_in_flight set so
                        // duplicate idle events cannot re-dispatch; the turn's
                        // execution.started clears it. A watchdog fails the
                        // turn if no start arrives (see tick_timeouts).
                        self.continuation_accepted_at = Some(Instant::now());
                        self.log_event(
                            "execution",
                            &format!(
                                "continuation accepted (task {}, attempt {attempt})",
                                task.as_deref().unwrap_or("-")
                            ),
                            None,
                        );
                    } else {
                        // Rejected: the turn never ran, so clear the in-flight
                        // flag and count it like a failed turn so repeated
                        // rejections block.
                        self.state.continuation_in_flight = false;
                        self.continuation_accepted_at = None;
                        self.log_event(
                            "error",
                            &format!(
                                "continuation rejected: {}",
                                parsed.detail.unwrap_or_else(|| "no detail".into())
                            ),
                            None,
                        );
                        self.state.failure_count = self.state.failure_count.saturating_add(1);
                    }
                    self.dirty = true;
                }
                Err(e) => {
                    self.state.continuation_in_flight = false;
                    self.continuation_accepted_at = None;
                    self.state.failure_count = self.state.failure_count.saturating_add(1);
                    self.log_event(
                        "error",
                        &format!("continuation directive failed: {}", e.message),
                        None,
                    );
                    self.dirty = true;
                }
            },
            DirectiveKind::SelectModel => match result {
                Ok(v) => {
                    let parsed: m::SelectModelResult =
                        serde_json::from_value(v).unwrap_or(m::SelectModelResult {
                            activated: false,
                            detail: Some("unparseable response".into()),
                        });
                    if parsed.activated {
                        let target = self
                            .state
                            .pending_switch
                            .as_ref()
                            .map(|p| p.target.clone())
                            .unwrap_or_else(|| ModelRef::new("", ""));
                        engine::on_model_selected(
                            &mut self.state,
                            &target.provider_id,
                            &target.model_id,
                            &now_rfc3339(),
                        );
                        self.log_event(
                            "model",
                            &format!(
                                "model switch confirmed: {} ({})",
                                target.model_id,
                                target.alias.as_deref().unwrap_or("-")
                            ),
                            None,
                        );
                        self.resume_after_switch = true;
                        // If the session is idle now, continue immediately;
                        // otherwise the next idle event resumes with the
                        // handover-aware prompt.
                        if !self.state.busy && self.state.state == ExecutionState::Running {
                            self.evaluate_idle();
                        }
                    } else {
                        let detail = parsed.detail.unwrap_or_else(|| "client refused".into());
                        self.state.pending_switch = None;
                        self.log_event("error", &format!("model switch failed: {detail}"), None);
                        self.transition(
                            ExecutionState::Blocked,
                            &format!("model switch failed: {detail}"),
                        );
                        self.push_blocker("model_switch", &detail, None);
                    }
                    self.dirty = true;
                }
                Err(e) => {
                    let detail = format!("switch directive failed: {}", e.message);
                    self.state.pending_switch = None;
                    self.log_event("error", &detail, None);
                    self.transition(ExecutionState::Blocked, &detail);
                    self.push_blocker("model_switch", &detail, None);
                    self.dirty = true;
                }
            },
        }
    }

    // -- client registration ---------------------------------------------------

    fn handle_register(&mut self, conn_id: u64, req_id: u64, params: Value) -> Result<()> {
        let parsed: m::RegisterParams = match serde_json::from_value(params) {
            Ok(p) => p,
            Err(e) => {
                return self.respond_err(
                    conn_id,
                    req_id,
                    INVALID_PARAMS,
                    &format!("bad register params: {e}"),
                )
            }
        };
        if parsed.token != self.token {
            self.log_event(
                "security",
                &format!("register rejected: bad token from {}", parsed.client_id),
                None,
            );
            return self.respond_err(conn_id, req_id, UNAUTHORIZED, "invalid token");
        }
        if parsed.protocol_version != PROTOCOL_VERSION {
            return self.respond_err(
                conn_id,
                req_id,
                PROTOCOL_MISMATCH,
                &format!(
                    "protocol version mismatch: client {}, controller {}",
                    parsed.protocol_version, PROTOCOL_VERSION
                ),
            );
        }

        let mut notes = Vec::new();
        let caps = &parsed.capabilities;
        if !caps.continuation {
            notes.push("automatic continuation unavailable (client capability missing)".into());
        }
        if !caps.cancellation {
            notes.push(
                "client-side cancellation unavailable; HALT cannot interrupt active execution"
                    .into(),
            );
        }
        if !caps.model_switch {
            notes.push("model switching unavailable (client capability missing)".into());
        }
        if !caps.model_list {
            notes.push("model availability cannot be verified (client capability missing)".into());
        }
        if !caps.approval_state {
            notes.push(
                "pending-approval detection unavailable; approvals will not block continuation"
                    .into(),
            );
        }

        let info = ClientInfo {
            client_id: parsed.client_id.clone(),
            client_version: parsed.client_version.clone(),
            plugin_version: parsed.plugin_version.clone(),
            instance_id: parsed.instance_id.clone(),
            session_id: parsed.session_id.clone(),
            session_title: parsed.session_title.clone(),
            project_dir: parsed.project_dir.clone(),
            connected_at: now_rfc3339(),
            capabilities: caps.clone(),
        };

        // Replace any previously active client (latest registration wins).
        if let Some(prev_conn) = self.active_client_conn {
            if prev_conn != conn_id {
                self.clients.remove(&prev_conn);
                self.log_event(
                    "client",
                    "previous client connection replaced by newer registration",
                    None,
                );
            }
        }
        self.roles.insert(conn_id, ConnRole::Client);
        self.clients.insert(
            conn_id,
            ClientSession {
                conn_id,
                info: info.clone(),
            },
        );
        self.active_client_conn = Some(conn_id);

        // A fresh registration resets turn tracking; the client reports its
        // actual state (idle or started) immediately afterwards.
        self.state.busy = false;
        self.state.continuation_in_flight = false;
        self.state.pending_approvals = 0;
        self.state.client = Some(info.clone());
        self.state.last_client = Some(info.clone());
        self.log_event(
            "client",
            &format!(
                "client registered: {} v{} session {:?}",
                info.client_id,
                info.plugin_version.as_deref().unwrap_or("?"),
                info.session_id
            ),
            None,
        );
        self.dirty = true;

        let result = m::RegisterResult {
            accepted: true,
            controller_version: crate::VERSION.to_string(),
            protocol_version: PROTOCOL_VERSION,
            session_id: parsed.session_id.clone(),
            notes,
        };
        self.respond_ok(conn_id, req_id, serde_json::to_value(result)?)?;

        // Kick: if a run is active, evaluate immediately (the client may also
        // send an idle event right after; the in-flight guard dedupes).
        if self.state.state == ExecutionState::Running {
            self.evaluate_idle();
        }
        Ok(())
    }

    fn handle_auth(&mut self, conn_id: u64, req_id: u64, params: Value) -> Result<()> {
        #[derive(serde::Deserialize)]
        struct AuthParams {
            token: String,
        }
        let parsed: AuthParams = match serde_json::from_value(params) {
            Ok(p) => p,
            Err(e) => {
                return self.respond_err(
                    conn_id,
                    req_id,
                    INVALID_PARAMS,
                    &format!("bad auth params: {e}"),
                )
            }
        };
        if parsed.token != self.token {
            return self.respond_err(conn_id, req_id, UNAUTHORIZED, "invalid token");
        }
        self.roles
            .insert(conn_id, ConnRole::Operator { authed: true });
        self.respond_ok(
            conn_id,
            req_id,
            json!({
                "authorized": true,
                "controller_version": crate::VERSION,
                "protocol_version": PROTOCOL_VERSION,
            }),
        )
    }

    /// The registered client session for the active connection, if any.
    fn active_client(&self) -> Option<&ClientSession> {
        let conn_id = self.active_client_conn?;
        self.clients.get(&conn_id)
    }

    fn active_client_info(&self) -> Option<ClientInfo> {
        self.active_client().map(|s| s.info.clone())
    }

    // -- client events ----------------------------------------------------------

    fn handle_client_event(&mut self, conn_id: u64, params: Value) -> Result<()> {
        let Some(session) = self.clients.get(&conn_id) else {
            return Ok(()); // unregistered connection
        };
        #[derive(serde::Deserialize)]
        struct EventWire {
            instance_id: String,
            session_id: String,
            #[serde(flatten)]
            event: ClientEvent,
        }
        let wire: EventWire = match serde_json::from_value(params) {
            Ok(w) => w,
            Err(e) => {
                self.log_event("error", &format!("bad event payload: {e}"), None);
                return Ok(());
            }
        };
        // Ignore events from stale instances or mismatched sessions.
        if wire.instance_id != session.info.instance_id {
            return Ok(());
        }
        if let Some(expected) = &session.info.session_id {
            if wire.session_id != *expected {
                return Ok(());
            }
        }

        self.state.last_activity_at = Some(now_rfc3339());
        self.dirty = true;

        match wire.event {
            ClientEvent::SessionIdle => {
                self.evaluate_idle();
            }
            ClientEvent::ExecutionStarted => {
                engine::on_execution_started(&mut self.state);
                self.continuation_accepted_at = None;
                self.log_event("execution", "execution turn started", None);
                self.dirty = true;
            }
            ClientEvent::ExecutionSucceeded => {
                engine::on_execution_finished(&mut self.state, true, false);
                self.log_event("execution", "execution turn succeeded", None);
                self.dirty = true;
                // Turn end is a primary evaluation trigger (T-034 finding:
                // OpenCode 2.4.6 server mode does not emit session.idle in
                // the headless flow, so waiting only for SessionIdle stalls
                // the run after the first turn). on_idle is idempotent: the
                // busy/in-flight/state guards make a later session_idle a
                // no-op if one does arrive.
                self.evaluate_idle();
            }
            ClientEvent::ExecutionFailed { error } => {
                let detail = error.unwrap_or_else(|| "no detail".to_string());
                self.log_event(
                    "execution",
                    &format!("execution turn failed: {detail}"),
                    None,
                );
                engine::on_execution_finished(&mut self.state, false, false);
                self.dirty = true;
                // Evaluate at turn end as above (failure_count was just
                // updated, so the stall/failure limits see current values).
                self.evaluate_idle();
            }
            ClientEvent::ExecutionInterrupted => {
                let user_initiated = engine::interrupt_is_user(&self.state);
                engine::on_execution_finished(&mut self.state, false, user_initiated);
                if user_initiated {
                    self.log_event(
                        "execution",
                        "execution interrupted in client (user taking control); stopping dispatch",
                        None,
                    );
                    self.settle_exit = true;
                    self.transition(
                        ExecutionState::Stopping,
                        "user interrupted execution in client",
                    );
                } else {
                    self.log_event(
                        "execution",
                        "execution interrupted (CAE halt in progress)",
                        None,
                    );
                }
                self.dirty = true;
                // Settle/dispatch decision at turn end: a user interruption
                // moves to STOPPING and must settle to INACTIVE now (the
                // turn is over); a CAE-halt interruption is a no-op here
                // (halt_requested short-circuits on_idle; finalize_halt runs
                // from the cancel response).
                self.evaluate_idle();
            }
            ClientEvent::PermissionAsked { pending } => {
                engine::on_approvals(&mut self.state, pending);
                self.log_event("approval", &format!("pending approvals: {pending}"), None);
                self.dirty = true;
            }
            ClientEvent::PermissionResolved { pending } => {
                engine::on_approvals(&mut self.state, pending);
                self.dirty = true;
            }
            ClientEvent::ModelSelected {
                provider_id,
                model_id,
            } => {
                let outcome = engine::on_model_selected(
                    &mut self.state,
                    &provider_id,
                    &model_id,
                    &now_rfc3339(),
                );
                match outcome {
                    engine::ModelSelectedOutcome::SwitchConfirmed { to_inactive } => {
                        self.resume_after_switch = true;
                        if to_inactive {
                            self.log_event(
                                "model",
                                "switch confirmed but stop requested; settling to INACTIVE",
                                None,
                            );
                            self.settle_exit = true;
                        } else if !self.state.busy {
                            self.evaluate_idle();
                        }
                    }
                    engine::ModelSelectedOutcome::ActiveModelUpdated => {
                        self.log_event(
                            "model",
                            &format!("active model changed in client: {provider_id}/{model_id}"),
                            None,
                        );
                    }
                    engine::ModelSelectedOutcome::Ignored => {}
                }
                self.dirty = true;
            }
            ClientEvent::SessionActivity => {
                // Turn-level activity: recorded via last_activity_at, but
                // task-level stall counters only reset on task progress.
            }
        }
        Ok(())
    }

    fn handle_client_report(&mut self, conn_id: u64, params: Value) -> Result<()> {
        let Some(session) = self.clients.get(&conn_id) else {
            return Ok(());
        };
        #[derive(serde::Deserialize)]
        struct ReportWire {
            instance_id: String,
            session_id: String,
            #[serde(flatten)]
            report: ClientReport,
        }
        let wire: ReportWire = match serde_json::from_value(params) {
            Ok(w) => w,
            Err(e) => {
                self.log_event("error", &format!("bad report payload: {e}"), None);
                return Ok(());
            }
        };
        if wire.instance_id != session.info.instance_id {
            return Ok(());
        }
        if let Some(expected) = &session.info.session_id {
            if wire.session_id != *expected {
                return Ok(());
            }
        }
        let notes = engine::on_task_report(&mut self.state, &wire.report, &now_rfc3339());
        for n in notes {
            self.log_event("task", &n, None);
        }
        self.dirty = true;
        Ok(())
    }

    // -- engine integration ------------------------------------------------------

    fn parse_tasks_fresh(&self) -> TaskList {
        let path = self.project_dir.join(&self.config.project.tasks_file);
        match std::fs::read_to_string(&path) {
            Ok(text) => tasks::parse_tasks(&text),
            Err(_) => TaskList::empty(),
        }
    }

    /// Run the idle evaluation and apply the resulting decision.
    fn evaluate_idle(&mut self) {
        let tasks = self.parse_tasks_fresh();
        let elapsed = self.run_started.map(|s| s.elapsed().as_secs());
        let client_info = self.active_client_info();
        let ctx = EngineContext {
            tasks: &tasks,
            config: &self.config,
            client: client_info.as_ref(),
            elapsed_run_secs: elapsed,
            now: now_rfc3339(),
        };
        let decision = engine::on_idle(&mut self.state, &ctx);
        self.apply_decision(decision, &tasks);
    }

    fn apply_decision(&mut self, decision: Decision, tasks: &TaskList) {
        match decision {
            Decision::None => {}
            Decision::Transition { to, reason } => {
                if matches!(to, ExecutionState::Completed) {
                    self.settle_exit = true;
                }
                self.transition(to, &reason);
            }
            Decision::DispatchContinue { task_key, attempt } => {
                self.dispatch_continue(tasks, &task_key, attempt);
            }
            Decision::CommitSwitch => {
                self.commit_switch();
            }
        }
        self.dirty = true;
    }

    fn transition(&mut self, to: ExecutionState, reason: &str) {
        let from = self.state.state;
        if let Err(e) = state::validate(from, to) {
            // Illegal transitions indicate a logic bug; log loudly and refuse
            // rather than corrupt the state machine.
            self.log_event("error", &format!("REFUSED illegal transition {e}"), None);
            return;
        }
        let now = now_rfc3339();
        self.state.state = to;
        self.state.state_reason = reason.to_string();
        self.state.state_since = now.clone();
        self.state.last_state_update = now.clone();
        if to == ExecutionState::Halted {
            self.state.halted_at = Some(now.clone());
        }
        if matches!(
            to,
            ExecutionState::Inactive | ExecutionState::Halted | ExecutionState::Completed
        ) && (self.run_ever_started || self.state.stop_requested || self.state.halt_requested)
        {
            self.settle_exit = true;
        }
        self.log_event("state", &format!("{from} -> {to}: {reason}"), None);
        self.dirty = true;
    }

    fn push_blocker(&mut self, kind: &str, reason: &str, task: Option<&str>) {
        let id = format!("blk-{}", self.next_blocker_id.fetch_add(1, Relaxed) + 1);
        self.state.blockers.push(Blocker {
            id,
            kind: kind.to_string(),
            reason: reason.to_string(),
            task: task.map(|t| t.to_string()),
            raised_at: now_rfc3339(),
        });
        self.log_event("blocker", &format!("[{kind}] {reason}"), None);
    }

    fn dispatch_continue(&mut self, tasks: &TaskList, task_key: &str, attempt: u32) {
        let Some(session) = self.active_client().cloned() else {
            self.log_event(
                "error",
                "cannot dispatch continuation: no client connected",
                None,
            );
            return;
        };
        let Some(session_id) = session.info.session_id.clone() else {
            self.log_event(
                "error",
                "cannot dispatch continuation: client has no session id",
                None,
            );
            return;
        };
        let Some(next) = tasks.tasks.iter().find(|t| engine::task_key(t) == task_key) else {
            self.log_event(
                "error",
                &format!("task {task_key} vanished before dispatch"),
                None,
            );
            return;
        };
        let remaining = tasks.total().saturating_sub(tasks.done());
        let after_switch = std::mem::take(&mut self.resume_after_switch);
        let prompt = build_continuation_prompt(
            next,
            &self.state.state_reason,
            attempt,
            self.config.limits.max_task_attempts,
            remaining,
            after_switch,
            self.state.active_model.as_ref(),
            &self.config,
        );
        let params = m::ContinueParams {
            session_id: session_id.clone(),
            prompt,
            task: Some(task_key.to_string()),
            attempt,
        };
        match self.send_directive(
            session.conn_id,
            "client.continue",
            serde_json::to_value(params).unwrap_or(Value::Null),
            DirectiveKind::Continue,
            Some(task_key.to_string()),
            attempt,
        ) {
            Ok(_) => {
                self.state.continuation_in_flight = true;
                self.continuation_accepted_at = None; // set when the response arrives
                self.state.continuation_count = self.state.continuation_count.saturating_add(1);
                self.state.attempt_for_task = attempt;
                self.state.last_activity_at = Some(now_rfc3339());
                self.log_event(
                    "execution",
                    &format!(
                        "continuation dispatched (task {task_key}, attempt {attempt}, run count {})",
                        self.state.continuation_count
                    ),
                    None,
                );
                self.dirty = true;
            }
            Err(e) => {
                self.log_event(
                    "error",
                    &format!("failed to dispatch continuation: {e}"),
                    None,
                );
                self.state.failure_count = self.state.failure_count.saturating_add(1);
                self.dirty = true;
            }
        }
    }

    fn commit_switch(&mut self) {
        let Some(pending) = self.state.pending_switch.clone() else {
            return;
        };
        let Some(session) = self.active_client().cloned() else {
            self.state.pending_switch = None;
            self.transition(
                ExecutionState::Blocked,
                "client disconnected before model switch could commit",
            );
            return;
        };
        let Some(session_id) = session.info.session_id.clone() else {
            self.state.pending_switch = None;
            self.transition(
                ExecutionState::Blocked,
                "client has no session id; cannot commit model switch",
            );
            return;
        };
        if !session.info.capabilities.model_switch {
            self.state.pending_switch = None;
            self.log_event(
                "error",
                "client does not support model switching; blocking (never silently substituting a model)",
                None,
            );
            self.transition(
                ExecutionState::Blocked,
                "client does not support model switching",
            );
            self.push_blocker("capability", "client lacks model_switch capability", None);
            return;
        }

        // Mark committed, enter SWITCHING, persist the handover first.
        self.state.pending_switch = Some(PendingSwitch {
            target: pending.target.clone(),
            requested_at: pending.requested_at.clone(),
            committed: true,
        });
        self.transition(
            ExecutionState::Switching,
            &format!(
                "committing model switch to {} ({})",
                pending.target.model_id,
                pending.target.alias.as_deref().unwrap_or("-")
            ),
        );
        let handover = self.build_handover(&pending);
        if let Err(e) = self.store.save_handover(&handover) {
            self.log_event("error", &format!("handover persistence failed: {e}"), None);
        }

        let params = m::SelectModelParams {
            session_id: session_id.clone(),
            provider_id: pending.target.provider_id.clone(),
            model_id: pending.target.model_id.clone(),
            alias: pending.target.alias.clone(),
        };
        match self.send_directive(
            session.conn_id,
            "client.selectModel",
            serde_json::to_value(params).unwrap_or(Value::Null),
            DirectiveKind::SelectModel,
            None,
            0,
        ) {
            Ok(_) => {
                self.log_event(
                    "model",
                    &format!("selectModel directive sent for {}", pending.target.model_id),
                    None,
                );
            }
            Err(e) => {
                self.state.pending_switch = None;
                self.log_event("error", &format!("selectModel dispatch failed: {e}"), None);
                self.transition(
                    ExecutionState::Blocked,
                    &format!("model switch dispatch failed: {e}"),
                );
            }
        }
        self.dirty = true;
    }

    /// Build the handover document for an upcoming model switch. Structured
    /// facts come from controller state; prose context comes from the project
    /// files the incoming model is instructed to read.
    fn build_handover(&self, pending: &PendingSwitch) -> Handover {
        let tasks = self.parse_tasks_fresh();
        let next = tasks.next_incomplete().cloned();
        let cae_text =
            std::fs::read_to_string(self.project_dir.join(&self.config.project.cae_file))
                .unwrap_or_default();
        let objective = cae_text
            .lines()
            .map(|l| l.trim())
            .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("```"))
            .unwrap_or("see CAE.md")
            .chars()
            .take(300)
            .collect();
        let cae_excerpt: String = cae_text.chars().take(2000).collect();
        Handover {
            from_model: self.state.active_model.clone(),
            to_model: Some(pending.target.clone()),
            requested_at: now_rfc3339(),
            project_objective: objective,
            last_completed_task: self.state.last_completed_task.clone(),
            next_incomplete_task: next.as_ref().map(|t| t.label()),
            architectural_decisions: Vec::new(),
            implementation_decisions: Vec::new(),
            files_modified: Vec::new(),
            testing_results: Vec::new(),
            outstanding_issues: self
                .state
                .blockers
                .iter()
                .map(|b| format!("{}: {}", b.kind, b.reason))
                .collect(),
            known_technical_debt: Vec::new(),
            execution_state: self.state.state.to_string(),
            extra_notes: vec![
                "Read AGENTS.md, CAE.md, TASKS.md and PROGRESS.md before continuing.".into(),
                "Decision history and verification evidence live in PROGRESS.md.".into(),
                "CAE.md excerpt at handover time:".into(),
                cae_excerpt,
            ],
        }
    }

    // -- directives ---------------------------------------------------------------

    fn send_directive(
        &mut self,
        conn_id: u64,
        method: &str,
        params: Value,
        kind: DirectiveKind,
        task: Option<String>,
        attempt: u32,
    ) -> Result<u64> {
        let Some(conn) = self.connections.get(&conn_id).cloned() else {
            anyhow::bail!("connection {conn_id} not found");
        };
        let rid = conn.send_request(method, params)?;
        self.pending.insert(
            (conn_id, rid),
            PendingDirective {
                kind,
                sent_at: Instant::now(),
                task,
                attempt,
            },
        );
        Ok(rid)
    }

    /// Wait (while keeping the inbox processed) for a buffered directive
    /// result. Returns None on timeout or when the timeout path already
    /// removed the directive.
    fn wait_for_result(
        &mut self,
        key: DirectiveKey,
        timeout: Duration,
    ) -> Option<Result<Value, String>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(res) = self.directive_results.remove(&key) {
                return Some(res);
            }
            if !self.pending.contains_key(&key) {
                // Removed by the timeout path, which has handled the outcome.
                return None;
            }
            let now = Instant::now();
            if now >= deadline {
                self.pending.remove(&key);
                return None;
            }
            let wait = deadline
                .saturating_duration_since(now)
                .min(Duration::from_millis(self.config.limits.tick_ms.max(10)));
            match self.inbox_rx.recv_timeout(wait) {
                Ok(msg) => {
                    if let Err(e) = self.handle_inbox(msg) {
                        self.log_event("error", &format!("message handling failed: {e}"), None);
                    }
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    fn tick_timeouts(&mut self) {
        // Directive timeouts.
        let cancel_timeout = Duration::from_millis(self.config.limits.cancel_timeout_ms);
        let directive_timeout = Duration::from_millis(self.config.limits.directive_timeout_ms);
        let expired: Vec<DirectiveKey> = self
            .pending
            .iter()
            .filter(|(_, d)| {
                let limit = match d.kind {
                    DirectiveKind::Cancel => cancel_timeout,
                    _ => directive_timeout,
                };
                d.sent_at.elapsed() > limit
            })
            .map(|(k, _)| *k)
            .collect();
        for key in expired {
            if let Some(d) = self.pending.remove(&key) {
                match d.kind {
                    DirectiveKind::Continue => {
                        self.state.continuation_in_flight = false;
                        self.state.failure_count = self.state.failure_count.saturating_add(1);
                        self.log_event(
                            "error",
                            "continuation directive timed out (client unresponsive)",
                            None,
                        );
                    }
                    DirectiveKind::Cancel => {
                        // Honest reporting: an unanswered cancel is NOT a
                        // successful cancellation.
                        self.finalize_halt(
                            None,
                            vec![],
                            Some(format!(
                                "cancellation unconfirmed: client did not respond within {}ms; \
                                 active operations may remain",
                                self.config.limits.cancel_timeout_ms
                            )),
                        );
                    }
                    DirectiveKind::SelectModel => {
                        let detail = "model switch timed out (client unresponsive)".to_string();
                        self.state.pending_switch = None;
                        self.log_event("error", &detail, None);
                        self.transition(ExecutionState::Blocked, &detail);
                        self.push_blocker("model_switch", &detail, None);
                    }
                    DirectiveKind::ListModels => {
                        self.directive_results
                            .insert(key, Err("directive timed out".to_string()));
                    }
                }
                self.dirty = true;
            }
        }

        // Watchdog: a continuation the client accepted but whose turn never
        // started. Without this, continuation_in_flight would block dispatch
        // forever (a silent deadlock); count it as a failed turn instead.
        if let Some(accepted_at) = self.continuation_accepted_at {
            if self.state.continuation_in_flight && accepted_at.elapsed() > directive_timeout {
                self.state.continuation_in_flight = false;
                self.continuation_accepted_at = None;
                self.state.failure_count = self.state.failure_count.saturating_add(1);
                self.log_event(
                    "error",
                    "continuation accepted but no execution started within the directive \
                     timeout; counting as a failed turn",
                    None,
                );
                self.dirty = true;
            }
        }

        // Run duration limit (catches runs that never go idle).
        if let Some(started) = self.run_started {
            if self.state.state == ExecutionState::Running
                && started.elapsed().as_secs() >= self.config.limits.max_duration_secs
            {
                let detail = format!(
                    "execution limit reached (max duration {}s)",
                    self.config.limits.max_duration_secs
                );
                self.log_event("limit", &detail, None);
                self.transition(ExecutionState::Blocked, &detail);
                self.push_blocker("limit", &detail, None);
                self.dirty = true;
            }
        }
    }

    /// Record the halt outcome and transition to HALTED. Idempotent: a second
    /// call (e.g. timeout path racing a late response) is ignored.
    fn finalize_halt(
        &mut self,
        interrupted: Option<bool>,
        active_operations: Vec<String>,
        note: Option<String>,
    ) {
        if self.state.state == ExecutionState::Halted {
            self.log_event(
                "halt",
                "halt already finalized; ignoring duplicate result",
                None,
            );
            return;
        }
        let record = store::HaltResultRecord {
            interrupted,
            active_operations: active_operations.clone(),
            note: note.clone(),
            at: now_rfc3339(),
        };
        self.state.halt_result = Some(record);
        let detail = match interrupted {
            Some(true) => "halt completed: active execution cancelled".to_string(),
            Some(false) => "halt completed: nothing was running to cancel".to_string(),
            None => "halt completed with unconfirmed cancellation".to_string(),
        };
        let full = match &note {
            Some(n) => format!("{detail} ({n})"),
            None => detail,
        };
        self.log_event("halt", &full, None);
        if !active_operations.is_empty() {
            self.log_event(
                "halt",
                &format!(
                    "operations that could not be cancelled: {:?}",
                    active_operations
                ),
                None,
            );
        }
        self.settle_exit = true;
        self.transition(ExecutionState::Halted, &full);
        self.dirty = true;
    }

    // -- operator commands --------------------------------------------------------

    fn cmd_start(&mut self, conn_id: u64, req_id: u64, params: Value) -> Result<()> {
        #[derive(serde::Deserialize)]
        struct StartWire {
            #[serde(default)]
            model_alias: Option<String>,
            #[serde(default)]
            force: bool,
        }
        let parsed: StartWire = serde_json::from_value(params).unwrap_or(StartWire {
            model_alias: None,
            force: false,
        });
        let _ = parsed.force; // explicit authorization is the command itself
        self.log_event("command", "CAE START (explicit user authorization)", None);

        match self.state.state {
            ExecutionState::Halting => {
                return self.respond_err(
                    conn_id,
                    req_id,
                    STATE_CONFLICT,
                    "cannot start while a cancellation is in progress",
                )
            }
            ExecutionState::Running | ExecutionState::Switching => {
                // The run is authorized (it is running, or was before a
                // restart). Mark it started so a controller that resumed a
                // persisted run does not exit on the startup grace.
                self.run_ever_started = true;
                if self.run_started.is_none() {
                    self.run_started = Some(Instant::now());
                }
                let tasks = self.parse_tasks_fresh();
                return self.respond_ok(
                    conn_id,
                    req_id,
                    serde_json::to_value(m::StartResult {
                        state: self.state.state.to_string(),
                        tasks_total: tasks.total(),
                        tasks_done: tasks.done(),
                        next_task: tasks.next_incomplete().map(|t| t.label()),
                        detail: format!("already {}", self.state.state),
                    })?,
                );
            }
            ExecutionState::Stopping => {
                // Authorized start cancels the graceful shutdown.
                self.state.stop_requested = false;
                self.log_event("command", "start cancels pending stop request", None);
            }
            _ => {}
        }

        // Clear prior stop/halt requests: this start IS the explicit
        // authorization required to run again after a stop or halt.
        self.state.stop_requested = false;
        self.state.halt_requested = false;
        self.state.halt_result = None;
        self.state.continuation_count = 0;
        self.state.no_progress_count = 0;
        self.state.failure_count = 0;
        self.state.attempt_for_task = 0;
        self.state.started_at = Some(now_rfc3339());
        self.run_started = Some(Instant::now());
        self.run_ever_started = true;
        self.resume_after_switch = false;
        self.transition(
            ExecutionState::Running,
            "explicit start (user authorization)",
        );

        // Optional model activation at start (start is a task boundary).
        if let Some(alias) = &parsed.model_alias {
            let entry = match self.registry.get_fuzzy(alias).cloned() {
                Some(e) => e,
                None => {
                    return self.respond_err(
                        conn_id,
                        req_id,
                        MODEL_NOT_FOUND,
                        &format!("model alias {alias:?} not in registry"),
                    )
                }
            };
            self.state.active_model = Some(entry.model_ref());
            self.log_event(
                "model",
                &format!("start model set to {} ({})", entry.alias, entry.model_id),
                None,
            );
            let can_switch = self
                .active_client()
                .map(|c| c.info.capabilities.model_switch)
                .unwrap_or(false);
            if can_switch && self.state.state == ExecutionState::Running && !self.state.busy {
                self.state.pending_switch = Some(PendingSwitch {
                    target: entry.model_ref(),
                    requested_at: now_rfc3339(),
                    committed: false,
                });
                self.commit_switch();
            }
        }

        // Kick the loop: if a client is connected and idle, dispatch now.
        if self.state.state == ExecutionState::Running {
            self.evaluate_idle();
        }

        let tasks = self.parse_tasks_fresh();
        let detail = if self.active_client().is_none() {
            "running; waiting for client connection".to_string()
        } else {
            "running".to_string()
        };
        self.respond_ok(
            conn_id,
            req_id,
            serde_json::to_value(m::StartResult {
                state: self.state.state.to_string(),
                tasks_total: tasks.total(),
                tasks_done: tasks.done(),
                next_task: tasks.next_incomplete().map(|t| t.label()),
                detail,
            })?,
        )
    }

    fn cmd_stop(&mut self, conn_id: u64, req_id: u64) -> Result<()> {
        self.log_event("command", "CAE STOP (graceful shutdown requested)", None);
        self.state.stop_requested = true;
        // Cancel an uncommitted pending switch (spec: stop cancels pending
        // model switches). A committed switch settles first; the engine then
        // honors the stop.
        if let Some(p) = &self.state.pending_switch {
            if !p.committed {
                self.state.pending_switch = None;
                self.log_event("model", "pending model switch cancelled by stop", None);
            }
        }
        let detail = match self.state.state {
            ExecutionState::Running => {
                if self.state.busy || self.state.continuation_in_flight {
                    self.transition(
                        ExecutionState::Stopping,
                        "stop requested; current turn finishing",
                    );
                    "stopping after current turn completes".to_string()
                } else {
                    self.transition(ExecutionState::Inactive, "stop requested while idle");
                    "stopped".to_string()
                }
            }
            ExecutionState::Stopping => "already stopping".to_string(),
            ExecutionState::Switching => "stopping after in-progress switch settles".to_string(),
            ExecutionState::Halting => "halt already in progress; stop subsumed".to_string(),
            other => format!("not running ({other}); nothing to stop"),
        };
        self.dirty = true;
        self.respond_ok(
            conn_id,
            req_id,
            serde_json::to_value(m::AckResult {
                state: self.state.state.to_string(),
                detail,
            })?,
        )
    }

    fn cmd_halt(&mut self, conn_id: u64, req_id: u64) -> Result<()> {
        // Record the halt request independently of the AI, immediately.
        self.state.halt_requested = true;
        self.state.stop_requested = false; // halt subsumes stop
        self.log_event("command", "CAE HALT (highest-priority cancellation)", None);
        self.dirty = true;

        // Cancel an uncommitted pending switch.
        if let Some(p) = &self.state.pending_switch {
            if !p.committed {
                self.state.pending_switch = None;
                self.log_event("model", "pending model switch cancelled by halt", None);
            }
        }
        // Queued continuations are prevented by the engine: it checks
        // halt_requested before every dispatch.

        match self.state.state {
            ExecutionState::Running | ExecutionState::Stopping | ExecutionState::Switching => {
                self.transition(
                    ExecutionState::Halting,
                    "emergency cancellation in progress",
                );
                // HALTING must be durable BEFORE the bounded cancel wait:
                // the loop is blocked inside wait_for_result from here on,
                // so the periodic persist cannot run and observers would
                // never see the HALTING state.
                self.flush_state();
                let active = self.state.busy || self.state.continuation_in_flight;
                match self.active_client().cloned() {
                    Some(session) if active => {
                        if session.info.capabilities.cancellation {
                            let Some(session_id) = session.info.session_id.clone() else {
                                self.finalize_halt(
                                    None,
                                    vec![],
                                    Some("client has no session id; cannot cancel".into()),
                                );
                                return self.respond_halt(conn_id, req_id);
                            };
                            let params = m::CancelParams {
                                session_id: session_id.clone(),
                                reason: "CAE HALT".to_string(),
                            };
                            let session_conn = session.conn_id;
                            match self.send_directive(
                                session_conn,
                                "client.cancel",
                                serde_json::to_value(params)?,
                                DirectiveKind::Cancel,
                                None,
                                0,
                            ) {
                                Ok(rid) => {
                                    // Bounded wait; the inbox keeps being
                                    // processed, so other commands and events
                                    // are not blocked out.
                                    let timeout =
                                        Duration::from_millis(self.config.limits.cancel_timeout_ms);
                                    match self.wait_for_result((session_conn, rid), timeout) {
                                        Some(Ok(v)) => {
                                            let parsed: m::CancelResult = serde_json::from_value(v)
                                                .unwrap_or(m::CancelResult {
                                                    interrupted: false,
                                                    active_operations: vec![
                                                        "unparseable response".into()
                                                    ],
                                                    note: None,
                                                });
                                            self.finalize_halt(
                                                Some(parsed.interrupted),
                                                parsed.active_operations,
                                                parsed.note,
                                            );
                                        }
                                        Some(Err(e)) => {
                                            self.finalize_halt(None, vec![], Some(e));
                                        }
                                        None => {
                                            // Timeout path (or concurrent
                                            // finalization) already handled
                                            // the outcome honestly.
                                            if self.state.state != ExecutionState::Halted {
                                                self.finalize_halt(
                                                    None,
                                                    vec![],
                                                    Some(format!(
                                                        "cancellation unconfirmed: no response within {}ms; \
                                                         active operations may remain",
                                                        self.config.limits.cancel_timeout_ms
                                                    )),
                                                );
                                            }
                                        }
                                    }
                                }
                                Err(e) => {
                                    self.finalize_halt(
                                        None,
                                        vec![],
                                        Some(format!("cancel dispatch failed: {e}")),
                                    );
                                }
                            }
                        } else {
                            self.finalize_halt(
                                None,
                                vec![],
                                Some("client does not support cancellation; active execution could not be interrupted natively".into()),
                            );
                        }
                    }
                    Some(_) => {
                        // Client connected but nothing active.
                        self.finalize_halt(Some(false), vec![], Some("nothing was running".into()));
                    }
                    None => {
                        self.finalize_halt(
                            None,
                            vec![],
                            Some("no client connected; no inference to cancel".into()),
                        );
                    }
                }
            }
            ExecutionState::Halting => {
                // Cancellation already in progress.
                let outstanding = self
                    .pending
                    .values()
                    .any(|d| d.kind == DirectiveKind::Cancel);
                if !outstanding && self.state.state == ExecutionState::Halting {
                    self.finalize_halt(
                        None,
                        vec![],
                        Some("halt re-requested; no cancellation result recorded".into()),
                    );
                }
            }
            ExecutionState::Halted => {
                self.log_event("halt", "already halted", None);
            }
            other => {
                let detail = format!("halt requested while {other}; nothing was running");
                self.finalize_halt(None, vec![], Some(detail));
            }
        }
        self.respond_halt(conn_id, req_id)
    }

    fn respond_halt(&mut self, conn_id: u64, req_id: u64) -> Result<()> {
        let (interrupted, active_operations, detail) = match &self.state.halt_result {
            Some(r) => (
                r.interrupted,
                r.active_operations.clone(),
                r.note.clone().unwrap_or_else(|| "halted".to_string()),
            ),
            None => (None, vec![], "halted".to_string()),
        };
        self.respond_ok(
            conn_id,
            req_id,
            serde_json::to_value(m::HaltResult {
                state: self.state.state.to_string(),
                interrupted,
                active_operations,
                detail,
            })?,
        )
    }

    fn cmd_status(&mut self, conn_id: u64, req_id: u64) -> Result<()> {
        let tasks = self.parse_tasks_fresh();
        let pending_commands: Vec<CaeCommand> = {
            let mut v = Vec::new();
            if self.state.halt_requested {
                v.push(CaeCommand::Halt);
            }
            if self.state.stop_requested {
                v.push(CaeCommand::Stop);
            }
            if let Some(p) = &self.state.pending_switch {
                v.push(CaeCommand::Switch {
                    alias: p
                        .target
                        .alias
                        .clone()
                        .unwrap_or_else(|| p.target.model_id.clone()),
                });
            }
            v
        };
        let result = m::StatusResult {
            state: self.state.state.to_string(),
            state_reason: self.state.state_reason.clone(),
            state_since: self.state.state_since.clone(),
            stop_requested: self.state.stop_requested,
            halt_requested: self.state.halt_requested,
            client: self.state.client.clone(),
            active_model: self.state.active_model.clone(),
            pending_switch: self.state.pending_switch.clone(),
            current_task: self.state.current_task.clone(),
            last_completed_task: self.state.last_completed_task.clone(),
            tasks_total: tasks.total(),
            tasks_done: tasks.done(),
            next_task: tasks.next_incomplete().map(|t| t.label()),
            pending_commands,
            blockers: self.state.blockers.clone(),
            last_activity: self.state.last_activity_at.clone(),
            last_state_update: self.state.last_state_update.clone(),
            continuation_count: self.state.continuation_count,
            no_progress_count: self.state.no_progress_count,
            failure_count: self.state.failure_count,
            started_at: self.state.started_at.clone(),
            capabilities: self.active_client_info().map(|c| c.capabilities),
        };
        self.respond_ok(conn_id, req_id, serde_json::to_value(result)?)
    }

    fn cmd_models(&mut self, conn_id: u64, req_id: u64) -> Result<()> {
        // Attempt a live availability check when the client supports it.
        let mut availability_checked = false;
        if let Some(session) = self.active_client().cloned() {
            if session.info.capabilities.model_list {
                if let Ok(rid) = self.send_directive(
                    session.conn_id,
                    "client.listModels",
                    json!({}),
                    DirectiveKind::ListModels,
                    None,
                    0,
                ) {
                    let timeout =
                        Duration::from_millis(self.config.limits.directive_timeout_ms.min(10_000));
                    if let Some(Ok(v)) = self.wait_for_result((session.conn_id, rid), timeout) {
                        let parsed: m::ListModelsResult = serde_json::from_value(v)
                            .unwrap_or(m::ListModelsResult { models: vec![] });
                        availability_checked = true;
                        self.apply_availability(&parsed.models);
                    }
                }
            }
        }
        let result = m::ModelsResult {
            models: self
                .registry
                .models
                .iter()
                .map(models::model_info)
                .collect(),
            active: self.state.active_model.clone(),
            pending_switch: self.state.pending_switch.clone(),
            availability_checked,
        };
        self.respond_ok(conn_id, req_id, serde_json::to_value(result)?)
    }

    fn apply_availability(&mut self, remote: &[m::RemoteModel]) {
        for entry in &mut self.registry.models {
            entry.availability = Some(
                if remote
                    .iter()
                    .any(|r| r.provider_id == entry.provider && r.model_id == entry.model_id)
                {
                    models::Availability::Verified
                } else {
                    models::Availability::Unavailable
                },
            );
        }
        if let Err(e) = models::save_registry(&self.store, &self.registry) {
            self.log_event(
                "error",
                &format!("failed to persist availability: {e}"),
                None,
            );
        }
        self.log_event(
            "model",
            &format!(
                "availability checked against client ({} models reported)",
                remote.len()
            ),
            None,
        );
    }

    fn cmd_switch(&mut self, conn_id: u64, req_id: u64, params: Value) -> Result<()> {
        #[derive(serde::Deserialize)]
        struct SwitchWire {
            alias: String,
        }
        let parsed: SwitchWire = match serde_json::from_value(params) {
            Ok(p) => p,
            Err(e) => {
                return self.respond_err(
                    conn_id,
                    req_id,
                    INVALID_PARAMS,
                    &format!("bad switch params: {e}"),
                )
            }
        };
        // Only an active execution can queue a switch.
        if !matches!(
            self.state.state,
            ExecutionState::Running | ExecutionState::Switching
        ) {
            return self.respond_err(
                conn_id,
                req_id,
                STATE_CONFLICT,
                &format!(
                    "no active execution ({}) to switch models",
                    self.state.state
                ),
            );
        }
        let Some(entry) = self.registry.get_fuzzy(&parsed.alias).cloned() else {
            return self.respond_err(
                conn_id,
                req_id,
                MODEL_NOT_FOUND,
                &format!(
                    "model alias {:?} not in registry (see `cae models`)",
                    parsed.alias
                ),
            );
        };
        let target = entry.model_ref();

        // Verify availability against the client when possible. If the client
        // says the model is missing, refuse instead of queueing a doomed
        // switch. Never silently substitute another model.
        if let Some(session) = self.active_client().cloned() {
            if session.info.capabilities.model_list {
                if let Ok(rid) = self.send_directive(
                    session.conn_id,
                    "client.listModels",
                    json!({}),
                    DirectiveKind::ListModels,
                    None,
                    0,
                ) {
                    let timeout =
                        Duration::from_millis(self.config.limits.directive_timeout_ms.min(10_000));
                    if let Some(Ok(v)) = self.wait_for_result((session.conn_id, rid), timeout) {
                        let parsed: m::ListModelsResult = serde_json::from_value(v)
                            .unwrap_or(m::ListModelsResult { models: vec![] });
                        let available = parsed.models.iter().any(|r| {
                            r.provider_id == target.provider_id && r.model_id == target.model_id
                        });
                        if !available {
                            return self.respond_err(
                                conn_id,
                                req_id,
                                MODEL_NOT_FOUND,
                                &format!(
                                    "client reports {} / {} as unavailable",
                                    target.provider_id, target.model_id
                                ),
                            );
                        }
                        // Persist the verified hint.
                        if let Some(e) = self
                            .registry
                            .models
                            .iter_mut()
                            .find(|e| e.alias == entry.alias)
                        {
                            e.availability = Some(models::Availability::Verified);
                        }
                        let _ = models::save_registry(&self.store, &self.registry);
                    }
                }
            }
        }

        // Latest valid request wins.
        self.state.pending_switch = Some(PendingSwitch {
            target,
            requested_at: now_rfc3339(),
            committed: false,
        });
        self.log_event(
            "command",
            &format!(
                "CAE SWITCH {} (pending at next task boundary)",
                parsed.alias
            ),
            None,
        );
        self.dirty = true;
        self.respond_ok(
            conn_id,
            req_id,
            serde_json::to_value(m::SwitchResult {
                pending: true,
                detail: format!(
                    "switch to {} queued for the next task boundary",
                    parsed.alias
                ),
            })?,
        )
    }

    fn cmd_cancel_switch(&mut self, conn_id: u64, req_id: u64) -> Result<()> {
        let detail = match self.state.pending_switch.take() {
            Some(p) if p.committed => {
                // Restore: a committed switch is mid-flight; cancelling now is
                // not safe. Put it back and refuse.
                self.state.pending_switch = Some(p);
                format!(
                    "switch already committing ({}); cannot cancel",
                    self.state.state
                )
            }
            Some(p) => format!(
                "pending switch to {} cancelled",
                p.target.alias.as_deref().unwrap_or(&p.target.model_id)
            ),
            None => "no pending switch".to_string(),
        };
        if detail.contains("cancelled") {
            self.log_event("command", &format!("CAE CANCEL SWITCH: {detail}"), None);
            self.dirty = true;
        }
        self.respond_ok(
            conn_id,
            req_id,
            serde_json::to_value(m::AckResult {
                state: self.state.state.to_string(),
                detail,
            })?,
        )
    }

    fn cmd_clients(&mut self, conn_id: u64, req_id: u64) -> Result<()> {
        let connected: Vec<ClientInfo> = self.clients.values().map(|s| s.info.clone()).collect();
        let result = m::ClientsResult {
            connected,
            last_known: self.state.last_client.clone(),
        };
        self.respond_ok(conn_id, req_id, serde_json::to_value(result)?)
    }

    fn cmd_logs(&mut self, conn_id: u64, req_id: u64, params: Value) -> Result<()> {
        #[derive(serde::Deserialize)]
        struct LogsWire {
            #[serde(default)]
            limit: u32,
            #[serde(default)]
            after_seq: u64,
        }
        let parsed: LogsWire = serde_json::from_value(params).unwrap_or(LogsWire {
            limit: 0,
            after_seq: 0,
        });
        let events = self.store.read_events(parsed.limit, parsed.after_seq)?;
        let last_seq = events.last().map(|e| e.seq).unwrap_or(parsed.after_seq);
        let result = m::LogsResult { events, last_seq };
        self.respond_ok(conn_id, req_id, serde_json::to_value(result)?)
    }

    fn cmd_doctor(&mut self, conn_id: u64, req_id: u64) -> Result<()> {
        use cae_protocol::messages::{Check, CheckStatus};
        let mut checks: Vec<Check> = Vec::new();
        let check = |name: &str, ok: bool, detail: String| Check {
            name: name.to_string(),
            status: if ok {
                CheckStatus::Pass
            } else {
                CheckStatus::Warn
            },
            detail,
        };

        // Configuration.
        checks.push(check(
            "config",
            true,
            format!(
                "limits: {} continuations, {}s max duration, bind {}",
                self.config.limits.max_continuations,
                self.config.limits.max_duration_secs,
                self.config.controller.bind
            ),
        ));

        // Model registry.
        match self.registry.validate() {
            Ok(()) => checks.push(check(
                "model_registry",
                true,
                format!("{} models", self.registry.models.len()),
            )),
            Err(e) => checks.push(Check {
                name: "model_registry".into(),
                status: CheckStatus::Fail,
                detail: e.to_string(),
            }),
        }

        // Runtime state.
        checks.push(check(
            "runtime_state",
            true,
            format!(
                "state {} (schema v{})",
                self.state.state,
                store::STATE_SCHEMA_VERSION
            ),
        ));

        // Required project files.
        for (label, filename) in [
            ("agents_file", &self.config.project.agents_file),
            ("cae_file", &self.config.project.cae_file),
            ("tasks_file", &self.config.project.tasks_file),
            ("progress_file", &self.config.project.progress_file),
        ] {
            let path = self.project_dir.join(filename);
            let exists = path.exists();
            checks.push(check(
                label,
                exists,
                if exists {
                    path.display().to_string()
                } else {
                    format!("missing {}", path.display())
                },
            ));
        }

        // Task list sanity.
        let tasks = self.parse_tasks_fresh();
        checks.push(check(
            "task_list",
            !tasks.tasks.is_empty(),
            if tasks.tasks.is_empty() {
                "no tasks parsed (file missing or empty)".into()
            } else {
                format!("{} tasks, {} done", tasks.total(), tasks.done())
            },
        ));

        // Controller.
        checks.push(check(
            "controller",
            true,
            format!(
                "listening on port {} (pid {})",
                self.listener.local_addr()?.port(),
                std::process::id()
            ),
        ));

        // Client connection + protocol + capabilities.
        match self.active_client_info() {
            Some(info) => {
                checks.push(check(
                    "client",
                    true,
                    format!(
                        "{} v{} session {:?}",
                        info.client_id,
                        info.plugin_version.as_deref().unwrap_or("?"),
                        info.session_id
                    ),
                ));
                checks.push(check(
                    "protocol",
                    true,
                    format!("protocol v{} compatible", PROTOCOL_VERSION),
                ));
                let caps = &info.capabilities;
                let missing: Vec<&str> = [
                    ("continuation", caps.continuation),
                    ("cancellation", caps.cancellation),
                    ("model_switch", caps.model_switch),
                    ("model_list", caps.model_list),
                    ("approval_state", caps.approval_state),
                ]
                .iter()
                .filter(|(_, ok)| !ok)
                .map(|(name, _)| *name)
                .collect();
                checks.push(check(
                    "capabilities",
                    missing.is_empty(),
                    if missing.is_empty() {
                        "all capabilities present".into()
                    } else {
                        format!("missing: {}", missing.join(", "))
                    },
                ));
            }
            None => {
                checks.push(check("client", false, "no client connected".into()));
                checks.push(check(
                    "protocol",
                    false,
                    "cannot verify without a client".into(),
                ));
                checks.push(check(
                    "capabilities",
                    false,
                    "cannot verify without a client".into(),
                ));
            }
        }

        // State consistency.
        let mut consistent = true;
        let mut notes: Vec<String> = Vec::new();
        if self.state.state == ExecutionState::Running && self.active_client_info().is_none() {
            consistent = false;
            notes.push("RUNNING without a connected client".into());
        }
        if self.state.halt_requested
            && !matches!(
                self.state.state,
                ExecutionState::Halting | ExecutionState::Halted
            )
        {
            consistent = false;
            notes.push("halt_requested set but state is not HALTING/HALTED".into());
        }
        if self.state.continuation_in_flight && self.active_client_info().is_none() {
            consistent = false;
            notes.push("continuation in flight without a client".into());
        }
        checks.push(check(
            "state_consistency",
            consistent,
            if consistent {
                "consistent".into()
            } else {
                notes.join("; ")
            },
        ));

        let ok = checks.iter().all(|c| c.status != CheckStatus::Fail);
        let result = m::DoctorResult { ok, checks };
        self.respond_ok(conn_id, req_id, serde_json::to_value(result)?)
    }

    fn cmd_shutdown(&mut self, conn_id: u64, req_id: u64) -> Result<()> {
        self.respond_ok(conn_id, req_id, json!({"shutting_down": true}))?;
        self.log_event("controller", "shutdown requested", None);
        self.shutdown = true;
        Ok(())
    }

    // -- helpers -------------------------------------------------------------------

    fn respond_ok(&mut self, conn_id: u64, req_id: u64, value: Value) -> Result<()> {
        // Acknowledgement must not precede persistence: a command response
        // that reports new state has to be durable first, so observers (CLI,
        // tests, status readers) never see a stale state.json behind an ack.
        self.flush_state();
        if let Some(conn) = self.connections.get(&conn_id).cloned() {
            conn.respond_ok(req_id, value)?;
        }
        Ok(())
    }

    fn respond_err(&mut self, conn_id: u64, req_id: u64, code: i32, message: &str) -> Result<()> {
        self.flush_state();
        if let Some(conn) = self.connections.get(&conn_id).cloned() {
            conn.respond_err(req_id, code, message)?;
        }
        Ok(())
    }

    /// Write state.json now if anything changed since the last save.
    fn flush_state(&mut self) {
        if !self.dirty {
            return;
        }
        self.state.updated_at = now_rfc3339();
        if let Err(e) = self.store.save_state(&self.state) {
            self.log_event("error", &format!("state save failed: {e}"), None);
        }
        self.dirty = false;
    }

    fn log_event(&mut self, kind: &str, message: &str, data: Option<Value>) {
        // Append to the event log immediately (small, append-only); failures
        // here must not kill the loop.
        let _ = self.store.append_event(kind, message, data);
    }
}

/// Generate a connection token (32 hex chars from hashed process/time/stack
/// entropy). Not cryptographic; it gates a loopback-only interface whose real
/// boundary is the local machine. Documented limitation.
fn generate_token() -> String {
    use std::hash::{Hash, Hasher};
    let mut h1 = std::collections::hash_map::DefaultHasher::new();
    (
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default(),
        &h1 as *const _ as usize,
    )
        .hash(&mut h1);
    let mut h2 = std::collections::hash_map::DefaultHasher::new();
    (
        h1.finish(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as u128)
            .unwrap_or(0),
    )
        .hash(&mut h2);
    format!("{:016x}{:016x}", h1.finish(), h2.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_generation_is_distinct() {
        let a = generate_token();
        let b = generate_token();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }
}
