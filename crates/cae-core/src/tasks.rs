//! TASKS.md parsing: the task list that defines work, boundaries and progress.
//!
//! Task lines look like:
//!
//! ```text
//! - [ ] T-001 Do the thing
//! - [x] T-002 Done thing
//!   - [ ] T-002a Subtask (indented)
//! ```
//!
//! Rules:
//!
//! - A task is a list item whose marker is `- [ ]` or `- [x]`/`- [X]`.
//! - An optional leading identifier token like `T-001` (letters, dash, digits)
//!   is extracted as the task id.
//! - Indented task lines are subtasks; they participate in document order.
//! - Lines inside fenced code blocks (``` or ~~~) are ignored, so example
//!   task lists inside documentation do not confuse the parser.
//! - The most recent `#`-heading above a task is recorded as its section.
//! - The list hash covers ids, texts and completion states; a changed hash
//!   between idle checks means the task list was modified (progress signal).

use serde::{Deserialize, Serialize};

/// One task (or subtask) line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    /// Identifier such as `T-001`, if present.
    pub id: Option<String>,
    /// Task text without the checkbox and id.
    pub text: String,
    pub completed: bool,
    /// 1-based line number in the source file.
    pub line: usize,
    /// Indentation depth (0 = top level, 2 = first subtask level, ...).
    pub indent: usize,
    /// Nearest preceding markdown heading, if any.
    pub section: Option<String>,
}

impl Task {
    /// Short label for logs and prompts: id when present, else truncated text.
    pub fn label(&self) -> String {
        match &self.id {
            Some(id) => id.clone(),
            None => {
                let t: String = self.text.chars().take(48).collect();
                t
            }
        }
    }
}

/// A parsed task list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskList {
    pub tasks: Vec<Task>,
    /// Hash of the task structure (ids, texts, completion states).
    pub hash: String,
}

impl TaskList {
    pub fn empty() -> Self {
        Self {
            tasks: Vec::new(),
            hash: crate::store::content_hash(""),
        }
    }

    pub fn total(&self) -> u32 {
        self.tasks.len() as u32
    }

    pub fn done(&self) -> u32 {
        self.tasks.iter().filter(|t| t.completed).count() as u32
    }

    /// The first incomplete task in document order (the next unit of work).
    pub fn next_incomplete(&self) -> Option<&Task> {
        self.tasks.iter().find(|t| !t.completed)
    }

    /// True when every task is complete (and at least one exists).
    pub fn all_complete(&self) -> bool {
        !self.tasks.is_empty() && self.tasks.iter().all(|t| t.completed)
    }

    /// Hash covering only completion state — used to detect task completions
    /// specifically (edits to text do not count as completion progress).
    pub fn completion_hash(&self) -> String {
        let mut s = String::new();
        for t in &self.tasks {
            s.push(if t.completed { '1' } else { '0' });
            s.push('|');
        }
        crate::store::content_hash(&s)
    }
}

/// Parse TASKS.md content.
pub fn parse_tasks(md: &str) -> TaskList {
    let mut tasks = Vec::new();
    let mut section: Option<String> = None;
    let mut in_fence = false;
    let mut fence_marker = "";

    for (idx, raw_line) in md.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed_start = raw_line.trim_start();
        let indent = raw_line.len() - trimmed_start.len();

        // Fenced code block tracking.
        if trimmed_start.starts_with("```") || trimmed_start.starts_with("~~~") {
            let marker = if trimmed_start.starts_with("```") {
                "```"
            } else {
                "~~~"
            };
            if !in_fence {
                in_fence = true;
                fence_marker = marker;
            } else if marker == fence_marker {
                in_fence = false;
            }
            continue;
        }
        if in_fence {
            continue;
        }

        // Headings set the current section.
        if let Some(rest) = trimmed_start.strip_prefix('#') {
            let heading = rest.trim_start_matches('#').trim().to_string();
            if !heading.is_empty() {
                section = Some(heading);
            }
            continue;
        }

        // Task lines: optional spaces, "- [x] text" or "- [ ] text".
        if let Some((completed, text)) = strip_checkbox(trimmed_start) {
            let (id, text) = split_id(text);
            tasks.push(Task {
                id,
                text,
                completed,
                line: line_no,
                indent,
                section: section.clone(),
            });
        }
    }

    let hash = {
        let mut s = String::new();
        for t in &tasks {
            s.push_str(t.id.as_deref().unwrap_or("-"));
            s.push('\u{1f}');
            s.push_str(&t.text);
            s.push('\u{1f}');
            s.push_str(if t.completed { "x" } else { " " });
            s.push('\n');
        }
        crate::store::content_hash(&s)
    };

    TaskList { tasks, hash }
}

/// If the line is a checkbox item, return (completed, text after the checkbox).
fn strip_checkbox(trimmed: &str) -> Option<(bool, &str)> {
    let rest = trimmed.strip_prefix("- ")?;
    let after_bracket = rest.strip_prefix('[')?;
    let (mark, after) = after_bracket.split_once(']')?;
    let completed = mark == "x" || mark == "X";
    if mark != " " && !completed {
        return None;
    }
    if !after.is_empty() && !after.starts_with(' ') {
        return None;
    }
    Some((completed, after.trim_start()))
}

/// Split a leading identifier token (`T-001`: letters, dash, digits) from the
/// task text. The identifier must be followed by actual text to count.
fn split_id(text: &str) -> (Option<String>, String) {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let candidate = &text[..end];
    let rest = text[end..].trim_start();
    if is_task_id(candidate) && !rest.is_empty() {
        return (Some(candidate.to_string()), rest.to_string());
    }
    (None, text.to_string())
}

/// Task-id shape: `letters{1,10} '-' alphanumeric{1,10}` where the part after
/// the dash starts with a digit (so `T-001`, `T-001a`, `TASK-12` qualify but
/// ordinary hyphenated words like `do-something` do not).
fn is_task_id(s: &str) -> bool {
    let Some(dash) = s.find('-') else {
        return false;
    };
    let (prefix, suffix) = s.split_at(dash);
    let suffix = &suffix[1..];
    let mut suffix_chars = suffix.chars();
    let starts_digit = suffix_chars.next().is_some_and(|c| c.is_ascii_digit());
    !prefix.is_empty()
        && prefix.len() <= 10
        && prefix.chars().all(|c| c.is_ascii_alphabetic())
        && starts_digit
        && suffix.len() <= 10
        && suffix.chars().all(|c| c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_tasks() {
        let md = "\
# Tasks

- [ ] T-001 First task
- [x] T-002 Second task
- [ ] plain task without id
";
        let list = parse_tasks(md);
        assert_eq!(list.tasks.len(), 3);
        assert_eq!(list.tasks[0].id.as_deref(), Some("T-001"));
        assert_eq!(list.tasks[0].text, "First task");
        assert!(!list.tasks[0].completed);
        assert!(list.tasks[1].completed);
        assert_eq!(list.tasks[1].id.as_deref(), Some("T-002"));
        assert_eq!(list.tasks[2].id, None);
        assert_eq!(list.tasks[2].text, "plain task without id");
        assert_eq!(list.total(), 3);
        assert_eq!(list.done(), 1);
    }

    #[test]
    fn subtasks_and_document_order() {
        let md = "\
- [x] T-001 Parent done
  - [ ] T-001a Subtask still open
  - [x] T-001b Subtask done
- [ ] T-002 Next parent
";
        let list = parse_tasks(md);
        assert_eq!(list.tasks.len(), 4);
        assert_eq!(list.tasks[1].indent, 2);
        // Next incomplete is the subtask of the completed parent.
        assert_eq!(
            list.next_incomplete().unwrap().id.as_deref(),
            Some("T-001a")
        );
    }

    #[test]
    fn code_fences_are_ignored() {
        let md = "\
- [ ] T-001 Real task

```text
- [ ] T-999 Fake task inside fence
```

~~~
- [x] T-998 Also fake
~~~
";
        let list = parse_tasks(md);
        assert_eq!(list.tasks.len(), 1);
        assert_eq!(list.tasks[0].id.as_deref(), Some("T-001"));
    }

    #[test]
    fn sections_tracked() {
        let md = "\
## Foundation

- [ ] T-001 a

## Runtime

- [ ] T-002 b
";
        let list = parse_tasks(md);
        assert_eq!(list.tasks[0].section.as_deref(), Some("Foundation"));
        assert_eq!(list.tasks[1].section.as_deref(), Some("Runtime"));
    }

    #[test]
    fn hash_changes_with_completion_and_text() {
        let a = parse_tasks("- [ ] T-001 x\n- [ ] T-002 y\n");
        let b = parse_tasks("- [x] T-001 x\n- [ ] T-002 y\n");
        let c = parse_tasks("- [ ] T-001 x edited\n- [ ] T-002 y\n");
        assert_ne!(a.hash, b.hash);
        assert_ne!(a.hash, c.hash);
        assert_eq!(a.hash, parse_tasks("- [ ] T-001 x\n- [ ] T-002 y\n").hash);
        // Completion hash only reacts to completion changes.
        assert_ne!(a.completion_hash(), b.completion_hash());
        assert_eq!(a.completion_hash(), c.completion_hash());
    }

    #[test]
    fn malformed_lines_ignored() {
        let md = "\
- [ ]missing space
- [] no mark
- [y] wrong mark
* [ ] asterisk marker not supported
- [ ] T-001 valid
";
        let list = parse_tasks(md);
        assert_eq!(list.tasks.len(), 1);
    }

    #[test]
    fn all_complete_and_empty() {
        assert!(TaskList::empty().tasks.is_empty());
        assert!(!TaskList::empty().all_complete());
        assert_eq!(TaskList::empty().next_incomplete(), None);
        let all = parse_tasks("- [x] T-001 a\n- [x] T-002 b\n");
        assert!(all.all_complete());
        let partial = parse_tasks("- [x] T-001 a\n- [ ] T-002 b\n");
        assert!(!partial.all_complete());
    }

    #[test]
    fn uppercase_x_marks_complete() {
        let list = parse_tasks("- [X] T-001 done\n");
        assert!(list.tasks[0].completed);
    }

    #[test]
    fn label_falls_back_to_text() {
        let list = parse_tasks("- [ ] do something without an id token\n");
        assert_eq!(list.tasks[0].label(), "do something without an id token");
        let list2 = parse_tasks("- [ ] T-009 with id\n");
        assert_eq!(list2.tasks[0].label(), "T-009");
    }
}
