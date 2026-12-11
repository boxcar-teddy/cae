//! cae-cli library: command-line interface for the CAE execution controller.
//!
//! Split into a library and a thin binary so commands can be exercised by
//! integration tests without shelling out to the compiled executable.

pub mod cli;
pub mod commands;
pub mod operator;
pub mod persisted;
pub mod util;

use anyhow::Result;
use clap::{CommandFactory, Parser};
use serde_json::json;

use cli::{Cli, Command};

/// Exit codes (documented in `cae --help`):
///
/// - `0` — success (including `--help`/`--version`, and doctor: all checks
///   passed).
/// - `1` — error: bad usage, failed command, or doctor found warnings.
/// - `2` — doctor found at least one failing check.
///
/// Output convention: success payloads go to stdout (human-readable, or JSON
/// with `--json`). Errors go to stderr — `error: <message>` normally, or a
/// `{"error": ...}` JSON object with `--json` — and stdout stays empty, so
/// `cae --json <cmd> | jq ...` only ever parses successful payloads.
pub fn run() -> i32 {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            use clap::error::ErrorKind;
            // Help, version, and a bare invocation (which prints help) are
            // requests for information, not errors. Everything else — usage
            // errors included — is exit 1, keeping exit 2 exclusive for
            // doctor failures.
            match err.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
                    let _ = err.print(); // stdout
                    return 0;
                }
                ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
                    // A bare invocation is a help request, not an error —
                    // but clap renders this kind to stderr. Print the help
                    // to stdout instead (the documented convention).
                    let _ = Cli::command().print_help();
                    println!();
                    return 0;
                }
                _ => {
                    let _ = err.print(); // stderr
                    return 1;
                }
            }
        }
    };
    match dispatch(&cli) {
        Ok(code) => code,
        Err(e) => {
            if cli.json {
                let payload = json!({ "error": format!("{e:#}") });
                eprintln!(
                    "{}",
                    serde_json::to_string(&payload)
                        .unwrap_or_else(|_| "{\"error\":\"...\"}".into())
                );
            } else {
                eprintln!("error: {e:#}");
            }
            1
        }
    }
}

/// Dispatch a parsed CLI invocation; returns the process exit code.
pub fn dispatch(cli: &Cli) -> Result<i32> {
    match &cli.command {
        Command::Init => commands::init::run(&cli.project, cli.json),
        Command::Start => commands::start::run(&cli.project, cli.json),
        Command::Stop => commands::stop_halt::run_stop(&cli.project, cli.json),
        Command::Halt => commands::stop_halt::run_halt(&cli.project, cli.json),
        Command::Status => commands::status::run(&cli.project, cli.json),
        Command::Models => commands::models_cmd::run(&cli.project, cli.json),
        Command::Switch { alias } => {
            commands::switch_cmd::run_switch(&cli.project, alias, cli.json)
        }
        Command::CancelSwitch => commands::switch_cmd::run_cancel_switch(&cli.project, cli.json),
        Command::Clients => commands::clients::run(&cli.project, cli.json),
        Command::Logs { limit, after_seq } => {
            commands::logs::run(&cli.project, *limit, *after_seq, cli.json)
        }
        Command::Doctor => commands::doctor::run(&cli.project, cli.json),
        Command::Controller => {
            // Internal detached-controller mode: run the decision loop until
            // the controller settles (or is shut down). Blocks here.
            let mut controller = cae_core::controller::Controller::prepare(&cli.project)?;
            controller.run()?;
            Ok(0)
        }
    }
}
