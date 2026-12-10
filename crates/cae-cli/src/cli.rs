//! Command-line interface definitions (clap).
//!
//! The CLI is a thin operator/client of the CAE controller: most commands
//! authenticate to a running controller (`.cae/controller.json`) and issue a
//! `ctl.*` RPC. `cae init` is the exception — it lays out project files
//! without needing a controller.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "cae",
    version,
    about = "CAE — Continuous Autonomous Execution controller"
)]
pub struct Cli {
    /// Project directory to operate on (defaults to the current directory).
    #[arg(long, global = true, default_value = ".", value_name = "DIR")]
    pub project: PathBuf,

    /// Machine-readable (JSON) output.
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Initialize CAE in a project: create the .cae/ runtime layout, write a
    /// default configuration and seed the model registry (existing files are
    /// never overwritten), and report any running controller.
    Init,

    /// Start (or resume) autonomous execution. This is the explicit user
    /// authorization CAE requires to run: it spawns the controller if needed
    /// and sends the start command.
    Start,

    /// Gracefully stop autonomous execution at the current task boundary.
    /// Works with the controller running or not; if execution already
    /// settled, this is a no-op.
    Stop,

    /// Immediately halt autonomous execution (cancel whatever is running).
    /// Never waits on the AI; the cancellation outcome is reported honestly
    /// ("cancellation unconfirmed" when the client does not respond). Works
    /// with the controller running or not; if execution already settled,
    /// this is a no-op.
    Halt,

    /// Internal: run the controller loop. Spawned detached by `cae start`;
    /// not part of the public interface.
    #[command(name = "__controller", hide = true)]
    Controller,
}
