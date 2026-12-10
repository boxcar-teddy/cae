//! CAE control commands.
//!
//! Commands are case-insensitive text such as `CAE START`, `CAE SWITCH Qwen4_Q8`.
//! Only user-authorized channels may deliver them (CLI, in-client commands, or a
//! client's dedicated user-input hook). AI-generated chat text and tool output
//! must never be parsed as commands by the controller.

use serde::{Deserialize, Serialize};

/// A parsed CAE control command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum CaeCommand {
    /// Enable (or resume with explicit authorization) autonomous execution.
    Start,
    /// Request graceful shutdown at the next task boundary.
    Stop,
    /// Immediately cancel autonomous execution (highest priority).
    Halt,
    /// Report execution status.
    Status,
    /// List registered models and the current selection.
    Models,
    /// Request a model switch at the next task boundary.
    Switch { alias: String },
    /// Cancel a pending (not yet committed) model switch.
    CancelSwitch,
}

impl CaeCommand {
    /// Canonical name as used in status output and logs.
    pub fn name(&self) -> &'static str {
        match self {
            CaeCommand::Start => "CAE START",
            CaeCommand::Stop => "CAE STOP",
            CaeCommand::Halt => "CAE HALT",
            CaeCommand::Status => "CAE STATUS",
            CaeCommand::Models => "CAE MODELS",
            CaeCommand::Switch { .. } => "CAE SWITCH",
            CaeCommand::CancelSwitch => "CAE CANCEL SWITCH",
        }
    }
}

/// Parse a CAE control command from user text.
///
/// Accepts optional leading/trailing whitespace and any casing of the command
/// words. The model alias after `SWITCH` keeps its original case (aliases are
/// case-sensitive identifiers). Returns `None` for anything that is not
/// exactly one of the seven commands.
pub fn parse_command(text: &str) -> Option<CaeCommand> {
    let trimmed = text.trim();
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let head = parts.next()?.to_ascii_uppercase();
    if head != "CAE" {
        return None;
    }
    let rest = parts.next()?.trim();
    if rest.is_empty() {
        return None;
    }
    let (word, tail) = match rest.find(char::is_whitespace) {
        Some(i) => (&rest[..i], rest[i..].trim()),
        None => (rest, ""),
    };
    match word.to_ascii_uppercase().as_str() {
        "START" | "STOP" | "HALT" | "STATUS" | "MODELS" => {
            if !tail.is_empty() {
                return None;
            }
            match word.to_ascii_uppercase().as_str() {
                "START" => Some(CaeCommand::Start),
                "STOP" => Some(CaeCommand::Stop),
                "HALT" => Some(CaeCommand::Halt),
                "STATUS" => Some(CaeCommand::Status),
                _ => Some(CaeCommand::Models),
            }
        }
        "CANCEL" => {
            let mut sub = tail.splitn(2, char::is_whitespace);
            let w2 = sub.next()?.to_ascii_uppercase();
            let t2 = sub.next().unwrap_or("").trim();
            if w2 == "SWITCH" && t2.is_empty() {
                Some(CaeCommand::CancelSwitch)
            } else {
                None
            }
        }
        "SWITCH" => {
            // The entire remainder is the alias; it must be a simple
            // identifier (no whitespace, no injection-prone characters).
            if tail.is_empty() || char_check(tail).is_some() {
                None
            } else {
                Some(CaeCommand::Switch {
                    alias: tail.to_string(),
                })
            }
        }
        _ => None,
    }
}

/// Model aliases must be simple identifiers: letters, digits, underscore, dot,
/// dash. Anything else is rejected so aliases cannot carry injection payloads
/// into shell or path contexts.
fn char_check(alias: &str) -> Option<char> {
    alias
        .chars()
        .find(|c| {
            !c.is_ascii_alphanumeric() && *c != '_' && *c != '.' && *c != '-'
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_commands_case_insensitively() {
        assert_eq!(parse_command("CAE START"), Some(CaeCommand::Start));
        assert_eq!(parse_command("cae start"), Some(CaeCommand::Start));
        assert_eq!(parse_command("  cae stop  "), Some(CaeCommand::Stop));
        assert_eq!(parse_command("Cae Stop"), Some(CaeCommand::Stop));
        assert_eq!(parse_command("cae halt"), Some(CaeCommand::Halt));
        assert_eq!(parse_command("CAE STATUS"), Some(CaeCommand::Status));
        assert_eq!(parse_command("cae models"), Some(CaeCommand::Models));
        assert_eq!(parse_command("cae cancel switch"), Some(CaeCommand::CancelSwitch));
        assert_eq!(
            parse_command("CAE SWITCH Qwen4_Q8"),
            Some(CaeCommand::Switch {
                alias: "Qwen4_Q8".to_string()
            })
        );
    }

    #[test]
    fn rejects_unknown_and_bare_words() {
        assert_eq!(parse_command("START"), None);
        assert_eq!(parse_command("please stop"), None);
        assert_eq!(parse_command("CAE FOO"), None);
        assert_eq!(parse_command("CAE SWITCH"), None);
        assert_eq!(parse_command("CAE SWITCH a b"), None);
        assert_eq!(parse_command(""), None);
        assert_eq!(parse_command("CAE SWITCH bad;alias"), None);
    }

    #[test]
    fn names_are_canonical() {
        assert_eq!(CaeCommand::Halt.name(), "CAE HALT");
        assert_eq!(
            CaeCommand::Switch {
                alias: "x".into()
            }
            .name(),
            "CAE SWITCH"
        );
    }
}