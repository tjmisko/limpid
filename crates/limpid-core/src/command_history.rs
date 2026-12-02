//! The lines run on the `:` prompt, oldest first, one per line in
//! `command-history` under the data dir. Every window shares the file: it is
//! read when a prompt opens and rewritten with an atomic rename when a line
//! runs. A line run again moves to the end instead of showing twice.

use crate::paths::Paths;
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// How many lines the file keeps.
pub const LIMIT: usize = 200;

static TEMPORARY_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn history_file(paths: &Paths) -> Option<PathBuf> {
    Some(paths.data_dir()?.join("command-history"))
}

/// The lines in `file`, oldest first. A missing or unreadable file is empty.
pub fn load(file: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

/// `entries` with `line` added as the newest, any earlier copy of it removed,
/// and the oldest dropped past [`LIMIT`]. Blank lines and lines with breaks
/// are not kept.
pub fn appended(mut entries: Vec<String>, line: &str) -> Vec<String> {
    if line.trim().is_empty() || line.contains(['\n', '\r']) {
        return entries;
    }
    entries.retain(|entry| entry != line);
    entries.push(line.to_owned());
    let excess = entries.len().saturating_sub(LIMIT);
    entries.drain(..excess);
    entries
}

/// Add `line` to `file` as its newest entry, and return the whole history.
pub fn record(file: &Path, line: &str) -> io::Result<Vec<String>> {
    let entries = appended(load(file), line);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write(file, &entries)?;
    Ok(entries)
}

fn write(file: &Path, entries: &[String]) -> io::Result<()> {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
        return Ok(());
    };
    let temporary = dir.join(format!(
        ".{}-{}-{}",
        name.to_string_lossy(),
        std::process::id(),
        TEMPORARY_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let mut text = String::new();
    for entry in entries {
        text.push_str(entry);
        text.push('\n');
    }
    std::fs::write(&temporary, text)?;
    std::fs::rename(temporary, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "limpid-command-history-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("nested").join("command-history")
    }

    #[test]
    fn should_load_nothing_when_the_file_is_missing() {
        assert!(load(&scratch("missing")).is_empty());
    }

    #[test]
    fn should_create_the_directory_and_keep_order_when_recording() {
        let file = scratch("order");
        record(&file, "e notes.md").unwrap();
        record(&file, "ls").unwrap();
        assert_eq!(load(&file), vec!["e notes.md", "ls"]);
    }

    #[test]
    fn should_move_a_repeated_line_to_the_end_when_recording_it_again() {
        let entries = appended(vec!["a".into(), "b".into(), "c".into()], "a");
        assert_eq!(entries, vec!["b", "c", "a"]);
    }

    #[test]
    fn should_skip_blank_and_multi_line_input_when_appending() {
        let start = vec!["a".to_owned()];
        assert_eq!(appended(start.clone(), ""), start);
        assert_eq!(appended(start.clone(), "   "), start);
        assert_eq!(appended(start.clone(), "x\ny"), start);
        assert_eq!(appended(start.clone(), "x\ry"), start);
    }

    #[test]
    fn should_drop_the_oldest_when_past_the_limit() {
        let entries: Vec<String> = (0..LIMIT).map(|at| at.to_string()).collect();
        let entries = appended(entries, "new");
        assert_eq!(entries.len(), LIMIT);
        assert_eq!(entries.first().map(String::as_str), Some("1"));
        assert_eq!(entries.last().map(String::as_str), Some("new"));
    }

    #[test]
    fn should_skip_blank_lines_when_loading_a_hand_edited_file() {
        let file = scratch("blank");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "a\n\n  \nb\n").unwrap();
        assert_eq!(load(&file), vec!["a", "b"]);
    }

    #[test]
    fn should_keep_multibyte_lines_when_round_tripping() {
        let file = scratch("multibyte");
        record(&file, "e café/日本.md").unwrap();
        assert_eq!(load(&file), vec!["e café/日本.md"]);
    }
}
