//! Message payloads for the CAE client integration interface.
//!
//! All types are plain data (serde, snake_case on the wire). Timestamps are
//! RFC 3339 UTC strings produced by the controller.

use serde::{Deserialize, Serialize};

use crate::commands::CaeCommand;

// ---------------------------------------------------------------------------
// Shared vocabulary
// ---------------------------------------------------------------------------

/// What a client plugin says it can do. The controller adapts: missing
/// capabilities disable the corresponding feature instead of failing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    /// Accept `client.continue` directives (automatic continuation).
    pub continuation: bool,
    /// Support `client.cancel` (native interruption of active execution).
    pub cancellation: bool,
    /// Support `client.selectModel` (model switching).
    pub model_switch: bool,
    /// Support `client.listModels` (availability verification).
    pub model_list: bool,
    /// Report pending user approvals via events.
    pub approval_state: bool,
    /// Offer in-client user commands routed to the controller.
    pub in_client_commands: bool,
    /// Report task progress / completion via `client.report`.
    pub task_reporting: bool,
}

impl Capabilities {
    /// All capabilities true (used by tests and the simulated client).
    pub fn all() -> Self {
        Self {
            continuation: true,
            cancellation: true,
            model_switch: true,
            model_list: true,
            approval_state: true,
            in_client_commands: true,
            task_reporting: true,
        }
    }
}

/// A reference to a model, optionally via a registry alias.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRef {
    pub provider_id: String,
    pub model_id: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub display_name: Option<String>,
}

impl ModelRef {
    pub fn new(provider_id: impl Into<String>, model_id: impl Into<String>) -> Self {
        Self {
            provider_id: provider_id.into(),
            model_id: model_id.into(),
            alias: None,
            display_name: None,
        }
    }
}

/// A model as reported by a client (client-specific identifiers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteModel {
    pub provider_id: String,
    pub model_id: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
}

/// An outstanding blocker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocker {
    pub id: String,
    pub kind: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub task: Option<String>,
    pub raised_at: String,
}

/// A pending (not yet committed) model switch request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSwitch {
    #[serde(flatten)]
    pub target: ModelRef,
    pub requested_at: String,
    /// True once the controller has begun committing (state SWITCHING).
    pub committed: bool,
}

/// Info about a connected (or last known) client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientInfo {
    pub client_id: String,
    pub client_version: Option<String>,
    pub plugin_version: Option<String>,
    pub instance_id: String,
    pub session_id: Option<String>,
    pub session_title: Option<String>,
    pub project_dir: String,
    pub connected_at: String,
    pub capabilities: Capabilities,
}

// ---------------------------------------------------------------------------
// client.register  (client -> controller)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterParams {
    pub protocol_version: u32,
    /// Token from `.cae/controller.json`; authenticates this connection.
    pub token: String,
    /// Plugin family, e.g. "opencode".
    pub client_id: String,
    pub client_version: Option<String>,
    pub plugin_version: Option<String>,
    /// Unique per plugin instance; used to detect stale registrations.
    pub instance_id: String,
    pub project_dir: String,
    pub session_id: Option<String>,
    pub session_title: Option<String>,
    pub capabilities: Capabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterResult {
    pub accepted: bool,
    pub controller_version: String,
    pub protocol_version: u32,
    /// Controller-assigned session binding, if the client did not supply one.
    pub session_id: Option<String>,
    /// Human-readable notes (e.g. disabled features due to missing capabilities).
    pub notes: Vec<String>,
}

// ---------------------------------------------------------------------------
// client.event  (client -> controller)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventParams {
    pub instance_id: String,
    pub session_id: String,
    #[serde(flatten)]
    pub event: ClientEvent,
}

/// Events a client reports to the controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientEvent {
    /// The session became idle (an execution turn finished or nothing is running).
    SessionIdle,
    /// An execution turn started.
    ExecutionStarted,
    /// The last execution turn completed successfully.
    ExecutionSucceeded,
    /// The last execution turn failed.
    ExecutionFailed { error: Option<String> },
    /// The last execution turn was interrupted.
    ExecutionInterrupted,
    /// User approval(s) became pending; count is the current pending total
    /// when known.
    PermissionAsked { pending: u32 },
    /// A pending approval was resolved; count is the remaining pending total
    /// when known.
    PermissionResolved { pending: u32 },
    /// The session's model changed.
    ModelSelected {
        provider_id: String,
        model_id: String,
    },
    /// Generic activity signal (tool call, step, message) — resets stall timers.
    SessionActivity,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportParams {
    pub instance_id: String,
    pub session_id: String,
    #[serde(flatten)]
    pub report: ClientReport,
}

/// Client-reported task lifecycle information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientReport {
    TaskCompleted { task: String },
    TaskBlocked { task: String, reason: String },
    Progress { note: String },
}

// ---------------------------------------------------------------------------
// Directives (controller -> client), plain JSON-RPC request/response
// ---------------------------------------------------------------------------

/// `client.continue` — submit a continuation prompt for the session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContinueParams {
    pub session_id: String,
    /// The full prompt text to submit.
    pub prompt: String,
    /// Task id this continuation targets, if any.
    pub task: Option<String>,
    /// 1-based attempt counter for this task (retry accounting).
    pub attempt: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContinueResult {
    pub accepted: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub detail: Option<String>,
}

/// `client.cancel` — cancel active execution immediately.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelParams {
    pub session_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelResult {
    /// True when the client actually interrupted something running.
    pub interrupted: bool,
    /// Operations the client could not cancel (empty when fully cancelled or
    /// nothing was running).
    pub active_operations: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub note: Option<String>,
}

/// `client.selectModel` — activate a model for the session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectModelParams {
    pub session_id: String,
    pub provider_id: String,
    pub model_id: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub alias: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectModelResult {
    pub activated: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub detail: Option<String>,
}

/// `client.listModels` — available models snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListModelsResult {
    pub models: Vec<RemoteModel>,
}

/// `client.getStatus` — client-side execution status.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteStatus {
    /// True while an execution turn is in progress.
    pub busy: bool,
    /// Number of pending user approvals.
    pub pending_approvals: u32,
    /// RFC 3339 timestamp of last observed activity, if known.
    pub last_activity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub detail: Option<String>,
}

/// `client.ping` — liveness probe.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PingParams {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PingResult {
    pub pong: bool,
    pub instance_id: String,
    pub session_id: Option<String>,
}

// ---------------------------------------------------------------------------
// ctl.* commands (operator -> controller)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StartParams {
    /// Optional model alias to activate at start (registry alias).
    pub model_alias: Option<String>,
    /// Restart even if the previous run ended in HALTED (explicit authorization
    /// is the command itself; kept for auditability).
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartResult {
    pub state: String,
    pub tasks_total: u32,
    pub tasks_done: u32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub next_task: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EmptyParams {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AckResult {
    pub state: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HaltResult {
    pub state: String,
    /// None when there was nothing active to cancel or no client connected.
    pub interrupted: Option<bool>,
    pub active_operations: Vec<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusResult {
    pub state: String,
    pub state_reason: String,
    pub state_since: String,
    pub stop_requested: bool,
    pub halt_requested: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub client: Option<ClientInfo>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub active_model: Option<ModelRef>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub pending_switch: Option<PendingSwitch>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub current_task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_completed_task: Option<String>,
    pub tasks_total: u32,
    pub tasks_done: u32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub next_task: Option<String>,
    pub pending_commands: Vec<CaeCommand>,
    pub blockers: Vec<Blocker>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_activity: Option<String>,
    pub last_state_update: String,
    pub continuation_count: u32,
    pub no_progress_count: u32,
    pub failure_count: u32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub started_at: Option<String>,
    /// Client-reported capabilities of the connected client.
    pub capabilities: Option<Capabilities>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    #[serde(flatten)]
    pub model: ModelRef,
    /// Whether the connected client reports this model as available
    /// (None when availability could not be checked).
    pub available: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub context_capacity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub output_capacity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub capabilities: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelsResult {
    pub models: Vec<ModelInfo>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub active: Option<ModelRef>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub pending_switch: Option<PendingSwitch>,
    /// Whether the client connection allowed an availability check.
    pub availability_checked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchParams {
    /// Registry alias of the requested model.
    pub alias: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchResult {
    pub pending: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientsResult {
    pub connected: Vec<ClientInfo>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_known: Option<ClientInfo>,
}

/// One entry of the controller event log.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEvent {
    pub seq: u64,
    pub at: String,
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub data: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LogsParams {
    /// Maximum number of events to return (newest last). 0 = all.
    pub limit: u32,
    /// Return events with seq greater than this (for polling).
    pub after_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogsResult {
    pub events: Vec<LogEvent>,
    pub last_seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub status: CheckStatus,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorResult {
    pub ok: bool,
    pub checks: Vec<Check>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_default_is_all_false() {
        let c = Capabilities::default();
        assert!(!c.continuation && !c.cancellation && !c.model_switch);
    }

    #[test]
    fn capabilities_tolerate_partial_json() {
        let json = r#"{"continuation": true}"#;
        let c: Capabilities = serde_json::from_str(json).unwrap();
        assert!(c.continuation);
        assert!(!c.cancellation);
    }

    #[test]
    fn event_round_trip_tagged() {
        let e = ClientEvent::ExecutionFailed {
            error: Some("boom".into()),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains("\"kind\":\"execution_failed\""));
        let back: ClientEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, e);
    }

    #[test]
    fn event_params_flattens_event() {
        let p = EventParams {
            instance_id: "i1".into(),
            session_id: "s1".into(),
            event: ClientEvent::SessionIdle,
        };
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"kind\":\"session_idle\""));
        assert!(json.contains("\"instance_id\":\"i1\""));
        let back: EventParams = serde_json::from_str(&json).unwrap();
        assert_eq!(back.instance_id, "i1");
        assert_eq!(back.event, ClientEvent::SessionIdle);
    }

    #[test]
    fn report_round_trip() {
        let r = ClientReport::TaskBlocked {
            task: "T-010".into(),
            reason: "missing api".into(),
        };
        let json = serde_json::to_string(&r).unwrap();
        let back: ClientReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn model_ref_flatten_in_pending_switch() {
        let ps = PendingSwitch {
            target: ModelRef {
                provider_id: "ai-box".into(),
                model_id: "m1".into(),
                alias: Some("Qwen4_Q8".into()),
                display_name: None,
            },
            requested_at: "2026-12-10T00:00:00Z".into(),
            committed: false,
        };
        let json = serde_json::to_string(&ps).unwrap();
        let back: PendingSwitch = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ps);
    }

    #[test]
    fn directives_round_trip() {
        let p = ContinueParams {
            session_id: "s".into(),
            prompt: "p".into(),
            task: Some("T-1".into()),
            attempt: 2,
        };
        let json = serde_json::to_string(&p).unwrap();
        let back: ContinueParams = serde_json::from_str(&json).unwrap();
        assert_eq!(back.attempt, 2);

        let r = CancelResult {
            interrupted: true,
            active_operations: vec![],
            note: None,
        };
        let json = serde_json::to_string(&r).unwrap();
        let back: CancelResult = serde_json::from_str(&json).unwrap();
        assert!(back.interrupted);
        assert!(back.active_operations.is_empty());
    }

    #[test]
    fn status_result_defaults() {
        let json = r#"{"state":"RUNNING","state_reason":"r","state_since":"t",
            "stop_requested":false,"halt_requested":false,"tasks_total":3,
            "tasks_done":1,"pending_commands":[],"blockers":[],
            "last_state_update":"t","continuation_count":0,"no_progress_count":0,
            "failure_count":0}"#;
        let s: StatusResult = serde_json::from_str(json).unwrap();
        assert_eq!(s.state, "RUNNING");
        assert!(s.client.is_none());
        assert!(s.capabilities.is_none());
    }
}
