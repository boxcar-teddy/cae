//! Persistent runtime state for the CAE controller.
//!
//! Layout (project-local, created by `cae init`):
//!
//! ```text
//! .cae/
//! ├── config.toml        # user configuration (limits, file names)
//! ├── state.json         # authoritative controller runtime state
//! ├── models.toml        # model registry
//! ├── handover.json      # model handover document
//! ├── events.jsonl       # append-only event log (one JSON object per line)
//! ├── checkpoints/       # checkpoint documents
//! └── controller.json    # written by the live controller: {port, token, pid}
//! ```
//!
//! All files are written atomically (temp file + rename; on Windows a
//! delete-then-rename with retries because rename-over-existing is not
//! supported). A corrupted `state.json` is never silently overwritten:
//! [`Store::recover_state`] moves it aside to a backup and starts fresh,
//! logging the event.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use cae_protocol::messages::{Blocker, ClientInfo, ModelRef, PendingSwitch};

use crate::state::ExecutionState;

/// Schema version of `state.json`. Bump on incompatible changes.
pub const STATE_SCHEMA_VERSION: u32 = 1;

/// Current UTC time as an RFC 3339 string.
pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Stable content hash (for TASKS.md progress detection). Not cryptographic;
/// collisions across edits of a task file are not a concern here.
pub fn content_hash(text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let a = h.finish();
    let mut h2 = std::collections::hash_map::DefaultHasher::new();
    (text.len(), a).hash(&mut h2);
    format!("{:016x}{:016x}", a, h2.finish())
}

/// Result of a halt attempt, persisted for honest reporting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HaltResultRecord {
    /// None when nothing was active or no client was connected.
    pub interrupted: Option<bool>,
    pub active_operations: Vec<String>,
    pub note: Option<String>,
    pub at: String,
}

/// The authoritative controller runtime state (`state.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeState {
    pub version: u32,
    pub state: ExecutionState,
    pub state_reason: String,
    pub state_since: String,
    pub last_state_update: String,
    /// Every save bumps this.
    pub updated_at: String,

    pub stop_requested: bool,
    pub halt_requested: bool,

    pub active_model: Option<ModelRef>,
    pub previous_model: Option<ModelRef>,
    pub pending_switch: Option<PendingSwitch>,

    /// Currently connected client, if any.
    pub client: Option<ClientInfo>,
    /// Last known client (diagnostics after disconnect).
    pub last_client: Option<ClientInfo>,

    /// Client reports an execution turn in progress.
    pub busy: bool,
    /// A continuation directive was dispatched and not yet answered.
    pub continuation_in_flight: bool,
    pub pending_approvals: u32,

    pub current_task: Option<String>,
    pub last_completed_task: Option<String>,
    /// Hash of TASKS.md at the last progress evaluation.
    pub tasks_md_hash: Option<String>,
    /// Consecutive idle turns with no task-level progress.
    pub no_progress_count: u32,
    /// Consecutive failed execution turns.
    pub failure_count: u32,
    /// Continuations dispatched in this run.
    pub continuation_count: u32,
    /// Attempts made on the current task (1-based once started).
    pub attempt_for_task: u32,

    pub started_at: Option<String>,
    pub halted_at: Option<String>,
    /// Last observed session activity (event or directive), RFC 3339.
    #[serde(default)]
    pub last_activity_at: Option<String>,
    pub halt_result: Option<HaltResultRecord>,
    pub blockers: Vec<Blocker>,

    /// Who wrote this state last (informational).
    pub controller: ControllerInfo,
}

/// Information about the controller process that owns the runtime.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControllerInfo {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub started_at: String,
    pub controller_version: String,
}

impl RuntimeState {
    /// A fresh INACTIVE state (used by init and recovery).
    pub fn new_inactive(controller: ControllerInfo) -> Self {
        let now = now_rfc3339();
        Self {
            version: STATE_SCHEMA_VERSION,
            state: ExecutionState::Inactive,
            state_reason: "initialized".to_string(),
            state_since: now.clone(),
            last_state_update: now.clone(),
            updated_at: now,
            stop_requested: false,
            halt_requested: false,
            active_model: None,
            previous_model: None,
            pending_switch: None,
            client: None,
            last_client: None,
            busy: false,
            continuation_in_flight: false,
            pending_approvals: 0,
            current_task: None,
            last_completed_task: None,
            tasks_md_hash: None,
            no_progress_count: 0,
            failure_count: 0,
            continuation_count: 0,
            attempt_for_task: 0,
            started_at: None,
            halted_at: None,
            last_activity_at: None,
            halt_result: None,
            blockers: Vec::new(),
            controller,
        }
    }
}

/// Errors from store operations.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("corrupted runtime state at {path}: {detail}")]
    Corrupted { path: PathBuf, detail: String },
    #[error("unsupported state schema version {found}, expected {expected}")]
    SchemaMismatch { found: u32, expected: u32 },
}

/// Handle to a project's `.cae` directory.
#[derive(Debug, Clone)]
pub struct Store {
    pub root: PathBuf,
}

impl Store {
    /// The `.cae` directory for a project directory.
    pub fn cae_dir(project_dir: &Path) -> PathBuf {
        project_dir.join(".cae")
    }

    pub fn open(project_dir: &Path) -> Self {
        Self {
            root: Self::cae_dir(project_dir),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub fn state_path(&self) -> PathBuf {
        self.path("state.json")
    }
    pub fn events_path(&self) -> PathBuf {
        self.path("events.jsonl")
    }
    pub fn config_path(&self) -> PathBuf {
        self.path("config.toml")
    }
    pub fn models_path(&self) -> PathBuf {
        self.path("models.toml")
    }
    pub fn handover_path(&self) -> PathBuf {
        self.path("handover.json")
    }
    pub fn controller_info_path(&self) -> PathBuf {
        self.path("controller.json")
    }
    pub fn checkpoints_dir(&self) -> PathBuf {
        self.path("checkpoints")
    }

    /// Ensure the directory skeleton exists (init; idempotent).
    pub fn ensure_layout(&self) -> Result<()> {
        fs::create_dir_all(&self.root).context("creating .cae directory")?;
        fs::create_dir_all(self.checkpoints_dir()).context("creating checkpoints directory")?;
        if !self.events_path().exists() {
            atomic_write(&self.events_path(), b"")?;
        }
        Ok(())
    }

    // -- state.json ---------------------------------------------------------

    /// Load the authoritative state. Fails with [`StoreError::Corrupted`] on
    /// parse errors; the caller decides whether to [`Store::recover_state`].
    pub fn load_state(&self) -> std::result::Result<RuntimeState, StoreError> {
        let path = self.state_path();
        let text = fs::read_to_string(&path).map_err(|e| StoreError::Io {
            path: path.clone(),
            source: e,
        })?;
        let parsed: RuntimeState =
            serde_json::from_str(&text).map_err(|e| StoreError::Corrupted {
                path,
                detail: e.to_string(),
            })?;
        if parsed.version != STATE_SCHEMA_VERSION {
            return Err(StoreError::SchemaMismatch {
                found: parsed.version,
                expected: STATE_SCHEMA_VERSION,
            });
        }
        Ok(parsed)
    }

    /// Persist state atomically.
    pub fn save_state(&self, state: &RuntimeState) -> Result<()> {
        let text = serde_json::to_string_pretty(state)?;
        atomic_write(&self.state_path(), text.as_bytes()).context("writing state.json")
    }

    /// Recovery from corrupted state: move the bad file aside (timestamped
    /// backup) and return a fresh INACTIVE state. The caller must log an
    /// event recording the recovery.
    pub fn recover_state(&self, controller: ControllerInfo) -> Result<RuntimeState> {
        let path = self.state_path();
        let backup = self
            .root
            .join(format!("state.json.corrupt-{}", utc_stamp()));
        if path.exists() {
            fs::rename(&path, &backup)
                .with_context(|| format!("backing up corrupted state to {backup:?}"))?;
        }
        let fresh = RuntimeState::new_inactive(controller);
        self.save_state(&fresh)?;
        Ok(fresh)
    }

    // -- events.jsonl -------------------------------------------------------

    /// Append one event; returns its sequence number.
    ///
    /// Sequence numbers are assigned by reading the last line. The controller
    /// is the only routine writer; the CLI appends only when no controller is
    /// running (documented limitation for concurrent writers).
    pub fn append_event(
        &self,
        kind: &str,
        message: &str,
        data: Option<serde_json::Value>,
    ) -> Result<u64> {
        let (last_seq, _) = self.events_stats()?;
        let event = cae_protocol::messages::LogEvent {
            seq: last_seq + 1,
            at: now_rfc3339(),
            kind: kind.to_string(),
            message: message.to_string(),
            data,
        };
        let mut line = serde_json::to_string(&event)?;
        line.push('\n');
        let path = self.events_path();
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)?;
        file.write_all(line.as_bytes())?;
        file.flush()?;
        // Rotation: cap the file size by rewriting with the newest tail.
        const MAX_EVENTS: u64 = 5000;
        if last_seq + 1 > MAX_EVENTS {
            self.rotate_events(MAX_EVENTS / 2)?;
        }
        Ok(event.seq)
    }

    fn events_stats(&self) -> Result<(u64, u64)> {
        let path = self.events_path();
        if !path.exists() {
            return Ok((0, 0));
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        let mut last_seq = 0;
        let mut count = 0;
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            count += 1;
            if let Ok(ev) = serde_json::from_str::<cae_protocol::messages::LogEvent>(line) {
                last_seq = last_seq.max(ev.seq);
            }
        }
        Ok((last_seq, count))
    }

    fn rotate_events(&self, keep: u64) -> Result<()> {
        let (last_seq, _) = self.events_stats()?;
        if last_seq <= keep {
            return Ok(());
        }
        let text = fs::read_to_string(self.events_path())?;
        let mut kept: Vec<String> = Vec::new();
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(ev) = serde_json::from_str::<cae_protocol::messages::LogEvent>(line) {
                if ev.seq > last_seq - keep {
                    kept.push(line.to_string());
                }
            }
        }
        let mut out = kept.join("\n");
        out.push('\n');
        atomic_write(&self.events_path(), out.as_bytes())
    }

    /// Read events (newest last), optionally only those with `seq > after_seq`,
    /// limited to the last `limit` events (0 = all).
    pub fn read_events(
        &self,
        limit: u32,
        after_seq: u64,
    ) -> Result<Vec<cae_protocol::messages::LogEvent>> {
        let path = self.events_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let text = fs::read_to_string(&path)?;
        let mut events: Vec<cae_protocol::messages::LogEvent> = Vec::new();
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<cae_protocol::messages::LogEvent>(line) {
                Ok(ev) if ev.seq > after_seq => events.push(ev),
                Ok(_) => {}
                Err(_) => continue, // skip torn/corrupt lines rather than fail
            }
        }
        if limit > 0 && events.len() as u32 > limit {
            let skip = events.len() - limit as usize;
            events = events.split_off(skip);
        }
        Ok(events)
    }

    // -- controller.json ----------------------------------------------------

    pub fn write_controller_info(&self, info: &ControllerInfo) -> Result<()> {
        let text = serde_json::to_string_pretty(info)?;
        atomic_write(&self.controller_info_path(), text.as_bytes())
    }

    pub fn read_controller_info(&self) -> Option<ControllerInfo> {
        let text = fs::read_to_string(self.controller_info_path()).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn clear_controller_info(&self) {
        let _ = fs::remove_file(self.controller_info_path());
    }

    // -- checkpoints ----------------------------------------------------------

    pub fn write_checkpoint(&self, name: &str, value: &serde_json::Value) -> Result<()> {
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = self.checkpoints_dir().join(format!("{safe}.json"));
        let text = serde_json::to_string_pretty(value)?;
        atomic_write(&path, text.as_bytes())
    }

    pub fn read_checkpoint(&self, name: &str) -> Option<serde_json::Value> {
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let text = fs::read_to_string(self.checkpoints_dir().join(format!("{safe}.json"))).ok()?;
        serde_json::from_str(&text).ok()
    }

    // -- handover -------------------------------------------------------------

    pub fn load_handover(&self) -> Option<Handover> {
        let text = fs::read_to_string(self.handover_path()).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save_handover(&self, handover: &Handover) -> Result<()> {
        let text = serde_json::to_string_pretty(handover)?;
        atomic_write(&self.handover_path(), text.as_bytes())
    }
}

/// The model handover document (`handover.json`), persisted before a model
/// switch so the incoming model can continue through project state rather than
/// shared conversation memory.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Handover {
    pub from_model: Option<ModelRef>,
    pub to_model: Option<ModelRef>,
    pub requested_at: String,
    pub project_objective: String,
    pub last_completed_task: Option<String>,
    pub next_incomplete_task: Option<String>,
    pub architectural_decisions: Vec<String>,
    pub implementation_decisions: Vec<String>,
    pub files_modified: Vec<String>,
    pub testing_results: Vec<String>,
    pub outstanding_issues: Vec<String>,
    pub known_technical_debt: Vec<String>,
    pub execution_state: String,
    pub extra_notes: Vec<String>,
}

/// Write `bytes` to `path` atomically: temp file in the same directory, then
/// rename. On Windows, rename-over-existing fails, so the destination is
/// removed first and the rename retried briefly (single-writer assumption).
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension({
        let mut ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default();
        if ext.is_empty() {
            ext = "tmp".to_string();
        }
        format!("{ext}.tmp")
    });
    fs::write(&tmp, bytes).with_context(|| format!("writing temp file {}", tmp.display()))?;
    commit_rename(&tmp, path)
}

#[cfg(windows)]
fn commit_rename(tmp: &Path, dst: &Path) -> Result<()> {
    // Windows cannot rename over an existing file: remove the destination and
    // retry briefly. On final failure the temp file is kept for inspection.
    let mut last_err = None;
    for attempt in 0..20 {
        match fs::rename(tmp, dst) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                let _ = fs::remove_file(dst);
                std::thread::sleep(Duration::from_millis(5 * (attempt + 1)));
            }
        }
    }
    Err(anyhow::Error::new(last_err.unwrap()).context(format!(
        "committing rename to {} (temp file kept at {})",
        dst.display(),
        tmp.display()
    )))
}

#[cfg(not(windows))]
fn commit_rename(tmp: &Path, dst: &Path) -> Result<()> {
    fs::rename(tmp, dst)?;
    Ok(())
}

fn utc_stamp() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("cae-store-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_controller() -> ControllerInfo {
        ControllerInfo {
            pid: 4242,
            port: 0,
            token: "t".into(),
            started_at: now_rfc3339(),
            controller_version: "test".into(),
        }
    }

    #[test]
    fn layout_is_created_idempotently() {
        let dir = tempdir("layout");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        store.ensure_layout().unwrap();
        assert!(store.root.is_dir());
        assert!(store.checkpoints_dir().is_dir());
        assert!(store.events_path().exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn state_round_trip() {
        let dir = tempdir("state");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        let mut s = RuntimeState::new_inactive(test_controller());
        s.current_task = Some("T-004".into());
        s.blockers.push(Blocker {
            id: "b1".into(),
            kind: "limit".into(),
            reason: "max continuations".into(),
            task: Some("T-004".into()),
            raised_at: now_rfc3339(),
        });
        store.save_state(&s).unwrap();
        let loaded = store.load_state().unwrap();
        assert_eq!(loaded.state, ExecutionState::Inactive);
        assert_eq!(loaded.current_task.as_deref(), Some("T-004"));
        assert_eq!(loaded.blockers.len(), 1);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn corrupted_state_is_detected_and_recoverable() {
        let dir = tempdir("corrupt");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        fs::write(store.state_path(), b"{not json!!").unwrap();
        let err = store.load_state().unwrap_err();
        assert!(matches!(err, StoreError::Corrupted { .. }), "{err:?}");

        let recovered = store.recover_state(test_controller()).unwrap();
        assert_eq!(recovered.state, ExecutionState::Inactive);
        // Backup exists, fresh state loads.
        assert!(store.load_state().is_ok());
        let backups = fs::read_dir(&store.root)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("state.json.corrupt-")
            })
            .count();
        assert_eq!(backups, 1);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn schema_mismatch_is_detected() {
        let dir = tempdir("schema");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        let mut s = RuntimeState::new_inactive(test_controller());
        s.version = 999;
        store.save_state(&s).unwrap();
        let err = store.load_state().unwrap_err();
        assert!(
            matches!(err, StoreError::SchemaMismatch { found: 999, .. }),
            "{err:?}"
        );
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn events_append_read_and_filter() {
        let dir = tempdir("events");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        let s1 = store.append_event("state", "a", None).unwrap();
        let s2 = store
            .append_event("state", "b", Some(serde_json::json!({"x": 1})))
            .unwrap();
        let s3 = store.append_event("command", "c", None).unwrap();
        assert_eq!((s1, s2, s3), (1, 2, 3));

        let all = store.read_events(0, 0).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[1].message, "b");
        assert_eq!(all[1].data.clone().unwrap()["x"], 1);

        let limited = store.read_events(2, 0).unwrap();
        assert_eq!(limited.len(), 2);
        assert_eq!(limited[0].seq, 2);

        let after = store.read_events(0, 2).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].seq, 3);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn events_rotate_at_cap() {
        let dir = tempdir("rotate");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        for i in 0..5005 {
            store.append_event("spam", &i.to_string(), None).unwrap();
        }
        let all = store.read_events(0, 0).unwrap();
        assert!(all.len() <= 2600, "expected rotation, got {}", all.len());
        assert!(all.last().unwrap().seq >= 5005);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn torn_last_line_is_skipped_not_fatal() {
        let dir = tempdir("torn");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        store.append_event("a", "one", None).unwrap();
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(store.events_path())
            .unwrap();
        f.write_all(b"{\"seq\":2,\"at\":\"x\",\"kind\":\"trun")
            .unwrap(); // no newline, truncated
        let events = store.read_events(0, 0).unwrap();
        assert_eq!(events.len(), 1);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn controller_info_round_trip() {
        let dir = tempdir("ctlinfo");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        assert!(store.read_controller_info().is_none());
        let info = test_controller();
        store.write_controller_info(&info).unwrap();
        assert_eq!(store.read_controller_info().unwrap(), info);
        store.clear_controller_info();
        assert!(store.read_controller_info().is_none());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn checkpoints_round_trip_and_names_are_sanitized() {
        let dir = tempdir("checkpoints");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        let v = serde_json::json!({"task": "T-9", "ok": true});
        store.write_checkpoint("pre/switch ../evil", &v).unwrap();
        assert_eq!(store.read_checkpoint("pre/switch ../evil").unwrap(), v);
        assert!(store.read_checkpoint("missing").is_none());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn handover_round_trip() {
        let dir = tempdir("handover");
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        let h = Handover {
            project_objective: "build CAE".into(),
            next_incomplete_task: Some("T-014".into()),
            execution_state: "RUNNING".into(),
            ..Default::default()
        };
        store.save_handover(&h).unwrap();
        let loaded = store.load_handover().unwrap();
        assert_eq!(loaded.project_objective, "build CAE");
        assert_eq!(loaded.next_incomplete_task.as_deref(), Some("T-014"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn atomic_write_replaces_existing() {
        let dir = tempdir("atomic");
        let p = dir.join("f.json");
        atomic_write(&p, b"first").unwrap();
        atomic_write(&p, b"second").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"second");
        // No leftover temp files.
        let temps = fs::read_dir(&dir).unwrap().filter(|e| {
            e.as_ref()
                .map(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
                .unwrap_or(false)
        });
        assert_eq!(temps.count(), 0);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn content_hash_is_stable_and_sensitive() {
        let a = content_hash("- [ ] T-001 do thing");
        let b = content_hash("- [ ] T-001 do thing");
        let c = content_hash("- [x] T-001 do thing");
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
