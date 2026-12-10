//! Integration tests for `cae init` (T-019).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cae-cli-init-{}-{}-{}",
        name,
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn init_creates_layout_config_and_registry() {
    let dir = temp_project("fresh");
    let code = cae_cli::commands::init::run(&dir, false).unwrap();
    assert_eq!(code, 0);

    let cae = dir.join(".cae");
    assert!(cae.is_dir(), ".cae directory created");
    assert!(cae.join("config.toml").is_file(), "config.toml written");
    assert!(cae.join("models.toml").is_file(), "models.toml seeded");
    assert!(cae.join("events.jsonl").is_file(), "events.jsonl created");
    assert!(cae.join("checkpoints").is_dir(), "checkpoints dir created");

    // Config must parse and carry sane defaults; registry must be seeded.
    let store = cae_core::store::Store::open(&dir);
    let cfg = cae_core::config::load_config(&store).unwrap().unwrap();
    assert_eq!(cfg.controller.bind, "127.0.0.1");
    let reg = cae_core::models::load_registry(&store).unwrap().unwrap();
    assert!(reg.get("Qwen4_Q4").is_some(), "example aliases seeded");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn init_is_idempotent_and_preserves_existing_config() {
    let dir = temp_project("idempotent");
    cae_cli::commands::init::run(&dir, false).unwrap();

    // Mutate the config; a re-init must not overwrite it.
    let cfg_path = dir.join(".cae").join("config.toml");
    let original = std::fs::read_to_string(&cfg_path).unwrap();
    std::fs::write(&cfg_path, format!("{original}\n# user marker\n")).unwrap();

    let code = cae_cli::commands::init::run(&dir, false).unwrap();
    assert_eq!(code, 0, "re-init succeeds");

    let after = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(after.contains("# user marker"), "existing config preserved");
    assert_eq!(
        after,
        format!("{original}\n# user marker\n"),
        "config untouched"
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn init_json_mode_reports_state() {
    let dir = temp_project("json");
    // JSON mode prints to stdout; just ensure it runs cleanly both times.
    assert_eq!(cae_cli::commands::init::run(&dir, true).unwrap(), 0);
    assert_eq!(cae_cli::commands::init::run(&dir, true).unwrap(), 0);
    std::fs::remove_dir_all(&dir).ok();
}
