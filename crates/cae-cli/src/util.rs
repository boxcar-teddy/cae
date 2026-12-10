//! Small shared utilities for the CLI.

use std::path::Path;

/// Render a path for display, stripping the Windows extended-length prefix
/// (`\\?\`) that `canonicalize` adds.
pub fn display_path(p: &Path) -> String {
    let s = p.display().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(stripped) => stripped.to_string(),
        None => s,
    }
}
