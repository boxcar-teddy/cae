//! User configuration (`.cae/config.toml`).
//!
//! Configuration is separate from runtime state. Missing fields fall back to
//! defaults, so a minimal or older config file remains loadable.

use std::fs;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::store::Store;

/// Project file names CAE reads and writes (relative to the project root).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProjectFiles {
    pub tasks_file: String,
    pub agents_file: String,
    pub cae_file: String,
    pub progress_file: String,
}

impl Default for ProjectFiles {
    fn default() -> Self {
        Self {
            tasks_file: "TASKS.md".into(),
            agents_file: "AGENTS.md".into(),
            cae_file: "CAE.md".into(),
            progress_file: "PROGRESS.md".into(),
        }
    }
}

/// Execution limits protecting against runaway autonomous execution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Limits {
    /// Maximum continuations dispatched in one run.
    pub max_continuations: u32,
    /// Maximum wall-clock duration of one run, in seconds.
    pub max_duration_secs: u64,
    /// Consecutive failed execution turns before the run blocks.
    pub max_consecutive_failures: u32,
    /// Consecutive idle turns without task-level progress before blocking.
    pub max_no_progress: u32,
    /// Attempts allowed on a single task before it is treated as blocked.
    pub max_task_attempts: u32,
    /// How long to wait for a client cancellation result, in milliseconds.
    pub cancel_timeout_ms: u64,
    /// How long to wait for any client directive result, in milliseconds.
    pub directive_timeout_ms: u64,
    /// Controller decision-loop tick, in milliseconds.
    pub tick_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_continuations: 500,
            max_duration_secs: 4 * 3600,
            max_consecutive_failures: 3,
            max_no_progress: 4,
            max_task_attempts: 3,
            cancel_timeout_ms: 10_000,
            directive_timeout_ms: 30_000,
            tick_ms: 100,
        }
    }
}

/// Controller listener settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ControllerSettings {
    /// Always localhost; a non-loopback value is rejected at load.
    pub bind: String,
    /// 0 = ephemeral port chosen by the OS.
    pub port: u16,
}

impl Default for ControllerSettings {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1".into(),
            port: 0,
        }
    }
}

/// Full CAE configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Config {
    pub project: ProjectFiles,
    pub limits: Limits,
    pub controller: ControllerSettings,
    /// Extra instructions appended to every continuation prompt.
    pub continuation_prompt_extra: Option<String>,
}

impl Config {
    /// Validate semantic constraints that serde cannot express.
    pub fn validate(&self) -> Result<()> {
        if !is_loopback(&self.controller.bind) {
            anyhow::bail!(
                "controller.bind must be a loopback address (got {:?}); CAE never exposes a public network service",
                self.controller.bind
            );
        }
        Ok(())
    }
}

fn is_loopback(addr: &str) -> bool {
    matches!(addr, "127.0.0.1" | "localhost" | "::1") || addr.starts_with("127.")
}

/// Load config from the store, applying defaults for missing fields.
/// Returns `None` when the file does not exist (caller may seed defaults).
pub fn load_config(store: &Store) -> Result<Option<Config>> {
    let path = store.config_path();
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let cfg: Config =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    cfg.validate()?;
    Ok(Some(cfg))
}

/// Load config or defaults when absent (does not write the file).
pub fn load_config_or_default(store: &Store) -> Result<Config> {
    Ok(load_config(store)?.unwrap_or_default())
}

/// Persist config (atomically via the store layout).
pub fn save_config(store: &Store, cfg: &Config) -> Result<()> {
    cfg.validate()?;
    let text = toml::to_string_pretty(cfg)?;
    crate::store::atomic_write(&store.config_path(), text.as_bytes()).context("writing config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let c = Config::default();
        assert_eq!(c.project.tasks_file, "TASKS.md");
        assert!(c.limits.max_continuations > 0);
        assert_eq!(c.controller.bind, "127.0.0.1");
        assert_eq!(c.controller.port, 0);
        c.validate().unwrap();
    }

    #[test]
    fn partial_toml_gets_defaults() {
        let text = r#"
[limits]
max_continuations = 10
"#;
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.limits.max_continuations, 10);
        assert_eq!(
            cfg.limits.max_no_progress,
            Limits::default().max_no_progress
        );
        assert_eq!(cfg.project.tasks_file, "TASKS.md");
    }

    #[test]
    fn non_loopback_bind_is_rejected() {
        let mut cfg = Config::default();
        cfg.controller.bind = "0.0.0.0".into();
        assert!(cfg.validate().is_err());
        cfg.controller.bind = "10.0.0.5".into();
        assert!(cfg.validate().is_err());
        cfg.controller.bind = "127.0.0.7".into();
        assert!(cfg.validate().is_ok());
        cfg.controller.bind = "::1".into();
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn config_round_trip_through_store() {
        let dir = std::env::temp_dir().join(format!("cae-config-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = Store::open(&dir);
        store.ensure_layout().unwrap();
        assert!(load_config(&store).unwrap().is_none());
        let mut cfg = Config::default();
        cfg.limits.max_task_attempts = 5;
        cfg.continuation_prompt_extra = Some("be careful".into());
        save_config(&store, &cfg).unwrap();
        let loaded = load_config(&store).unwrap().unwrap();
        assert_eq!(loaded.limits.max_task_attempts, 5);
        assert_eq!(
            loaded.continuation_prompt_extra.as_deref(),
            Some("be careful")
        );
        fs::remove_dir_all(&dir).ok();
    }
}
