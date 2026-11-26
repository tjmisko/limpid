//! `gf`: find file paths in the agent-written part of a span of a document
//! and resolve them, deterministically, to files on disk.
//!
//! Extraction reads the parsed [`Doc`], never the rendered text, and skips
//! what the user wrote: saved replies and comments ([`BlockKind::Annotation`])
//! and, on an agent page, the quoted prompt under each `# Turn N` heading.
//!
//! Resolution only ever consults the page's own context (the session `cwd`
//! from its meta file, the page's directory, their git root) and never the
//! viewer's working directory, so the same page resolves the same way however
//! limpid was launched. Every result is a file that exists.

use crate::doc::{BlockKind, Doc};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// How sure extraction is that a candidate is meant as a path. Lower is
/// surer; results sort by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// The `href` of a Markdown link: a relative path or `file://` URL.
    Link,
    /// A whole inline code span.
    InlineCode,
    /// A path-shaped token in prose.
    Prose,
    /// A path-shaped token inside a fenced or indented code block.
    CodeBlock,
}

/// One path-like mention found in the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRef {
    /// The mention as written, e.g. `` src/foo.rs:42 ``.
    pub text: String,
    /// The path part, cleaned: no wrapping quotes, trailing punctuation or
    /// location suffix.
    pub path: String,
    pub line: Option<u32>,
    pub col: Option<u32>,
    pub tier: Tier,
    /// Byte offset of the mention's block in `Doc::source`; orders mentions.
    pub at: usize,
}

/// Where relative paths are looked up, in order of preference.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bases {
    /// What `~` expands to.
    pub home: Option<PathBuf>,
    /// Directories a relative path is joined to, first existing match wins.
    pub dirs: Vec<PathBuf>,
    /// The repository searched for bare file names and partial paths.
    pub repo_root: Option<PathBuf>,
}

/// The filesystem as resolution sees it, so tests need no disk.
pub trait Fs {
    fn is_file(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    /// The top of the git work tree holding `dir`, if any.
    fn git_root(&self, dir: &Path) -> Option<PathBuf>;
    /// Files tracked (and untracked but not ignored) under `root`, relative
    /// to it, sorted.
    fn tracked_files(&self, root: &Path) -> Vec<PathBuf>;
}

/// The real filesystem. Caches `git` answers for its lifetime; make one per
/// `gf` press or per page.
#[derive(Default)]
pub struct RealFs {
    _cache: std::cell::RefCell<std::collections::HashMap<PathBuf, Vec<PathBuf>>>,
}

impl Fs for RealFs {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }
    fn git_root(&self, _dir: &Path) -> Option<PathBuf> {
        todo!("git -C dir rev-parse --show-toplevel")
    }
    fn tracked_files(&self, _root: &Path) -> Vec<PathBuf> {
        todo!("git -C root ls-files -z --cached --others --exclude-standard, cached")
    }
}

/// A file `gf` can open: one row of the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Absolute, canonical where possible.
    pub path: PathBuf,
    /// The path relative to the base it matched, or absolute (with `~`) when
    /// it matched none.
    pub label: String,
    /// The first mention's location.
    pub line: Option<u32>,
    pub col: Option<u32>,
    /// Every mention that resolved here, as written, in document order.
    pub mentions: Vec<String>,
}

/// The mentions in the agent-written part of `range` (the focused block or
/// the visual selection), in document order.
pub fn extract(_doc: &Doc, _range: Range<usize>) -> Vec<FileRef> {
    let _ = BlockKind::Rule;
    todo!()
}

/// The lookup bases for a page. `page` is the Markdown file shown, if any;
/// `session_cwd` is the agent session's working directory from the page's
/// meta file; `agent` is true for an agent page.
pub fn bases_for(
    _page: Option<&Path>,
    _session_cwd: Option<&Path>,
    _agent: bool,
    _home: Option<&Path>,
    _fs: &dyn Fs,
) -> Bases {
    todo!()
}

/// Resolve every mention, drop those that match no file, and merge mentions
/// of the same file. Ordered by (best tier, first mention), then path.
pub fn resolve_all(_refs: &[FileRef], _bases: &Bases, _fs: &dyn Fs) -> Vec<Target> {
    todo!()
}
