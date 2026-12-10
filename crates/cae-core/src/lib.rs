//! cae-core: the CAE execution controller core.

pub mod config;
pub mod controller;
pub mod engine;
pub mod gateway;
pub mod models;
pub mod prompt;
pub mod state;
pub mod store;
pub mod tasks;

pub use state::{can_transition, ExecutionState, StateTransitionError};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
