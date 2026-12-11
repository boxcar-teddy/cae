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
    about = "CAE — Continuous Autonomous Execution controller",
    arg_required_else_help = true,
    after_help = "\
EXIT CODES:
  0  success (including --help/--version; doctor: all checks passed)
  1  error: bad usage, failed command, or doctor found warnings
  2  doctor: at least one check failed

OUTPUT:
  Human-readable by default. With --json, success payloads are printed to
  stdout as JSON; errors go to stderr ({\"error\": ...} with --json,
  \"error: ...\" otherwise) and stdout stays empty, so piping --json output
  into a JSON parser only ever sees successful payloads."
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

    /// Report execution status (live when a controller is running, otherwise
    /// the persisted state). Read-only.
    Status,

    /// List registered models, the active selection and any pending switch.
    /// With a controller running, availability is checked against the client.
    Models,

    /// Request a model switch at the next task boundary. Requires a running
    /// controller and an active execution; the switch commits at the next
    /// task boundary (never silently substitutes a different model).
    Switch {
        /// Registry alias of the target model (see `cae models`).
        alias: String,
    },

    /// Cancel a pending (not yet committed) model switch. Works with the
    /// controller running or not; a no-op when no switch is pending.
    CancelSwitch,

    /// List connected clients and the last known client. Read-only.
    Clients,

    /// Show the controller event log (.cae/events.jsonl). Read-only; works
    /// with or without a running controller.
    Logs {
        /// Maximum number of events to show (newest last). 0 = all.
        #[arg(long, default_value_t = 0)]
        limit: u32,
        /// Show only events after this sequence number (for polling).
        #[arg(long, default_value_t = 0)]
        after_seq: u64,
    },

    /// Diagnose the CAE installation: config, files, runtime state, client
    /// connection, protocol, capabilities, model registry vs client, state
    /// consistency. Works with or without a running controller (local checks
    /// only, in that case). Exit codes: 0 ok, 1 warnings, 2 failures.
    Doctor,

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
