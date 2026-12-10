//! Integration tests for the reporting and switch-control commands (T-022):
//! `cae status`, `cae models`, `cae switch`, `cae cancel-switch`,
//! `cae clients`, `cae logs` — live (controller running) and offline
//! (persisted state) paths, plus `--json` machine-readable output.

mod common;

use std::time::Duration;

use common::{init_project, kill_controller, run_cae, shutdown_controller, start, ControllerGuard};
use serde_json::Value;

fn json_of(out: &common::CaOutput) -> Value {
    serde_json::from_str(&out.stdout)
        .unwrap_or_else(|e| panic!("valid JSON on stdout ({e}): {}", out.stdout))
}

fn state_json(dir: &std::path::Path) -> Value {
    let text = std::fs::read_to_string(dir.join(".cae/state.json")).expect("state.json");
    serde_json::from_str(&text).unwrap()
}

#[test]
fn status_on_uninitialized_project_reports_none() {
    let dir = common::temp_project("report-uninit");
    let out = run_cae(&dir, &["status"]);
    assert_eq!(out.code, 0);
    assert!(out.stdout.contains("has not been initialized"));

    let v = json_of(&run_cae(&dir, &["--json", "status"]));
    assert_eq!(v["source"], "none");
    assert!(v["status"].is_null());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn status_after_init_but_never_started() {
    let dir = common::temp_project("report-never");
    init_project(&dir);
    let v = json_of(&run_cae(&dir, &["--json", "status"]));
    assert_eq!(v["source"], "none");
    assert!(v["note"].as_str().unwrap().contains("never been started"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn status_live_reports_running() {
    let dir = common::temp_project("report-live");
    init_project(&dir);
    let _guard = ControllerGuard { dir: dir.clone() };
    assert_eq!(start(&dir), 0);

    let v = json_of(&run_cae(&dir, &["--json", "status"]));
    assert_eq!(v["source"], "live");
    assert_eq!(v["status"]["state"], "RUNNING");
    assert_eq!(v["status"]["tasks_total"], 2);
    assert_eq!(v["status"]["tasks_done"], 0);
    assert_eq!(v["status"]["next_task"], "T-001");

    let human = run_cae(&dir, &["status"]);
    assert!(human.stdout.contains("CAE status: RUNNING"));
    assert!(human.stdout.contains("0 of 2 complete"));
    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn status_offline_falls_back_to_persisted_state() {
    let dir = common::temp_project("report-persisted");
    init_project(&dir);
    let _guard = ControllerGuard { dir: dir.clone() };
    assert_eq!(start(&dir), 0);
    // Graceful shutdown keeps state RUNNING but releases the controller.
    shutdown_controller(&dir);

    let v = json_of(&run_cae(&dir, &["--json", "status"]));
    assert_eq!(v["source"], "persisted");
    assert_eq!(v["status"]["state"], "RUNNING");
    assert_eq!(v["status"]["tasks_total"], 2);
    assert!(v["note"]
        .as_str()
        .unwrap()
        .contains("controller is not running"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn models_offline_lists_seeded_registry_with_unknown_availability() {
    let dir = common::temp_project("report-models");
    init_project(&dir);

    let v = json_of(&run_cae(&dir, &["--json", "models"]));
    assert_eq!(v["source"], "persisted");
    let r = &v["result"];
    assert_eq!(r["availability_checked"], false);
    let models = r["models"].as_array().unwrap();
    assert_eq!(models.len(), 3);
    let q8 = models
        .iter()
        .find(|m| m["alias"] == "Qwen4_Q8")
        .expect("Qwen4_Q8 seeded");
    // Never checked => unknown (null), not "false".
    assert!(q8["available"].is_null());
    assert!(r["active"].is_null());
    assert!(r["pending_switch"].is_null());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn models_live_without_client() {
    let dir = common::temp_project("report-models-live");
    init_project(&dir);
    let _guard = ControllerGuard { dir: dir.clone() };
    assert_eq!(start(&dir), 0);

    let v = json_of(&run_cae(&dir, &["--json", "models"]));
    assert_eq!(v["source"], "live");
    assert_eq!(v["result"]["models"].as_array().unwrap().len(), 3);
    // No client connected: the controller cannot check availability.
    assert_eq!(v["result"]["availability_checked"], false);
    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn clients_reports_none_offline_and_live() {
    let dir = common::temp_project("report-clients");
    init_project(&dir);

    let v = json_of(&run_cae(&dir, &["--json", "clients"]));
    assert_eq!(v["result"]["connected"].as_array().unwrap().len(), 0);
    assert!(v["result"]["last_known"].is_null());

    let _guard = ControllerGuard { dir: dir.clone() };
    assert_eq!(start(&dir), 0);
    let v = json_of(&run_cae(&dir, &["--json", "clients"]));
    assert_eq!(v["source"], "live");
    assert_eq!(v["result"]["connected"].as_array().unwrap().len(), 0);
    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn logs_reads_event_file_with_limit_and_seq_filter() {
    let dir = common::temp_project("report-logs");
    init_project(&dir); // records an init event

    let full = json_of(&run_cae(&dir, &["--json", "logs"]));
    let n_all = full["result"]["events"].as_array().unwrap().len();
    assert!(n_all >= 1, "init event recorded");
    let last_seq = full["result"]["last_seq"].as_u64().unwrap();
    assert!(last_seq >= n_all as u64);

    let limited = json_of(&run_cae(&dir, &["--json", "logs", "--limit", "1"]));
    assert_eq!(limited["result"]["events"].as_array().unwrap().len(), 1);

    let seq = last_seq.to_string();
    let after = json_of(&run_cae(&dir, &["--json", "logs", "--after-seq", &seq]));
    assert_eq!(after["result"]["events"].as_array().unwrap().len(), 0);
    assert_eq!(after["result"]["last_seq"], last_seq);

    let human = run_cae(&dir, &["logs"]);
    assert_eq!(human.code, 0);
    assert!(human.stdout.contains("CAE logs"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn switch_without_controller_is_refused() {
    let dir = common::temp_project("report-switch-noc");
    init_project(&dir);
    let out = run_cae(&dir, &["switch", "Qwen4_Q8"]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("cae start"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn switch_live_queues_then_cancel_switch_clears_it() {
    let dir = common::temp_project("report-switch-live");
    init_project(&dir);
    let _guard = ControllerGuard { dir: dir.clone() };
    assert_eq!(start(&dir), 0);

    let v = json_of(&run_cae(&dir, &["--json", "switch", "Qwen4_Q8"]));
    assert_eq!(v["switched"], true);
    assert_eq!(v["result"]["pending"], true);
    let sv = state_json(&dir);
    assert_eq!(sv["pending_switch"]["model_id"], "Qwen4-35B-A3B-UD-Q8_K_XL");

    // The pending switch is visible in `cae models`.
    let m = json_of(&run_cae(&dir, &["--json", "models"]));
    assert_eq!(
        m["result"]["pending_switch"]["model_id"],
        "Qwen4-35B-A3B-UD-Q8_K_XL"
    );

    let c = json_of(&run_cae(&dir, &["--json", "cancel-switch"]));
    assert_eq!(c["cancelled"], true);
    let sv2 = state_json(&dir);
    assert!(sv2["pending_switch"].is_null());
    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn switch_unknown_alias_surfaces_rpc_error() {
    let dir = common::temp_project("report-switch-unknown");
    init_project(&dir);
    let _guard = ControllerGuard { dir: dir.clone() };
    assert_eq!(start(&dir), 0);

    let out = run_cae(&dir, &["switch", "Nope_X9"]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("not in registry"));
    // Nothing was queued.
    let sv = state_json(&dir);
    assert!(sv["pending_switch"].is_null());
    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cancel_switch_dead_controller_records_cancellation() {
    let dir = common::temp_project("report-cancel-dead");
    init_project(&dir);
    assert_eq!(start(&dir), 0);
    // Panic-path insurance: if this test fails before the controller is
    // killed below, the guard shuts it down (controller.json still intact).
    let _guard = ControllerGuard { dir: dir.clone() };
    let v = json_of(&run_cae(&dir, &["--json", "switch", "Qwen4_Q8"]));
    assert_eq!(v["switched"], true);

    // The controller dies with a pending switch persisted.
    kill_controller(&dir);
    assert!(!cae_cli::operator::controller_running(&dir));

    // A temporary controller must record the cancellation durably.
    let c = json_of(&run_cae(&dir, &["--json", "cancel-switch"]));
    assert_eq!(c["cancelled"], true);
    assert_eq!(c["spawned_controller"], true);
    assert!(
        common::wait_until_stopped(&dir, Duration::from_secs(15)),
        "temporary controller did not shut down"
    );
    let sv = state_json(&dir);
    assert!(sv["pending_switch"].is_null());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cancel_switch_without_pending_is_noop() {
    let dir = common::temp_project("report-cancel-noop");
    init_project(&dir);
    let out = run_cae(&dir, &["cancel-switch"]);
    assert_eq!(out.code, 0);
    assert!(out.stdout.contains("no pending switch"));
    std::fs::remove_dir_all(&dir).ok();
}
