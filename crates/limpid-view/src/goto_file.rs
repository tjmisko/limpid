//! `gf`: the view side. Finding targets and launching an external opener sit
//! behind small traits so the page can be tested without a disk or a process.

use limpid_core::{
    doc::{Doc, Mode},
    file_refs::{self, RealFs, Target},
    page_meta,
};
use std::{
    ops::Range,
    path::Path,
    process::{Command, Stdio},
};

/// What a search of a source range found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Files that exist, deduplicated and ordered.
    pub targets: Vec<Target>,
    /// The first path-like mention, as written, even when it resolved to
    /// nothing; names the file in the not-found message.
    pub first_mention: Option<String>,
}

/// Maps a source range of a page to the files it names.
pub trait TargetFinder {
    fn find(&self, doc: &Doc, range: Range<usize>, page: Option<&Path>, mode: Mode) -> Found;
}

/// The real thing: `file_refs` on the real filesystem.
pub struct FileRefsFinder;

impl TargetFinder for FileRefsFinder {
    fn find(&self, doc: &Doc, range: Range<usize>, page: Option<&Path>, mode: Mode) -> Found {
        let home = limpid_platform::dirs::home();
        let session_cwd = page.and_then(|page| page_meta::session_cwd(page, home.as_deref()));
        let fs = RealFs::default();
        let bases = file_refs::bases_for(
            page,
            session_cwd.as_deref(),
            mode == Mode::Agent,
            home.as_deref(),
            &fs,
        );
        let refs = file_refs::extract(doc, range);
        let targets = file_refs::resolve_all(&refs, &bases, &fs);
        Found {
            targets,
            first_mention: refs.first().map(|found| found.text.clone()),
        }
    }
}

/// Runs an external command, detached.
pub trait Opener {
    fn open(&self, argv: &[String]) -> Result<(), String>;
}

pub struct SpawnOpener;

impl Opener for SpawnOpener {
    fn open(&self, argv: &[String]) -> Result<(), String> {
        let (program, args) = argv.split_first().ok_or("open_command is empty")?;
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("could not run {program}: {error}"))
    }
}

/// The opener used when `view.open_command` is unset, for `os` (as in
/// `std::env::consts::OS`).
fn default_template(os: &str) -> &'static str {
    match os {
        "macos" => "open {path}",
        _ => "xdg-open {path}",
    }
}

/// The argv for opening `target`: `template` split on whitespace (no shell),
/// with `{path}`, `{line}` and `{col}` replaced inside each element, so a
/// path with spaces stays one element. Missing line and column are 1.
pub fn expand_command(template: Option<&str>, target: &Target, os: &str) -> Vec<String> {
    let template = template
        .filter(|template| !template.trim().is_empty())
        .unwrap_or_else(|| default_template(os));
    let path = target.path.to_string_lossy();
    let line = target.line.unwrap_or(1).to_string();
    let col = target.col.unwrap_or(1).to_string();
    template
        .split_whitespace()
        .map(|word| {
            word.replace("{path}", &path)
                .replace("{line}", &line)
                .replace("{col}", &col)
        })
        .collect()
}

/// The picker row for a target: its label, `:line` when it has one, and the
/// mentions that differ from the label.
pub fn row_for(target: &Target) -> crate::picker::ListRow {
    let label = match target.line {
        Some(line) => format!("{}:{line}", target.label),
        None => target.label.clone(),
    };
    let differs = target
        .mentions
        .iter()
        .any(|mention| mention != &target.label);
    crate::picker::ListRow {
        label,
        detail: differs.then(|| target.mentions.join(", ")),
    }
}

pub fn current_os() -> &'static str {
    std::env::consts::OS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(path: &str, line: Option<u32>) -> Target {
        Target {
            path: path.into(),
            label: "x".into(),
            line,
            col: None,
            mentions: vec!["x".into()],
        }
    }

    #[test]
    fn should_default_line_and_col_to_one_when_the_target_has_none() {
        let argv = expand_command(
            Some("nvim +{line} {path} {col}"),
            &target("/a/b.rs", None),
            "linux",
        );
        assert_eq!(argv, ["nvim", "+1", "/a/b.rs", "1"]);
        let argv = expand_command(Some("nvim +{line}"), &target("/a/b.rs", Some(42)), "linux");
        assert_eq!(argv, ["nvim", "+42"]);
    }

    #[test]
    fn should_keep_a_path_with_spaces_one_element_when_expanding() {
        let argv = expand_command(Some("ed {path}"), &target("/my dir/a b.rs", None), "linux");
        assert_eq!(argv, ["ed", "/my dir/a b.rs"]);
    }

    #[test]
    fn should_use_the_system_opener_when_no_command_is_set() {
        let t = target("/a/b.rs", None);
        assert_eq!(expand_command(None, &t, "linux"), ["xdg-open", "/a/b.rs"]);
        assert_eq!(expand_command(None, &t, "macos"), ["open", "/a/b.rs"]);
        assert_eq!(
            expand_command(Some("  "), &t, "linux"),
            ["xdg-open", "/a/b.rs"]
        );
    }

    #[test]
    fn should_show_line_and_differing_mentions_when_building_a_row() {
        let mut t = target("/a/b.rs", Some(7));
        let row = row_for(&t);
        assert_eq!(row.label, "x:7");
        assert_eq!(row.detail, None);
        t.mentions = vec!["x".into(), "./x".into()];
        assert_eq!(row_for(&t).detail.as_deref(), Some("x, ./x"));
    }
}
