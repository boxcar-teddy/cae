//! Integration tests for `cae doctor` (T-023): local and live diagnosis,
//! meaningful exit codes (0 ok / 1 warnings / 2 failures), `--json` output.

mod common;

use std::time::Duration;

use common::{
    init_full_project, kill_controller, run_cae, shutdown_controller, start, temp_project,
    ControllerGuard,
};
use serde_json::Value;

fn json_of(out: &common::CaOutput) -> Value {
    serde_json::from_str(&out.stdout)
        .unwrap_or_else(|e| panic!("valid JSON on stdout ({e}): {}", out.stdout))
}

fn check<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("check {name:?} missing in: {v}"))
}

#[test]
fn doctor_uninitialized_project_warns_and_exits_1() {
    let dir = temp_project("doctor-uninit");
    let out = run_cae(&dir, &["doctor"]);
    assert_eq!(out.code, 1, "warnings exit 1: {}", out.stdout);
    assert!(out.stdout.contains("CAE doctor"));

    let v = json_of(&run_cae(&dir, &["--json", "doctor"]));
    assert_eq!(v["source"], "local");
    assert_eq!(v["ok"], true, "no failures");
    assert_eq!(v["exit_code"], 1);
    assert_eq!(check(&v, "config")["status"], "warn");
    assert_eq!(check(&v, "model_registry")["status"], "warn");
    assert_eq!(check(&v, "runtime_state")["status"], "pass");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn doctor_healthy_never_started_project_passes_and_exits_0() {
    let dir = temp_project("doctor-healthy");
    init_full_project(&dir);
    let out = run_cae(&dir, &["doctor"]);
    assert_eq!(out.code, 0, "healthy project exits 0: {}", out.stdout);
    assert!(out.stdout.contains("OK"));

    let v = json_of(&run_cae(&dir, &["--json", "doctor"]));
    assert_eq!(v["exit_code"], 0);
    for name in [
        "config",
        "model_registry",
        "runtime_state",
        "agents_file",
        "cae_file",
        "tasks_file",
        "progress_file",
        "task_list",
        "controller",
    ] {
        assert_eq!(check(&v, name)["status"], "pass", "{name}: {v}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn doctor_live_without_client_warns_and_exits_1() {
    let dir = temp_project("doctor-live");
    init_full_project(&dir);
    let _guard = ControllerGuard { dir: dir.clone() };
    assert_eq!(start(&dir), 0);

    let out = run_cae(&dir, &["doctor"]);
    assert_eq!(out.code, 1, "no client => warnings: {}", out.stdout);

    let v = json_of(&run_cae(&dir, &["--json", "doctor"]));
    assert_eq!(v["source"], "live");
    assert_eq!(v["exit_code"], 1);
    assert_eq!(check(&v, "controller")["status"], "pass");
    assert!(check(&v, "controller")["detail"]
        .as_str()
        .unwrap()
        .contains("listening"));
    assert_eq!(check(&v, "client")["status"], "warn");
    assert_eq!(check(&v, "protocol")["status"], "warn");
    assert_eq!(check(&v, "capabilities")["status"], "warn");
    assert_eq!(check(&v, "state_consistency")["status"], "warn");
    // No client => registry_vs_client is not verifiable, so not present.
    assert!(v["checks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["name"] != "registry_vs_client"));

    shutdown_controller(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn doctor_settled_project_without_controller_is_healthy() {
    let dir = temp_project("doctor-settled");
    init_full_project(&dir);
    let _guard = ControllerGuard { dir: dir.clone() };
    assert_eq!(start(&dir), 0);
    // Graceful stop: the controller settles at INACTIVE and exits on its own.
    let out = run_cae(&dir, &["stop"]);
    assert_eq!(out.code, 0);
    assert!(
        common::wait_until_stopped(&dir, Duration::from_secs(15)),
        "controller should exit after settling at INACTIVE"
    );

    // Offline now: settled state => controller absence is expected, exit 0.
    let v = json_of(&run_cae(&dir, &["--json", "doctor"]));
    assert_eq!(v["source"], "local");
    assert_eq!(check(&v, "runtime_state")["status"], "pass");
    assert_eq!(check(&v, "controller")["status"], "pass");
    assert!(check(&v, "controller")["detail"]
        .as_str()
        .unwrap()
        .contains("settled"));
    assert_eq!(v["exit_code"], 0);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn doctor_dead_controller_with_active_state_warns() {
    let dir = temp_project("doctor-dead");
    init_full_project(&dir);
    assert_eq!(start(&dir), 0);
    let _guard = ControllerGuard { dir: dir.clone() };
    kill_controller(&dir);

    let out = run_cae(&dir, &["doctor"]);
    assert_eq!(out.code, 1);
    assert!(out.stdout.contains("may have crashed"));

    let v = json_of(&run_cae(&dir, &["--json", "doctor"]));
    assert_eq!(v["source"], "local");
    assert_eq!(check(&v, "controller")["status"], "warn");
    assert!(check(&v, "controller")["detail"]
        .as_str()
        .unwrap()
        .contains("RUNNING"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn doctor_corrupt_registry_fails_and_exits_2() {
    let dir = temp_project("doctor-bad-registry");
    init_full_project(&dir);
    // Duplicate alias: valid TOML, invalid registry.
    std::fs::write(
        dir.join(".cae/models.toml"),
        "\
[[models]]
alias = \"Qwen4_Q8\"
provider = \"ai-box\"
model_id = \"Qwen4-35B-A3B-UD-Q8_K_XL\"

[[models]]
alias = \"Qwen4_Q8\"
provider = \"ai-box\"
model_id = \"other\"
",
    )
    .unwrap();

    let out = run_cae(&dir, &["doctor"]);
    assert_eq!(out.code, 2, "failure exits 2: {}", out.stdout);

    let v = json_of(&run_cae(&dir, &["--json", "doctor"]));
    assert_eq!(v["ok"], false);
    assert_eq!(v["exit_code"], 2);
    assert_eq!(check(&v, "model_registry")["status"], "fail");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn doctor_corrupt_state_fails_and_exits_2() {
    let dir = temp_project("doctor-bad-state");
    init_full_project(&dir);
    std::fs::create_dir_all(dir.join(".cae")).unwrap();
    std::fs::write(dir.join(".cae/state.json"), "{ not json").unwrap();

    let out = run_cae(&dir, &["doctor"]);
    assert_eq!(out.code, 2, "failure exits 2: {}", out.stdout);

    let v = json_of(&run_cae(&dir, &["--json", "doctor"]));
    assert_eq!(check(&v, "runtime_state")["status"], "fail");
    assert_eq!(v["exit_code"], 2);
    std::fs::remove_dir_all(&dir).ok();
}
