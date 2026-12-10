//! Operator connection: the CLI side of the controller interface.
//!
//! Reads `.cae/controller.json` (port + token), dials the loopback controller,
//! authenticates with `ctl.auth`, and issues `ctl.*` calls. Shared by every
//! command that talks to a running controller.

use std::net::SocketAddr;
use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::Value;

use cae_core::gateway::{self, Connection};
use cae_core::store::Store;

/// A connected, authenticated controller operator.
pub struct Operator {
    conn: Connection,
    rx: std::sync::mpsc::Receiver<cae_core::gateway::InboxMsg>,
    timeout: Duration,
}

impl Operator {
    /// Read the controller info for `project`, dial it and authenticate.
    pub fn connect(project: &Path, timeout: Duration) -> Result<Self> {
        let store = Store::open(project);
        let info = store.read_controller_info().with_context(|| {
            format!(
                "no CAE controller info at {} — run `cae init` and `cae start` first",
                store.root.display()
            )
        })?;
        let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
        let (conn, rx) = gateway::dial(addr)
            .with_context(|| format!("connecting to the CAE controller at {addr}"))?;
        let op = Self { conn, rx, timeout };
        let _authorized: Value = op
            .call("ctl.auth", serde_json::json!({ "token": info.token }))
            .context("controller authentication failed")?;
        Ok(op)
    }

    /// Issue a `ctl.*` call and return the raw result.
    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        gateway::call(&self.conn, &self.rx, method, params, self.timeout)
    }

    /// Issue a `ctl.*` call and deserialize the typed result.
    pub fn call_typed<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
    ) -> Result<T> {
        gateway::call_typed(&self.conn, &self.rx, method, params, self.timeout)
    }
}

/// True when a controller is running for this project: `controller.json`
/// exists and its recorded port accepts a connection.
pub fn controller_running(project: &Path) -> bool {
    let store = Store::open(project);
    match store.read_controller_info() {
        Some(info) if info.port > 0 => {
            let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
            gateway::dial(addr).is_ok()
        }
        _ => false,
    }
}

/// Wait until a controller for `project` is reachable. Also watches `child`
/// (when given) so a controller that dies during startup fails fast instead
/// of timing out.
pub fn wait_for_controller(
    project: &Path,
    mut child: Option<&mut Child>,
    timeout: Duration,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if controller_running(project) {
            return Ok(());
        }
        if let Some(child) = child.as_mut() {
            if let Some(status) = child
                .try_wait()
                .context("checking the controller process")?
            {
                bail!("controller exited before becoming ready: {status}");
            }
        }
        if Instant::now() >= deadline {
            bail!(
                "controller did not become ready within {} seconds",
                timeout.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Best-effort `ctl.shutdown` (used for cleanup; failures are ignored).
pub fn try_shutdown(project: &Path, timeout: Duration) {
    if let Ok(op) = Operator::connect(project, timeout) {
        let _ = op.call("ctl.shutdown", serde_json::json!({}));
    }
}
