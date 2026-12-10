//! cae-cli library: command-line interface for the CAE execution controller.
//!
//! Split into a library and a thin binary so commands can be exercised by
//! integration tests without shelling out to the compiled executable.

pub mod cli;
pub mod commands;
pub mod operator;
pub mod util;

use anyhow::Result;
use clap::Parser;
use serde_json::json;

use cli::{Cli, Command};

/// Parse argv and dispatch; returns the process exit code.
pub fn run() -> i32 {
    let cli = Cli::parse();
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
        Command::Controller => {
            // Internal detached-controller mode: run the decision loop until
            // the controller settles (or is shut down). Blocks here.
            let mut controller = cae_core::controller::Controller::prepare(&cli.project)?;
            controller.run()?;
            Ok(0)
        }
    }
}
