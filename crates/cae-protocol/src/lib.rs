//! cae-protocol: versioned message types for the CAE client integration interface.
//!
//! The protocol is JSON-RPC 2.0 over a replaceable local transport (initially
//! newline-delimited JSON on a localhost TCP socket). Messages flow in both
//! directions on one connection:
//!
//! - client -> controller: `client.register`, `client.event`, `client.report`
//! - controller -> client: `client.continue`, `client.cancel`, `client.selectModel`,
//!   `client.listModels`, `client.getStatus`, `client.ping`
//! - operator (CLI) -> controller: `ctl.*` commands
//!
//! See specification/protocol.md and specification/client-interface.md.

pub mod commands;
pub mod messages;
pub mod rpc;

/// Version of the CAE client integration interface.
///
/// Bump on any incompatible change to methods, payloads or semantics.
/// Clients and the controller reject each other on mismatch.
pub const PROTOCOL_VERSION: u32 = 1;

pub use commands::{parse_command, CaeCommand};
pub use rpc::{RpcError, RpcRequest, RpcResponse};
