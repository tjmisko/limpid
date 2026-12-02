//! Up and Down on the `:` line, as in Vim: they step through earlier lines
//! that start with what was typed before the first step, and stepping past
//! the newest brings the typed text back.

use super::command::LineEditor;
use std::path::PathBuf;

/// Where the `:` line's history is kept.
pub trait CommandHistory {
    /// Every line, oldest first.
    fn load(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// Keep `line` as the newest; returns the whole history after it.
    fn record(&mut self, _line: &str) -> Vec<String> {
        Vec::new()
    }
}

/// Keeps nothing, for pages without a window.
pub struct NoHistory;

impl CommandHistory for NoHistory {}

/// The `command-history` file every window shares.
pub struct FileHistory {
    file: Option<PathBuf>,
}

impl Default for FileHistory {
    fn default() -> Self {
        Self {
            file: limpid_core::command_history::history_file(&crate::paths::paths()),
        }
    }
}

impl CommandHistory for FileHistory {
    fn load(&mut self) -> Vec<String> {
        let Some(file) = &self.file else {
            return Vec::new();
        };
        limpid_core::command_history::load(file)
    }

    fn record(&mut self, line: &str) -> Vec<String> {
        let Some(file) = &self.file else {
            return Vec::new();
        };
        match limpid_core::command_history::record(file, line) {
            Ok(entries) => entries,
            Err(error) => {
                eprintln!("limpid-view: command history: {error}");
                Vec::new()
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct History {
    /// Oldest first.
    entries: Vec<String>,
    browse: Option<Browse>,
}

#[derive(Debug)]
struct Browse {
    /// The text typed before the first step, which entries must start with
    /// and which comes back past the newest.
    typed: String,
    /// The entry shown; `entries.len()` is the typed text.
    at: usize,
}

impl History {
    /// Start over with `entries`, as a prompt opens.
    pub fn open(&mut self, entries: Vec<String>) {
        self.entries = entries;
        self.browse = None;
    }

    pub fn is_browsing(&self) -> bool {
        self.browse.is_some()
    }

    /// Forget the step: the next one matches the line as it is now. Called
    /// after any key that is not a step.
    pub fn stop_browsing(&mut self) {
        self.browse = None;
    }

    /// Show the next older entry that starts with the typed text. Returns
    /// false, and leaves the line, when there is none.
    pub fn older(&mut self, line: &mut LineEditor) -> bool {
        let browse = self.browse.get_or_insert_with(|| Browse {
            typed: line.text().to_owned(),
            at: self.entries.len(),
        });
        let found = self.entries[..browse.at]
            .iter()
            .rposition(|entry| entry.starts_with(&browse.typed) && entry != line.text());
        let Some(at) = found else {
            return false;
        };
        browse.at = at;
        line.set_text(&self.entries[at]);
        true
    }

    /// Show the next newer entry that starts with the typed text, or the
    /// typed text itself past the newest. Returns false when not browsing.
    pub fn newer(&mut self, line: &mut LineEditor) -> bool {
        let Some(browse) = &mut self.browse else {
            return false;
        };
        let start = (browse.at + 1).min(self.entries.len());
        let found = self.entries[start..]
            .iter()
            .position(|entry| entry.starts_with(&browse.typed) && entry != line.text());
        match found {
            Some(offset) => {
                browse.at = start + offset;
                line.set_text(&self.entries[browse.at]);
            }
            None => {
                browse.at = self.entries.len();
                line.set_text(&browse.typed);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(entries: &[&str]) -> History {
        let mut history = History::default();
        history.open(entries.iter().map(|entry| entry.to_string()).collect());
        history
    }

    fn typed(text: &str) -> LineEditor {
        let mut line = LineEditor::default();
        line.insert(text);
        line
    }

    #[test]
    fn should_step_back_through_every_entry_when_the_line_is_empty() {
        let mut history = history(&["q", "ls", "e a.md"]);
        let mut line = typed("");
        assert!(history.older(&mut line));
        assert_eq!(line.text(), "e a.md");
        assert!(history.older(&mut line));
        assert_eq!(line.text(), "ls");
        assert!(history.older(&mut line));
        assert_eq!(line.text(), "q");
        assert!(!history.older(&mut line));
        assert_eq!(line.text(), "q");
    }

    #[test]
    fn should_only_show_entries_starting_with_the_typed_text_when_stepping() {
        let mut history = history(&["e one.md", "ls", "e two.md", "echo"]);
        let mut line = typed("e ");
        assert!(history.older(&mut line));
        assert_eq!(line.text(), "e two.md");
        assert!(history.older(&mut line));
        assert_eq!(line.text(), "e one.md");
        assert!(!history.older(&mut line));
    }

    #[test]
    fn should_bring_back_the_typed_text_when_stepping_past_the_newest() {
        let mut history = history(&["e one.md", "e two.md"]);
        let mut line = typed("e");
        history.older(&mut line);
        history.older(&mut line);
        assert!(history.newer(&mut line));
        assert_eq!(line.text(), "e two.md");
        assert!(history.newer(&mut line));
        assert_eq!(line.text(), "e");
        assert_eq!(line.cursor(), 1);
    }

    #[test]
    fn should_do_nothing_when_stepping_newer_before_older() {
        let mut history = history(&["q"]);
        let mut line = typed("x");
        assert!(!history.newer(&mut line));
        assert_eq!(line.text(), "x");
    }

    #[test]
    fn should_match_the_edited_line_when_a_step_follows_an_edit() {
        let mut history = history(&["b 2", "e a.md", "bd"]);
        let mut line = typed("");
        history.older(&mut line);
        assert_eq!(line.text(), "bd");
        line.backspace();
        history.stop_browsing();
        assert!(history.older(&mut line));
        assert_eq!(line.text(), "bd");
        assert!(history.older(&mut line));
        assert_eq!(line.text(), "b 2");
    }

    #[test]
    fn should_skip_an_entry_equal_to_the_line_when_stepping() {
        let mut history = history(&["q!", "q"]);
        let mut line = typed("q");
        assert!(history.older(&mut line));
        assert_eq!(line.text(), "q!");
    }

    #[test]
    fn should_leave_the_line_alone_when_history_is_empty() {
        let mut history = History::default();
        let mut line = typed("e");
        assert!(!history.older(&mut line));
        assert!(history.newer(&mut line));
        assert_eq!(line.text(), "e");
    }

    #[test]
    fn should_put_the_cursor_at_the_end_when_showing_an_entry() {
        let mut history = history(&["e café.md"]);
        let mut line = typed("");
        history.older(&mut line);
        assert_eq!(line.cursor(), "e café.md".len());
    }
}
