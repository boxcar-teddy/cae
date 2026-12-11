//! Integration tests for the CLI exit-code and output conventions (T-024):
//! 0 success / 1 error (including usage errors) / 2 doctor failure;
//! success payloads on stdout, errors on stderr (JSON with --json).

mod common;

use std::process::{Command, Stdio};

use common::{init_full_project, run_cae, temp_project};
use serde_json::Value;

/// Run the real `cae` binary with arbitrary arguments (no --project).
fn run_args(args: &[&str]) -> common::CaOutput {
    let out = Command::new(common::cae_exe())
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn cae");
    common::CaOutput {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

#[test]
fn bare_invocation_prints_help_and_exits_0() {
    let out = run_args(&[]);
    assert_eq!(out.code, 0, "bare invocation shows help, not an error");
    assert!(out.stdout.contains("Usage:"));
    assert!(out.stdout.contains("EXIT CODES"));
}

#[test]
fn help_and_version_exits_0_and_document_conventions() {
    let help = run_args(&["--help"]);
    assert_eq!(help.code, 0);
    assert!(help.stdout.contains("EXIT CODES"));
    assert!(help.stdout.contains("0  success"));
    assert!(help.stdout.contains("1  error"));
    assert!(help.stdout.contains("2  doctor"));
    assert!(help.stdout.contains("OUTPUT"));

    let version = run_args(&["--version"]);
    assert_eq!(version.code, 0);
    assert!(version.stdout.contains("cae"));
}

#[test]
fn unknown_command_exits_1_with_usage_on_stderr() {
    let out = run_args(&["badcmd"]);
    assert_eq!(out.code, 1, "usage errors are exit 1, not 2");
    assert!(out.stdout.is_empty(), "stdout stays empty on errors");
    assert!(out.stderr.contains("badcmd"));
}

#[test]
fn missing_required_argument_exits_1() {
    let dir = temp_project("conventions-args");
    init_full_project(&dir);
    let out = run_cae(&dir, &["switch"]); // alias required
    assert_eq!(out.code, 1);
    assert!(out.stdout.is_empty());
    assert!(out.stderr.contains("switch"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn command_error_human_convention() {
    let missing = std::env::temp_dir().join("cae-conventions-no-such-dir");
    let out = run_cae(&missing, &["status"]);
    assert_eq!(out.code, 1);
    assert!(out.stdout.is_empty(), "stdout stays empty on errors");
    assert!(out.stderr.starts_with("error: "), "stderr: {}", out.stderr);
}

#[test]
fn command_error_json_convention() {
    let missing = std::env::temp_dir().join("cae-conventions-no-such-dir-2");
    let out = run_cae(&missing, &["--json", "status"]);
    assert_eq!(out.code, 1);
    assert!(out.stdout.is_empty(), "stdout stays empty on errors");
    let v: Value = serde_json::from_str(&out.stderr)
        .unwrap_or_else(|e| panic!("stderr is a JSON error object ({e}): {}", out.stderr));
    assert!(v["error"].as_str().is_some(), "{v}");
    assert!(v["error"]
        .as_str()
        .unwrap()
        .contains("project directory not found"));
}

#[test]
fn doctor_failure_is_exit_2_and_unique() {
    // Exit 2 is reserved for doctor failures; no other command produces it.
    let dir = temp_project("conventions-doctor");
    init_full_project(&dir);
    std::fs::write(
        dir.join(".cae/models.toml"),
        "\
[[models]]
alias = \"dup\"
provider = \"p\"
model_id = \"m1\"

[[models]]
alias = \"dup\"
provider = \"p\"
model_id = \"m2\"
",
    )
    .unwrap();
    let out = run_cae(&dir, &["doctor"]);
    assert_eq!(out.code, 2, "doctor failure: {}", out.stdout);

    // The same broken project: read-only commands that merely read it do
    // not produce 2 — `status` (which never touches the registry) succeeds;
    // `models` (which loads the registry, validating it) fails with 1.
    let status = run_cae(&dir, &["status"]);
    assert_eq!(status.code, 0, "status does not read the registry");
    let models = run_cae(&dir, &["models"]);
    assert_eq!(
        models.code, 1,
        "invalid registry is an error, not a doctor failure"
    );
    assert_ne!(models.code, 2);
    std::fs::remove_dir_all(&dir).ok();
}
