//! Integration tests for `cae stop` / `cae halt` (T-021).
//!
//! These drive the real binary and cover both worlds: the controller
//! running (commands delivered over RPC) and the controller not running
//! (no-op when execution already settled; a temporary controller spawned
//! to record the request when the persisted state says execution was
//! active — the "controller died" case).

mod common;

use std::time::Duration;

use common::{
    init_project, kill_controller, run_cae, shutdown_controller, start, state_name, temp_project,
    wait_until_stopped, ControllerGuard,
};

#[test]
fn stop_and_halt_on_fresh_project_are_noops() {
    let dir = temp_project("fresh");
    init_project(&dir);
    // State is INACTIVE after init; no controller exists.
    let out = run_cae(&dir, &["stop"]);
    assert_eq!(out.code, 0, "stop on a settled project: {}", out.stderr);
    assert!(
        out.stdout.contains("never been started"),
        "stdout: {}",
        out.stdout
    );
    assert!(
        out.stdout.contains("nothing to stop"),
        "stdout: {}",
        out.stdout
    );
    let out = run_cae(&dir, &["halt"]);
    assert_eq!(out.code, 0, "halt on a settled project: {}", out.stderr);
    assert!(
        out.stdout.contains("nothing to halt"),
        "stdout: {}",
        out.stdout
    );
    // Neither command spawned a controller; the project is still fresh
    // (init does not create state.json — the controller does on first run).
    assert!(!dir.join(".cae/controller.json").exists());
    assert!(!dir.join(".cae/state.json").exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn stop_and_halt_on_uninitialized_project_are_noops() {
    let dir = temp_project("uninit");
    // No init at all: CAE has never run here.
    let out = run_cae(&dir, &["stop"]);
    assert_eq!(out.code, 0, "stop without CAE state: {}", out.stderr);
    assert!(
        out.stdout.contains("has not been run"),
        "stdout: {}",
        out.stdout
    );
    let out = run_cae(&dir, &["halt"]);
    assert_eq!(out.code, 0);
    assert!(out.stdout.contains("has not been run"));
    // Nothing was created by the no-op.
    assert!(!dir.join(".cae").join("state.json").exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn stop_running_controller_completes_gracefully() {
    let dir = temp_project("stop");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    let _guard = ControllerGuard { dir: dir.clone() };
    assert_eq!(state_name(&dir), "RUNNING");

    let out = run_cae(&dir, &["stop"]);
    assert_eq!(out.code, 0, "stop delivered: {}", out.stderr);
    assert!(out.stdout.contains("CAE stop"), "stdout: {}", out.stdout);

    // No client is connected, so the stop completes immediately:
    // RUNNING -> INACTIVE, and the controller settles and exits on its own.
    assert_eq!(state_name(&dir), "INACTIVE");
    assert!(
        wait_until_stopped(&dir, Duration::from_secs(15)),
        "controller exited after stop"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn halt_running_controller_marks_halted() {
    let dir = temp_project("halt");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    let _guard = ControllerGuard { dir: dir.clone() };

    let out = run_cae(&dir, &["halt"]);
    assert_eq!(out.code, 0, "halt delivered: {}", out.stderr);
    assert!(out.stdout.contains("HALTED"), "stdout: {}", out.stdout);
    assert_eq!(state_name(&dir), "HALTED");
    // No client connected: there is no inference to cancel; the controller
    // settles (HALTED) and exits on its own.
    assert!(
        wait_until_stopped(&dir, Duration::from_secs(15)),
        "controller exited after halt"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn halt_json_mode_reports_the_result() {
    let dir = temp_project("halt-json");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    let _guard = ControllerGuard { dir: dir.clone() };

    let out = run_cae(&dir, &["--json", "halt"]);
    assert_eq!(out.code, 0, "halt --json: {}", out.stderr);
    let v: serde_json::Value = serde_json::from_str(&out.stdout).expect("json stdout");
    assert_eq!(v["halted"], true);
    assert_eq!(v["result"]["state"], "HALTED");
    assert!(wait_until_stopped(&dir, Duration::from_secs(15)));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn stop_with_dead_controller_spawns_temporary_controller() {
    let dir = temp_project("dead-stop");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    // Simulate a crash: the controller process dies, leaving the state at
    // RUNNING and a stale controller.json behind.
    kill_controller(&dir);
    assert!(!cae_cli::operator::controller_running(&dir));
    assert_eq!(state_name(&dir), "RUNNING");

    let out = run_cae(&dir, &["stop"]);
    assert_eq!(out.code, 0, "stop via temporary controller: {}", out.stderr);
    assert!(
        out.stdout.contains("temporary controller"),
        "stdout: {}",
        out.stdout
    );

    // The temporary controller recorded the stop (RUNNING -> INACTIVE),
    // then shut down: nothing lingers.
    assert_eq!(state_name(&dir), "INACTIVE");
    assert!(
        wait_until_stopped(&dir, Duration::from_secs(15)),
        "temporary controller exited"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn halt_with_dead_controller_records_halt() {
    let dir = temp_project("dead-halt");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    kill_controller(&dir);
    assert_eq!(state_name(&dir), "RUNNING");

    let out = run_cae(&dir, &["halt"]);
    assert_eq!(out.code, 0, "halt via temporary controller: {}", out.stderr);
    assert!(
        out.stdout.contains("temporary controller"),
        "stdout: {}",
        out.stdout
    );
    assert_eq!(state_name(&dir), "HALTED");
    assert!(
        wait_until_stopped(&dir, Duration::from_secs(15)),
        "temporary controller exited"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn halt_after_graceful_stop_is_noop() {
    let dir = temp_project("halt-after-stop");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    let _guard = ControllerGuard { dir: dir.clone() };

    let out = run_cae(&dir, &["stop"]);
    assert_eq!(out.code, 0);
    assert!(wait_until_stopped(&dir, Duration::from_secs(15)));

    // State is settled (INACTIVE) and no controller runs: halt is a no-op.
    let out = run_cae(&dir, &["halt"]);
    assert_eq!(out.code, 0, "halt after stop: {}", out.stderr);
    assert!(
        out.stdout.contains("nothing to halt"),
        "stdout: {}",
        out.stdout
    );
    assert!(!cae_cli::operator::controller_running(&dir));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn stop_then_start_resumes_after_graceful_stop() {
    let dir = temp_project("stop-resume");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    let guard1 = ControllerGuard { dir: dir.clone() };

    let out = run_cae(&dir, &["stop"]);
    assert_eq!(out.code, 0);
    assert_eq!(state_name(&dir), "INACTIVE");
    assert!(wait_until_stopped(&dir, Duration::from_secs(15)));
    drop(guard1);

    // The explicit start after a stop resumes the run.
    assert_eq!(start(&dir), 0);
    let _guard2 = ControllerGuard { dir: dir.clone() };
    assert_eq!(state_name(&dir), "RUNNING");

    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}
