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

/// How long to wait for a freshly spawned controller to become ready.
pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);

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

/// Spawn `cae --project <dir> __controller` detached from this process.
/// The returned `Child` handle is only useful for detecting early exit;
/// dropping it does not affect the detached process (std never kills on
/// drop).
pub fn spawn_detached(exe: &Path, project: &Path) -> Result<Child> {
    // Before spawning: stop this process's standard handles from leaking
    // into the detached child (see the function's doc comment).
    #[cfg(windows)]
    clear_inheritable_std_handles();
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--project")
        .arg(project)
        .arg("__controller")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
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

/// Clear the inherit flag from this process's standard handles.
///
/// Windows `CreateProcess` with `bInheritHandles = TRUE` (which Rust's
/// `Command` uses to pass stdio to children) passes *every* inheritable
/// handle in the parent's table to the child — including handles this
/// process only inherited from its own spawner. When `cae start` itself
/// runs inside a pipeline (`cae start | other-tool`, or any tool that
/// captures output), its stdout is such an inheritable pipe handle; the
/// detached controller would inherit it (unused, since its stdio is NUL,
/// but open) and keep the pipe alive. The spawner's pipeline then never
/// sees EOF and hangs until the controller exits. Clearing the flag on the
/// three standard handles stops the leak.
#[cfg(windows)]
fn clear_inheritable_std_handles() {
    use std::os::windows::io::AsRawHandle;

    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetHandleInformation(handle: *mut core::ffi::c_void, mask: u32, flags: u32) -> i32;
    }

    unsafe {
        for h in [
            std::io::stdin().as_raw_handle(),
            std::io::stdout().as_raw_handle(),
            std::io::stderr().as_raw_handle(),
        ] {
            SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
        }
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
