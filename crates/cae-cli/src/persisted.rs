//! Persisted project state helpers shared by CLI commands.
//!
//! Read-only commands (`status`, `models`, `clients`) fall back to the
//! persisted `.cae/` files when no controller is running; `stop`/`halt`/
//! `cancel-switch` use them to decide whether a temporary controller is
//! needed to record a request durably.

use anyhow::{Context, Result};

use cae_core::state::ExecutionState;
use cae_core::store::{RuntimeState, Store};

/// Load `.cae/state.json` if it exists. `None` when the project has no
/// persisted state (never started, or not initialized).
pub fn load_persisted_state(store: &Store) -> Result<Option<RuntimeState>> {
    let path = store.state_path();
    if !path.exists() {
        return Ok(None);
    }
    let state = store
        .load_state()
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(Some(state))
}

/// States in which nothing is executing: no controller action is needed, and
/// stop/halt/cancel-switch are no-ops.
pub fn is_settled(state: &ExecutionState) -> bool {
    matches!(
        state,
        ExecutionState::Inactive
            | ExecutionState::Halted
            | ExecutionState::Completed
            | ExecutionState::Blocked
    )
}

/// True when the project directory exists but CAE has never run there
/// (no `.cae/` at all).
pub fn is_uninitialized(store: &Store) -> bool {
    !store.root.exists()
}
