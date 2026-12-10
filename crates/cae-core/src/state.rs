//! The CAE execution state machine.
//!
//! States and the legal transitions between them. Every transition carries a
//! human-readable reason which is persisted with the state.
//!
//! Key invariants (enforced here and in the controller):
//!
//! - A stop or halt is never silently reversed: INACTIVE and HALTED only
//!   return to RUNNING through an explicit, user-authorized start.
//! - HALTING always completes: the only exit from HALTING is HALTED.
//!   A failed or unconfirmed cancellation still lands in HALTED with an
//!   honest note; it is never reported as a clean cancel.
//! - Invalid transitions are rejected with [`StateTransitionError`].

use std::fmt;

use serde::{Deserialize, Serialize};

/// The eight CAE execution states.
///
/// Wire format is SCREAMING_SNAKE_CASE ("RUNNING", "HALTED", ...) as used in
/// state.json, status output and logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExecutionState {
    /// Autonomous execution is disabled.
    Inactive,
    /// Autonomous execution is active.
    Running,
    /// A graceful shutdown has been requested; the current turn is finishing.
    Stopping,
    /// Emergency cancellation is in progress.
    Halting,
    /// Execution has been halted; automatic resumption is disabled.
    Halted,
    /// A model transition is pending commit or in progress.
    Switching,
    /// Execution cannot safely continue (blocker, limit, repeated failure).
    Blocked,
    /// All assigned tasks have been completed and verified.
    Completed,
}

impl ExecutionState {
    /// Wire format used in state.json, status output and logs.
    pub fn as_str(&self) -> &'static str {
        match self {
            ExecutionState::Inactive => "INACTIVE",
            ExecutionState::Running => "RUNNING",
            ExecutionState::Stopping => "STOPPING",
            ExecutionState::Halting => "HALTING",
            ExecutionState::Halted => "HALTED",
            ExecutionState::Switching => "SWITCHING",
            ExecutionState::Blocked => "BLOCKED",
            ExecutionState::Completed => "COMPLETED",
        }
    }

    /// Parse from wire format (case-insensitive).
    pub fn from_wire(s: &str) -> Option<Self> {
        match s.to_ascii_uppercase().as_str() {
            "INACTIVE" => Some(ExecutionState::Inactive),
            "RUNNING" => Some(ExecutionState::Running),
            "STOPPING" => Some(ExecutionState::Stopping),
            "HALTING" => Some(ExecutionState::Halting),
            "HALTED" => Some(ExecutionState::Halted),
            "SWITCHING" => Some(ExecutionState::Switching),
            "BLOCKED" => Some(ExecutionState::Blocked),
            "COMPLETED" => Some(ExecutionState::Completed),
            _ => None,
        }
    }

    /// True while the controller considers execution "on" (a client session
    /// may be dispatched work).
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            ExecutionState::Running | ExecutionState::Stopping | ExecutionState::Switching
        )
    }

    /// True when execution has been stopped or halted by the user and only an
    /// explicit authorization may restart it.
    pub fn requires_explicit_restart(&self) -> bool {
        matches!(self, ExecutionState::Inactive | ExecutionState::Halted)
    }
}

impl fmt::Display for ExecutionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned for an illegal state transition.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid state transition {from} -> {to}")]
pub struct StateTransitionError {
    pub from: ExecutionState,
    pub to: ExecutionState,
}

/// The complete transition table.
///
/// `from -> [allowed targets]`. Self-transitions are not listed (they are
/// no-ops handled by the caller, not transitions).
fn allowed(from: ExecutionState) -> &'static [ExecutionState] {
    use ExecutionState::*;
    match from {
        Inactive => &[Running],
        Running => &[
            Stopping,  // stop requested while a turn is in flight
            Inactive,  // stop requested while idle
            Halting,   // halt while a turn is in flight
            Halted,    // halt while idle
            Switching, // pending switch committing at task boundary
            Blocked,   // limit / repeated failure / blocker
            Completed, // all tasks verified complete
        ],
        Stopping => &[Inactive, Halting, Blocked, Running],
        // Stopping -> Running only via an explicit authorized start that
        // cancels the shutdown request.
        // HALTING always completes into HALTED; cancellation success or
        // failure is recorded in the halt result, not in the state.
        Halting => &[Halted],
        Halted => &[Running], // explicit authorized start only
        Switching => &[Running, Blocked, Halted, Inactive],
        Blocked => &[Running, Halted, Inactive],
        Completed => &[Running, Halted, Inactive],
    }
}

/// Whether `from -> to` is a legal transition.
pub fn can_transition(from: ExecutionState, to: ExecutionState) -> bool {
    from != to && allowed(from).contains(&to)
}

/// Validate and describe a transition.
pub fn validate(from: ExecutionState, to: ExecutionState) -> Result<(), StateTransitionError> {
    if can_transition(from, to) {
        Ok(())
    } else {
        Err(StateTransitionError { from, to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [ExecutionState; 8] = [
        ExecutionState::Inactive,
        ExecutionState::Running,
        ExecutionState::Stopping,
        ExecutionState::Halting,
        ExecutionState::Halted,
        ExecutionState::Switching,
        ExecutionState::Blocked,
        ExecutionState::Completed,
    ];

    #[test]
    fn wire_format_round_trips() {
        for s in ALL {
            assert_eq!(ExecutionState::from_wire(s.as_str()), Some(s));
            assert_eq!(
                ExecutionState::from_wire(&s.as_str().to_lowercase()),
                Some(s)
            );
        }
        assert_eq!(ExecutionState::from_wire("CONFUSED"), None);
    }

    #[test]
    fn display_matches_wire() {
        assert_eq!(ExecutionState::Running.to_string(), "RUNNING");
    }

    #[test]
    fn full_transition_table() {
        // Explicit expectation table; anything not listed is illegal.
        let expected: &[(ExecutionState, &[ExecutionState])] = &[
            (ExecutionState::Inactive, &[ExecutionState::Running]),
            (
                ExecutionState::Running,
                &[
                    ExecutionState::Stopping,
                    ExecutionState::Inactive,
                    ExecutionState::Halting,
                    ExecutionState::Halted,
                    ExecutionState::Switching,
                    ExecutionState::Blocked,
                    ExecutionState::Completed,
                ],
            ),
            (
                ExecutionState::Stopping,
                &[
                    ExecutionState::Inactive,
                    ExecutionState::Halting,
                    ExecutionState::Blocked,
                    ExecutionState::Running,
                ],
            ),
            (ExecutionState::Halting, &[ExecutionState::Halted]),
            (ExecutionState::Halted, &[ExecutionState::Running]),
            (
                ExecutionState::Switching,
                &[
                    ExecutionState::Running,
                    ExecutionState::Blocked,
                    ExecutionState::Halted,
                    ExecutionState::Inactive,
                ],
            ),
            (
                ExecutionState::Blocked,
                &[
                    ExecutionState::Running,
                    ExecutionState::Halted,
                    ExecutionState::Inactive,
                ],
            ),
            (
                ExecutionState::Completed,
                &[
                    ExecutionState::Running,
                    ExecutionState::Halted,
                    ExecutionState::Inactive,
                ],
            ),
        ];
        for (from, targets) in expected {
            for to in ALL {
                let legal = can_transition(*from, to);
                let expected_legal = targets.contains(&to);
                assert_eq!(
                    legal, expected_legal,
                    "{from} -> {to}: expected {expected_legal}, got {legal}"
                );
            }
        }
    }

    #[test]
    fn self_transitions_are_rejected() {
        for s in ALL {
            assert!(!can_transition(s, s));
            assert!(validate(s, s).is_err());
        }
    }

    #[test]
    fn halted_cannot_reach_running_without_going_through_explicit_start() {
        // HALTED -> RUNNING is the explicit-start path; there is no other
        // route out of HALTED, and INACTIVE only reaches RUNNING.
        assert!(can_transition(
            ExecutionState::Halted,
            ExecutionState::Running
        ));
        assert!(!can_transition(
            ExecutionState::Halted,
            ExecutionState::Stopping
        ));
        assert!(!can_transition(
            ExecutionState::Halted,
            ExecutionState::Switching
        ));
    }

    #[test]
    fn stopping_can_be_cancelled_by_explicit_start() {
        // An authorized start cancels a graceful shutdown in progress.
        assert!(can_transition(
            ExecutionState::Stopping,
            ExecutionState::Running
        ));
    }

    #[test]
    fn halting_is_forced_to_halted() {
        assert!(can_transition(
            ExecutionState::Halting,
            ExecutionState::Halted
        ));
        assert!(!can_transition(
            ExecutionState::Halting,
            ExecutionState::Running
        ));
        assert!(!can_transition(
            ExecutionState::Halting,
            ExecutionState::Inactive
        ));
        assert!(!can_transition(
            ExecutionState::Halting,
            ExecutionState::Blocked
        ));
    }

    #[test]
    fn validate_returns_typed_error() {
        let err = validate(ExecutionState::Halted, ExecutionState::Blocked).unwrap_err();
        assert_eq!(err.from, ExecutionState::Halted);
        assert_eq!(err.to, ExecutionState::Blocked);
        assert!(err.to_string().contains("HALTED -> BLOCKED"));
    }

    #[test]
    fn activity_flags() {
        assert!(ExecutionState::Running.is_active());
        assert!(ExecutionState::Stopping.is_active());
        assert!(ExecutionState::Switching.is_active());
        assert!(!ExecutionState::Inactive.is_active());
        assert!(!ExecutionState::Halting.is_active());
        assert!(!ExecutionState::Halted.is_active());
        assert!(!ExecutionState::Blocked.is_active());
        assert!(!ExecutionState::Completed.is_active());

        assert!(ExecutionState::Inactive.requires_explicit_restart());
        assert!(ExecutionState::Halted.requires_explicit_restart());
        assert!(!ExecutionState::Running.requires_explicit_restart());
    }
}
