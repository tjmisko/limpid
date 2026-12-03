use crate::paths::Paths;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};

mod edits;
pub use edits::{BlockEdit, replace_block_with_feedback};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct AgentReplies {
    pub replies: BTreeMap<String, String>,
    pub comments: BTreeMap<String, Comment>,
    /// Source replacements in save order, distinct from comments about text.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<BlockEdit>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    pub text: String,
    pub quote: String,
    pub start_line: usize,
    pub end_line: usize,
}

pub fn compose_message(title: &str, agent: &str, context: &str, replies: &AgentReplies) -> String {
    let mut lines = vec![format!("re: {title} ({agent}, {context})")];
    let mut answers = replies.replies.iter().collect::<Vec<_>>();
    answers.sort_by_key(|(field, _)| {
        field
            .strip_prefix('q')
            .and_then(|number| number.parse::<usize>().ok())
            .unwrap_or(usize::MAX)
    });
    for (field, text) in answers {
        if !text.trim().is_empty() {
            lines.push(format!("{field}: {}", text.trim()));
        }
    }
    let mut comments = replies.comments.iter().collect::<Vec<_>>();
    comments.sort_by_key(|(key, _)| comment_position(key));
    for (key, comment) in comments {
        if comment.text.trim().is_empty() {
            continue;
        }
        let quoted = truncate_words(&comment.quote, 100).replace('"', "\\\"");
        let text = comment
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let location = match comment_turn(key) {
            Some(turn) => format!("{turn}, L{}-{}", comment.start_line, comment.end_line),
            None => format!("L{}-{}", comment.start_line, comment.end_line),
        };
        lines.push(format!(
            "\"{quoted}\" ({location}): user commented: \"{}\"",
            text.replace('"', "\\\"")
        ));
    }
    let edits: Vec<_> = replies
        .edits
        .iter()
        .filter(|edit| edit.before != edit.after)
        .collect();
    if !edits.is_empty() {
        lines
            .push("\nUser edits (already saved in the viewer's copy; diffs in save order):".into());
        for (index, edit) in edits.into_iter().enumerate() {
            let diff = edit.unified_diff();
            let longest = diff.split(|ch| ch != '`').map(str::len).max().unwrap_or(0);
            let fence = "`".repeat(3.max(longest + 1));
            lines.push(format!(
                "\nEdit {} (original L{}-{}):\n{fence}diff\n{diff}{fence}",
                index + 1,
                edit.start_line,
                edit.end_line
            ));
        }
    }
    lines.join("\n")
}

fn comment_turn(key: &str) -> Option<String> {
    let (turn, _) = key.split_once(':')?;
    let number = turn.strip_prefix("turn-")?;
    Some(format!("turn {number}"))
}

fn truncate_words(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut result = String::new();
    for word in text.split_whitespace() {
        let next = if result.is_empty() {
            word.chars().count()
        } else {
            result.chars().count() + 1 + word.chars().count()
        };
        if next > limit {
            break;
        }
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(word);
    }
    if result.is_empty() {
        return text.chars().take(limit).collect::<String>() + "…";
    }
    result.push('…');
    result
}

fn comment_position(key: &str) -> (usize, usize) {
    let (turn_order, range) = if let Some((turn, range)) = key.split_once(':') {
        let turn_order = turn
            .strip_prefix("turn-")
            .and_then(|number| number.parse::<usize>().ok())
            .map(|number| usize::MAX - number)
            .unwrap_or(usize::MAX);
        (turn_order, range)
    } else {
        (0, key)
    };
    let start = range
        .split_once('-')
        .and_then(|(start, _)| start.parse::<usize>().ok())
        .unwrap_or(usize::MAX);
    (turn_order, start)
}

enum AnnotationKind {
    Reply { field: String, text: String },
    Comment { text: String },
}

struct AnnotationSpan {
    start: usize,
    end: usize,
    kind: AnnotationKind,
}

fn parse_annotation(raw: &str) -> Option<AnnotationKind> {
    let raw = raw.trim();
    let (field, body) = if let Some(rest) = raw.strip_prefix("<!-- limpid reply ") {
        let (field, body) = rest.split_once('\n')?;
        if !valid_question_id(field) {
            return None;
        }
        (Some(field.to_owned()), body)
    } else {
        (None, raw.strip_prefix("<!-- limpid comment\n")?)
    };
    let text = body
        .trim_end()
        .strip_suffix("-->")?
        .trim_end()
        .replace("--&gt;", "-->");
    Some(match field {
        Some(field) => AnnotationKind::Reply { field, text },
        None => AnnotationKind::Comment { text },
    })
}

fn annotation_spans(source: &str) -> Vec<AnnotationSpan> {
    if !source.contains("<!-- limpid ") {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut block_start = None;
    for (event, range) in Parser::new(source).into_offset_iter() {
        match event {
            Event::Start(Tag::HtmlBlock) => block_start = Some(range.start),
            Event::End(TagEnd::HtmlBlock) => {
                if let Some(start) = block_start.take()
                    && let Some(kind) = parse_annotation(&source[start..range.end])
                {
                    spans.push(AnnotationSpan {
                        start,
                        end: range.end,
                        kind,
                    });
                }
            }
            _ => {}
        }
    }
    spans
}

pub fn from_file_annotations(source: &str) -> AgentReplies {
    let mut saved = AgentReplies::default();
    let mut cursor = 0;
    let mut line_number = 1;
    let mut preceding_content: Option<(usize, String)> = None;
    for span in annotation_spans(source) {
        for line in source[cursor..span.start].split_inclusive('\n') {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                preceding_content = Some((line_number, trimmed.to_owned()));
            }
            line_number += line.bytes().filter(|byte| *byte == b'\n').count();
        }
        let start_line = line_number;
        line_number += source[span.start..span.end]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        cursor = span.end;
        match span.kind {
            AnnotationKind::Reply { field, text } => {
                saved.replies.insert(field, text);
            }
            AnnotationKind::Comment { text } => {
                let (line, quote) = preceding_content.clone().unwrap_or_default();
                saved.comments.insert(
                    format!("{start_line}-{line_number}"),
                    Comment {
                        text,
                        quote,
                        start_line: line,
                        end_line: line,
                    },
                );
            }
        }
    }
    saved
}

struct ReplyStderr {
    path: PathBuf,
    file: fs::File,
}

impl ReplyStderr {
    fn new() -> std::io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        for _ in 0..100 {
            let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "limpid-reply-{}-{serial}.stderr",
                std::process::id()
            ));
            match limpid_platform::create_private(&path) {
                Ok(file) => return Ok(Self { path, file }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not reserve reply stderr file",
        ))
    }
}

impl Drop for ReplyStderr {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// `PATH` for a reply command, with the directory of the running program
/// first. The default command is `limpid-core send`, and an install into a
/// directory that is not on `PATH` must still find it.
fn path_with_own_directory() -> Option<std::ffi::OsString> {
    let program = std::env::current_exe().ok()?;
    let own = program.parent()?.to_path_buf();
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(own).chain(std::env::split_paths(&inherited))).ok()
}

pub fn deliver_reply(
    command_line: &str,
    message: &str,
    agent: &str,
    session: Option<&str>,
    source: Option<&Path>,
    pane: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    // A reply command may daemonize (wl-copy does) and keep inherited pipes
    // open, so capture stderr in a file instead of waiting for a pipe to close.
    let errors = ReplyStderr::new()?;
    let mut command = limpid_platform::shell(command_line);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::from(errors.file.try_clone()?))
        .env_remove("LIMPID_AGENT")
        .env_remove("LIMPID_SESSION")
        .env_remove("LIMPID_SOURCE")
        .env_remove("LIMPID_PANE")
        .env("LIMPID_AGENT", agent);
    if let Some(path) = path_with_own_directory() {
        command.env("PATH", path);
    }
    if let Some(value) = session {
        command.env("LIMPID_SESSION", value);
    }
    if let Some(value) = source {
        command.env("LIMPID_SOURCE", value);
    }
    if let Some(value) = pane {
        command.env("LIMPID_PANE", value);
    }
    let mut child = command.spawn()?;
    child
        .stdin
        .take()
        .ok_or("reply command has no stdin")?
        .write_all(message.as_bytes())?;
    let status = child.wait()?;
    let stderr = fs::read(&errors.path)?;
    let stderr = String::from_utf8_lossy(&stderr);
    if !status.success() {
        return Err(format!("reply command exited with {status}: {}", stderr.trim()).into());
    }
    Ok(())
}

impl AgentReplies {
    pub fn has_feedback(&self) -> bool {
        self.replies.values().any(|text| !text.trim().is_empty())
            || self
                .comments
                .values()
                .any(|comment| !comment.text.trim().is_empty())
            || self.edits.iter().any(|edit| edit.before != edit.after)
    }

    pub fn load(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(Box::new(error)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        atomic_write(path, &serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}

pub const ANNOTATIONS_ID: &str = "limpid-annotations";

/// The page block that carries replies and comments inside the artifact.
pub fn annotations_block(replies: &AgentReplies) -> String {
    let json = serde_json::to_string(replies)
        .unwrap_or_else(|_| "{}".into())
        .replace('<', "\\u003c");
    format!("<script type=\"application/json\" id=\"{ANNOTATIONS_ID}\">{json}</script>")
}

/// Read the embedded annotations, or an empty set when the page has none.
pub fn read_annotations(html: &str) -> AgentReplies {
    let marker = format!("id=\"{ANNOTATIONS_ID}\"");
    let Some(open) = html.find(&marker) else {
        return AgentReplies::default();
    };
    let Some(head) = html[open..].find('>') else {
        return AgentReplies::default();
    };
    let start = open + head + 1;
    let Some(tail) = html[start..].find("</script>") else {
        return AgentReplies::default();
    };
    serde_json::from_str(html[start..start + tail].trim()).unwrap_or_default()
}

/// Replace the embedded annotations block, appending one when absent.
pub fn write_annotations(html: &str, replies: &AgentReplies) -> String {
    let block = annotations_block(replies);
    let marker = format!("id=\"{ANNOTATIONS_ID}\"");
    if let Some(open) = html.find(&marker)
        && let Some(tag) = html[..open].rfind("<script")
        && let Some(close) = html[open..].find("</script>")
    {
        let end = open + close + "</script>".len();
        return format!("{}{}{}", &html[..tag], block, &html[end..]);
    }
    if let Some(body) = html.rfind("</body>") {
        return format!("{}{}{}", &html[..body], block, &html[body..]);
    }
    format!("{html}{block}")
}

/// Whether `path` is a rendered page that carries its annotations inside it.
fn is_html_page(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "html" || extension == "htm")
}

/// Where a non-HTML page (an agent page the native viewer shows from
/// Markdown) keeps its replies: `<page>.replies.json` next to it.
pub fn sidecar_path(page: &Path) -> PathBuf {
    page.with_extension("replies.json")
}

/// The annotations of a page: embedded in an HTML page, else in its sidecar.
pub fn read_annotations_file(path: &Path) -> Result<AgentReplies, Box<dyn std::error::Error>> {
    if !is_html_page(path) {
        return AgentReplies::load(&sidecar_path(path));
    }
    match fs::read_to_string(path) {
        Ok(html) => Ok(read_annotations(&html)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(AgentReplies::default()),
        Err(error) => Err(Box::new(error)),
    }
}

pub fn write_annotations_file(
    path: &Path,
    replies: &AgentReplies,
) -> Result<(), Box<dyn std::error::Error>> {
    if !is_html_page(path) {
        return replies.save(&sidecar_path(path));
    }
    let html = fs::read_to_string(path)?;
    atomic_write(path, write_annotations(&html, replies).as_bytes())?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct FileRevision {
    pub path: PathBuf,
    pub source: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileAnnotation<'a> {
    Reply { field: &'a str, text: &'a str },
    Comment { text: &'a str },
}

#[derive(Debug, Clone)]
pub enum FileEdit {
    Reply {
        field: String,
        text: String,
    },
    /// A new comment after `byte_end`. `start` is where the block it is about
    /// begins, which says how far a list item indents it.
    Comment {
        start: usize,
        byte_end: usize,
        text: String,
    },
    CommentReplace {
        start: usize,
        end: usize,
        text: String,
    },
    CommentDelete {
        start: usize,
        end: usize,
    },
}

impl FileRevision {
    pub fn open(path: &Path) -> Result<Self, std::io::Error> {
        let path = fs::canonicalize(path)?;
        Ok(Self {
            source: fs::read(&path)?,
            path,
        })
    }

    pub fn open_checked(
        path: &Path,
        expected_hash: &str,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let revision = Self::open(path)?;
        if source_hash(&revision.source) != expected_hash {
            return Err("source changed since it was rendered".into());
        }
        Ok(revision)
    }

    /// Replace a Markdown span from this revision, refusing stale files and
    /// byte ranges that split UTF-8 characters. Return the saved document.
    pub fn replace_range(
        &self,
        range: std::ops::Range<usize>,
        text: &str,
    ) -> Result<String, Box<dyn std::error::Error>> {
        if fs::read(&self.path)? != self.source {
            return Err("source changed since it was rendered".into());
        }
        let mut updated = std::str::from_utf8(&self.source)?.to_owned();
        if updated.get(range.clone()).is_none() {
            return Err("block source range is invalid".into());
        }
        updated.replace_range(range, text);
        atomic_write(&self.path, updated.as_bytes())?;
        Ok(updated)
    }

    pub fn apply(&self, edits: &[FileEdit]) -> Result<(), Box<dyn std::error::Error>> {
        if fs::read(&self.path)? != self.source {
            return Err("source changed since it was rendered".into());
        }
        let source = std::str::from_utf8(&self.source)?;
        let reply_spans = annotation_spans(source)
            .into_iter()
            .filter_map(|AnnotationSpan { start, end, kind }| match kind {
                AnnotationKind::Reply { field, .. } => Some((field, (start, end))),
                _ => None,
            })
            .collect::<std::collections::HashMap<_, _>>();
        enum Op {
            Insert {
                at: usize,
                text: String,
            },
            Replace {
                start: usize,
                end: usize,
                text: String,
            },
        }
        let mut operations = Vec::new();
        for edit in edits {
            match edit {
                FileEdit::Reply { field, text } => {
                    if !valid_question_id(field) {
                        return Err("invalid question id".into());
                    }
                    if let Some((start, end)) = reply_spans.get(field) {
                        let suffix = if source[*start..*end].ends_with('\n') {
                            "\n"
                        } else {
                            ""
                        };
                        operations.push(Op::Replace {
                            start: *start,
                            end: *end,
                            text: format!(
                                "<!-- limpid reply {field}\n{}\n-->{suffix}",
                                escape_comment(text)
                            ),
                        });
                    } else {
                        operations.push(Op::Insert {
                            at: self.source.len(),
                            text: format!(
                                "\n\n<!-- limpid reply {field}\n{}\n-->\n",
                                escape_comment(text)
                            ),
                        });
                    }
                }
                FileEdit::Comment {
                    start,
                    byte_end,
                    text,
                } => {
                    if *byte_end > self.source.len() || !source.is_char_boundary(*byte_end) {
                        return Err("annotation source range is invalid".into());
                    }
                    let indent = list_indent(source, *start);
                    operations.push(Op::Insert {
                        at: *byte_end,
                        text: format!("\n\n{}", indented(&comment_block(text), indent, true)),
                    });
                }
                FileEdit::CommentReplace { start, end, text } => {
                    check_annotation_range(source, *start, *end)?;
                    let suffix = if source[*start..*end].ends_with('\n') {
                        "\n"
                    } else {
                        ""
                    };
                    let indent = list_indent(source, *start);
                    operations.push(Op::Replace {
                        start: *start,
                        end: *end,
                        text: format!(
                            "{}{suffix}",
                            indented(comment_block(text).trim_end_matches('\n'), indent, false)
                        ),
                    });
                }
                FileEdit::CommentDelete { start, end } => {
                    check_annotation_range(source, *start, *end)?;
                    operations.push(Op::Replace {
                        start: *start,
                        end: *end,
                        text: String::new(),
                    });
                }
            }
        }
        operations.sort_by_key(|operation| match operation {
            Op::Insert { at, .. } => *at,
            Op::Replace { start, .. } => *start,
        });
        let mut updated = Vec::with_capacity(self.source.len());
        let mut cursor = 0;
        for operation in operations {
            let (start, end, text) = match operation {
                Op::Insert { at, text } => (at, at, text),
                Op::Replace { start, end, text } => (start, end, text),
            };
            if start < cursor || end < start || end > self.source.len() {
                return Err("annotation source range is invalid".into());
            }
            updated.extend_from_slice(&self.source[cursor..start]);
            updated.extend_from_slice(text.as_bytes());
            cursor = end;
        }
        updated.extend_from_slice(&self.source[cursor..]);
        atomic_write(&self.path, &updated)?;
        Ok(())
    }

    pub fn insert_after(
        &self,
        byte_end: usize,
        annotation: FileAnnotation<'_>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if fs::read(&self.path)? != self.source {
            return Err("source changed since it was rendered".into());
        }
        if byte_end > self.source.len()
            || !std::str::from_utf8(&self.source)?.is_char_boundary(byte_end)
        {
            return Err("annotation source range is invalid".into());
        }
        let comment = match annotation {
            FileAnnotation::Reply { field, text } => {
                if !valid_question_id(field) {
                    return Err("invalid question id".into());
                }
                format!(
                    "\n\n<!-- limpid reply {field}\n{}\n-->\n",
                    escape_comment(text)
                )
            }
            FileAnnotation::Comment { text } => {
                format!("\n\n<!-- limpid comment\n{}\n-->\n", escape_comment(text))
            }
        };
        let mut updated = Vec::with_capacity(self.source.len() + comment.len());
        updated.extend_from_slice(&self.source[..byte_end]);
        updated.extend_from_slice(comment.as_bytes());
        updated.extend_from_slice(&self.source[byte_end..]);
        atomic_write(&self.path, &updated)?;
        Ok(())
    }

    pub fn upsert_reply(
        &self,
        byte_end: usize,
        field: &str,
        text: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if !valid_question_id(field) {
            return Err("invalid question id".into());
        }
        if fs::read(&self.path)? != self.source {
            return Err("source changed since it was rendered".into());
        }
        let source = std::str::from_utf8(&self.source)?;
        let mut existing = annotation_spans(source)
            .into_iter()
            .filter(|span| {
                matches!(&span.kind, AnnotationKind::Reply { field: saved, .. } if saved == field)
            })
            .collect::<Vec<_>>();
        if let Some(AnnotationSpan { start, end, .. }) = existing.pop() {
            let suffix = if source[start..end].ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let replacement = format!(
                "<!-- limpid reply {field}\n{}\n-->{suffix}",
                escape_comment(text)
            );
            let mut updated = Vec::with_capacity(self.source.len() + replacement.len());
            let mut cursor = 0;
            for earlier in existing {
                updated.extend_from_slice(&self.source[cursor..earlier.start]);
                cursor = earlier.end;
            }
            updated.extend_from_slice(&self.source[cursor..start]);
            updated.extend_from_slice(replacement.as_bytes());
            updated.extend_from_slice(&self.source[end..]);
            atomic_write(&self.path, &updated)?;
            Ok(())
        } else {
            self.insert_after(byte_end, FileAnnotation::Reply { field, text })
        }
    }
}

pub fn source_hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

pub fn valid_question_id(field: &str) -> bool {
    field
        .strip_prefix('q')
        .and_then(|digits| digits.parse::<usize>().ok().map(|number| (digits, number)))
        .is_some_and(|(digits, number)| number > 0 && number.to_string() == digits)
}

fn escape_comment(text: &str) -> String {
    text.replace("-->", "--&gt;")
}

/// The comment as it is written to the file, ending in a newline.
fn comment_block(text: &str) -> String {
    format!("<!-- limpid comment\n{}\n-->\n", escape_comment(text))
}

/// How far a comment about the block starting at `start` is indented: the
/// width of the list markers and spaces before it on its line, so a comment
/// on a list item stays inside the item. Zero at the left margin and inside
/// quotes.
fn list_indent(source: &str, start: usize) -> usize {
    let Some(before) = source.get(..start) else {
        return 0;
    };
    let line = before.rsplit('\n').next().unwrap_or("");
    if line.contains('>') {
        return 0;
    }
    let marker = ["[ ] ", "[x] ", "[X] "]
        .iter()
        .find(|marker| line.ends_with(*marker))
        .map_or(0, |marker| marker.len());
    line.len() - marker
}

/// `text` with `indent` spaces before every line that has text, the first
/// one only when `first` says so.
fn indented(text: &str, indent: usize, first: bool) -> String {
    if indent == 0 {
        return text.to_owned();
    }
    let pad = " ".repeat(indent);
    let mut out = String::with_capacity(text.len() + indent * 4);
    for (at, line) in text.split('\n').enumerate() {
        if at > 0 {
            out.push('\n');
        }
        if !line.is_empty() && (at > 0 || first) {
            out.push_str(&pad);
        }
        out.push_str(line);
    }
    out
}

fn check_annotation_range(
    source: &str,
    start: usize,
    end: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    if start > end
        || end > source.len()
        || !source.is_char_boundary(start)
        || !source.is_char_boundary(end)
    {
        return Err("annotation source range is invalid".into());
    }
    Ok(())
}

/// Replace `path` atomically with `bytes`.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    atomic_write(path, bytes)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("destination has no parent"))?;
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("destination has no filename"))?
        .to_string_lossy();
    for attempt in 0..100u32 {
        let temp = parent.join(format!(
            ".{name}.limpid-{}-{attempt}.tmp",
            std::process::id()
        ));
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        if let Ok(metadata) = fs::metadata(path)
            && let Err(error) = file.set_permissions(metadata.permissions())
        {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        let result = file
            .write_all(bytes)
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(&temp, path));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        return result;
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not reserve temporary file",
    ))
}

// Pending-state helpers shared by every viewer. They take a `Handoff` (the page
// being viewed) and a JSON value of the shape the page's pending buffer has.
use crate::transport::{
    FeedbackOutcome, FeedbackSignal, Handoff, send_feedback, send_feedback_checked,
};
use std::error::Error;

pub fn save_reply(
    paths: &Paths,
    request: &mut Handoff,
    field: &str,
    text: &str,
    source_range: &str,
) -> Result<bool, Box<dyn Error>> {
    if !valid_question_id(field) {
        return Err("invalid question id".into());
    }
    if let (Some(source), Some(hash)) = (&request.source, &request.source_hash) {
        let end = source_range
            .split_once('-')
            .ok_or("invalid source range")?
            .1
            .parse::<usize>()?;
        let revision = FileRevision::open_checked(source, hash)?;
        revision.upsert_reply(end, field, text)?;
        let updated = fs::read_to_string(source)?;
        let config_dir = paths.config_dir();
        let settings = config_dir
            .as_deref()
            .map(crate::settings::Settings::load_from)
            .transpose()?
            .unwrap_or_default();
        let rendered = crate::render::render_with_paths(
            &updated,
            crate::render::RenderMode::File,
            &settings.questions.headings,
            paths,
        );
        let html = crate::render::page_with_paths(&rendered, "", paths);
        let cache = request
            .path
            .parent()
            .ok_or("page has no parent directory")?;
        fs::write(
            &request.path,
            crate::render::externalize_assets(&html, cache, paths)?,
        )?;
        request.source_hash = Some(source_hash(updated.as_bytes()));
        return Ok(true);
    } else {
        let mut replies = read_annotations_file(&request.path)?;
        replies.replies.insert(field.to_owned(), text.to_owned());
        write_annotations_file(&request.path, &replies)?;
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
pub fn save_comment(
    paths: &Paths,
    request: &mut Handoff,
    range: &str,
    turn: &str,
    quote: &str,
    text: &str,
    line_start: usize,
    line_end: usize,
) -> Result<bool, Box<dyn Error>> {
    let (_, end) = range.split_once('-').ok_or("invalid source range")?;
    let end = end.parse::<usize>()?;
    if let (Some(source), Some(hash)) = (&request.source, &request.source_hash) {
        let revision = FileRevision::open_checked(source, hash)?;
        revision.insert_after(end, FileAnnotation::Comment { text })?;
        let updated = fs::read_to_string(source)?;
        let config_dir = paths.config_dir();
        let settings = config_dir
            .as_deref()
            .map(crate::settings::Settings::load_from)
            .transpose()?
            .unwrap_or_default();
        let rendered = crate::render::render_with_paths(
            &updated,
            crate::render::RenderMode::File,
            &settings.questions.headings,
            paths,
        );
        let html = crate::render::page_with_paths(&rendered, "", paths);
        let cache = request
            .path
            .parent()
            .ok_or("page has no parent directory")?;
        fs::write(
            &request.path,
            crate::render::externalize_assets(&html, cache, paths)?,
        )?;
        request.source_hash = Some(source_hash(updated.as_bytes()));
        return Ok(true);
    }
    let mut replies = read_annotations_file(&request.path)?;
    let key = if turn.is_empty() {
        range.to_owned()
    } else {
        format!("{turn}:{range}")
    };
    replies.comments.insert(
        key,
        Comment {
            text: text.to_owned(),
            quote: quote.to_owned(),
            start_line: line_start,
            end_line: line_end,
        },
    );
    write_annotations_file(&request.path, &replies)?;
    Ok(false)
}

pub fn has_feedback(request: &Handoff) -> Result<bool, Box<dyn Error>> {
    Ok(saved_replies(request)?.has_feedback())
}

pub const DELIVERED_HASH: &str = "delivered_hash";

pub fn feedback_hash(replies: &AgentReplies) -> String {
    source_hash(&serde_json::to_vec(replies).unwrap_or_default())
}

pub fn delivered_hash(request: &Handoff) -> Result<Option<String>, Box<dyn Error>> {
    Ok(page_meta(request)?
        .get(DELIVERED_HASH)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned))
}

pub fn feedback_changed(request: &Handoff) -> Result<bool, Box<dyn Error>> {
    let saved = saved_replies(request)?;
    if !saved.has_feedback() {
        return Ok(false);
    }
    Ok(delivered_hash(request)?.as_deref() != Some(feedback_hash(&saved).as_str()))
}

pub fn record_delivered(request: &Handoff) -> Result<(), Box<dyn Error>> {
    let saved = saved_replies(request)?;
    if !saved.has_feedback() {
        return Ok(());
    }
    let mut path = request.path.clone();
    path.set_extension("meta.json");
    let Ok(bytes) = fs::read(&path) else {
        return Ok(());
    };
    let mut meta: serde_json::Value = serde_json::from_slice(&bytes)?;
    let Some(object) = meta.as_object_mut() else {
        return Ok(());
    };
    object.insert(
        DELIVERED_HASH.into(),
        serde_json::Value::String(feedback_hash(&saved)),
    );
    atomic_write(&path, &serde_json::to_vec_pretty(&meta)?)?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    NoFeedback,
    Unchanged,
    Sent,
}

/// Sends the page's feedback when it changed since the last delivery. A thin
/// wrapper over [`deliver_changed_checked`] for callers that only need to
/// know whether it worked.
pub fn deliver_changed_with(
    request: &Handoff,
    title: &str,
    command: &str,
) -> Result<Delivery, Box<dyn Error>> {
    match deliver_changed_checked(request, title, command, crate::transport::FEEDBACK_TIMEOUT)? {
        CheckedDelivery::NoFeedback => Ok(Delivery::NoFeedback),
        CheckedDelivery::Unchanged => Ok(Delivery::Unchanged),
        CheckedDelivery::Attempted(report) if report.delivered() => Ok(Delivery::Sent),
        CheckedDelivery::Attempted(report) => Err(report
            .error
            .unwrap_or_else(|| "feedback was not delivered".into())
            .into()),
    }
}

/// Which route carried a delivery attempt to the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryVia {
    /// The agent's feedback listener accepted the prompt.
    Socket,
    /// The reply command (typing into the pane, or the clipboard) succeeded.
    Pane,
    /// Neither route worked: the agent did not get the feedback.
    None,
}

/// One delivery attempt: the route that carried it, what the listener said,
/// and the error when it failed. Plain data, so a worker thread can send it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryReport {
    pub via: DeliveryVia,
    /// `None` when the page names no feedback socket.
    pub socket_outcome: Option<FeedbackOutcome>,
    /// Why delivery failed, or a problem recording a delivery that worked.
    pub error: Option<String>,
    /// [`feedback_hash`] of the feedback this attempt sent.
    pub feedback_hash: String,
}

impl DeliveryReport {
    pub fn delivered(&self) -> bool {
        self.via != DeliveryVia::None
    }
}

/// The result of [`deliver_changed_checked`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckedDelivery {
    NoFeedback,
    Unchanged,
    Attempted(DeliveryReport),
}

/// Sends the page's changed feedback through its feedback socket, waiting up
/// to `wait` for the listener, then through the reply command when the socket
/// did not accept it. Records the delivery in the meta when it worked.
///
/// `Err` means nothing was attempted (the feedback could not be read, or the
/// page is a remote preview). Safe to call from a worker thread.
pub fn deliver_changed_checked(
    request: &Handoff,
    title: &str,
    command: &str,
    wait: std::time::Duration,
) -> Result<CheckedDelivery, String> {
    let saved = saved_replies(request).map_err(|error| error.to_string())?;
    if !saved.has_feedback() {
        return Ok(CheckedDelivery::NoFeedback);
    }
    let hash = feedback_hash(&saved);
    let delivered = delivered_hash(request).map_err(|error| error.to_string())?;
    if delivered.as_deref() == Some(hash.as_str()) {
        return Ok(CheckedDelivery::Unchanged);
    }
    let message = compose_for_page(request, title, &saved).map_err(|error| error.to_string())?;
    let mut report = deliver_or_wake_checked(request, &message, command, wait)?;
    report.feedback_hash = hash;
    if !report.delivered() {
        return Ok(CheckedDelivery::Attempted(report));
    }
    if let Err(error) = record_delivered(request) {
        report.error = Some(format!(
            "delivered, but could not record the delivery: {error}"
        ));
    }
    Ok(CheckedDelivery::Attempted(report))
}

/// [`deliver_changed_checked`], then one line in the delivery log and
/// `last_delivery` in the meta for the attempt. Logging problems are printed,
/// never returned: they must not hide whether the agent got the feedback.
pub fn deliver_changed_logged(
    paths: &Paths,
    request: &Handoff,
    title: &str,
    command: &str,
    wait: std::time::Duration,
) -> Result<CheckedDelivery, String> {
    let checked = deliver_changed_checked(request, title, command, wait)?;
    if let CheckedDelivery::Attempted(report) = &checked
        && let Err(error) = crate::delivery_log::record_attempt(paths, request, report)
    {
        eprintln!("limpid: could not log the delivery attempt: {error}");
    }
    Ok(checked)
}

/// The socket → reply command chain of [`deliver_or_wake_with`], reporting
/// each step instead of folding them into one error.
fn deliver_or_wake_checked(
    request: &Handoff,
    message: &str,
    command: &str,
    wait: std::time::Duration,
) -> Result<DeliveryReport, String> {
    let meta = delivery_meta(request).map_err(|error| error.to_string())?;
    let socket_outcome = meta
        .get("feedback_sock")
        .and_then(serde_json::Value::as_str)
        .filter(|socket| !socket.is_empty())
        .map(|socket| {
            let signal = FeedbackSignal {
                page: request.path.clone(),
                message: wake_message(&request.path, message),
            };
            send_feedback_checked(Path::new(socket), &signal, wait)
        });
    if socket_outcome == Some(FeedbackOutcome::Accepted) {
        return Ok(DeliveryReport {
            via: DeliveryVia::Socket,
            socket_outcome,
            error: None,
            feedback_hash: String::new(),
        });
    }
    let pane_message = if meta.get("agent").and_then(serde_json::Value::as_str) == Some("codex") {
        wake_message(&request.path, message)
    } else {
        message.to_owned()
    };
    let Err(pane_error) = deliver_with_command(request, &pane_message, command) else {
        return Ok(DeliveryReport {
            via: DeliveryVia::Pane,
            socket_outcome,
            error: None,
            feedback_hash: String::new(),
        });
    };
    let error = match socket_failure(socket_outcome.as_ref()) {
        Some(socket_error) => format!("agent socket: {socket_error}; reply command: {pane_error}"),
        None => format!("reply command: {pane_error}"),
    };
    Ok(DeliveryReport {
        via: DeliveryVia::None,
        socket_outcome,
        error: Some(error),
        feedback_hash: String::new(),
    })
}

fn socket_failure(outcome: Option<&FeedbackOutcome>) -> Option<&str> {
    match outcome? {
        FeedbackOutcome::Accepted => None,
        FeedbackOutcome::NotDelivered(reason)
        | FeedbackOutcome::Refused(reason)
        | FeedbackOutcome::Uncertain(reason) => Some(reason),
    }
}

/// Where a page's feedback is pushed after it is saved locally: the page was
/// opened from another machine, and that machine's launcher holds the route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteTarget {
    pub save_sock: Option<PathBuf>,
    pub instance: String,
    pub page_id: String,
}

pub fn remote_target(request: &Handoff) -> Result<Option<RemoteTarget>, Box<dyn Error>> {
    let meta = page_meta(request)?;
    let Some(remote) = meta.get("remote").filter(|remote| !remote.is_null()) else {
        return Ok(None);
    };
    let text = |key: &str| remote.get(key).and_then(serde_json::Value::as_str);
    let (Some(instance), Some(page_id)) = (text("instance"), text("page_id")) else {
        return Ok(None);
    };
    Ok(Some(RemoteTarget {
        save_sock: text("save_sock").map(PathBuf::from),
        instance: instance.to_owned(),
        page_id: page_id.to_owned(),
    }))
}

pub fn page_meta(request: &Handoff) -> Result<serde_json::Value, Box<dyn Error>> {
    let mut path = request.path.clone();
    path.set_extension("meta.json");
    match fs::read(&path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::Value::Null),
        Err(error) => Err(error.into()),
    }
}

/// The message for `replies` with the page's agent and turn named in its
/// first line. An agent page's message leads with a link to the page that
/// names the response by its position in the session, so it still points at
/// the right response after later turns or a `/clear`.
pub fn compose_for_page(
    request: &Handoff,
    title: &str,
    replies: &AgentReplies,
) -> Result<String, Box<dyn Error>> {
    let meta = page_meta(request)?;
    let agent = meta
        .get("agent")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("file");
    if agent == "file" {
        return Ok(compose_message(title, agent, "file", replies));
    }
    let spec = meta
        .get("turn_spec")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("0");
    let context = format!("turn {}", if spec.is_empty() { "0" } else { spec });
    Ok(format!(
        "{}\n{}",
        crate::page_meta::response_link(&meta, &request.path),
        compose_message(title, agent, &context, replies)
    ))
}

/// The feedback saved for the page: in-file annotations of a Markdown file,
/// else the page's own annotations.
pub fn saved_replies(request: &Handoff) -> Result<AgentReplies, Box<dyn Error>> {
    if let Some(source) = &request.source {
        return read_file_feedback(source, &request.path);
    }
    read_annotations_file(&request.path)
}

/// In-file answers and comments plus the source-edit journal beside the page.
pub fn read_file_feedback(source: &Path, page: &Path) -> Result<AgentReplies, Box<dyn Error>> {
    let mut saved = from_file_annotations(&fs::read_to_string(source)?);
    saved.edits = AgentReplies::load(&sidecar_path(page))?.edits;
    Ok(saved)
}

pub fn compose_review(request: &Handoff, title: &str) -> Result<String, Box<dyn Error>> {
    compose_for_page(request, title, &saved_replies(request)?)
}

/// Export saved feedback beside its source (or cached page). The file is
/// replaced atomically before the optional hook runs; hook failure retains it.
pub fn export_feedback(
    request: &Handoff,
    title: &str,
    hook: &str,
) -> Result<PathBuf, Box<dyn Error>> {
    let saved = saved_replies(request)?;
    if !saved.has_feedback() {
        return Err("no feedback to export".into());
    }
    let base = request.source.as_ref().unwrap_or(&request.path);
    let message = format!(
        "{}\n\nOriginal file: {}\nApply this feedback to the original file. This feedback is complete; only read the original file if something is unclear.",
        compose_for_page(request, title, &saved)?,
        base.display(),
    );
    let mut name = base.as_os_str().to_os_string();
    name.push(".feedback.md");
    let path = PathBuf::from(name);
    atomic_write(&path, message.as_bytes())?;
    if !hook.trim().is_empty() {
        deliver_reply(hook, &message, "file", None, Some(base), None).map_err(|error| {
            format!(
                "exported to {}, but export hook failed: {error}",
                path.display()
            )
        })?;
    }
    Ok(path)
}

/// Saved feedback for the clipboard: a Markdown link to the original file,
/// then the composed feedback. Nothing is written to disk and no hook runs.
pub fn copy_feedback_text(request: &Handoff, title: &str) -> Result<String, Box<dyn Error>> {
    let saved = saved_replies(request)?;
    if !saved.has_feedback() {
        return Err("no feedback to copy".into());
    }
    copied_feedback(request, title, &saved)
}

/// `replies` composed as they are sent, led by a link to the original file.
/// An agent page's message already leads with a link to the response, so it
/// gets no second one.
fn copied_feedback(
    request: &Handoff,
    title: &str,
    replies: &AgentReplies,
) -> Result<String, Box<dyn Error>> {
    let composed = compose_for_page(request, title, replies)?;
    // An agent page's message already leads with a link to the response.
    if is_agent_page(request)? {
        return Ok(composed);
    }
    let base = request.source.as_ref().unwrap_or(&request.path);
    Ok(format!("{}\n\n{composed}", file_link(base)))
}

fn is_agent_page(request: &Handoff) -> Result<bool, Box<dyn Error>> {
    let meta = page_meta(request)?;
    let agent = meta
        .get("agent")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("file");
    Ok(agent != "file")
}

/// A Markdown link to `path`, its text the path itself, for the head of
/// copied text.
pub fn file_link(path: &Path) -> String {
    let text = path
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    format!("[{text}]({})", crate::page_meta::file_url(path))
}

pub fn replies_from_value(value: &serde_json::Value) -> Result<AgentReplies, Box<dyn Error>> {
    let mut replies = AgentReplies::default();
    if let Some(map) = value.get("replies").and_then(serde_json::Value::as_object) {
        for (field, text) in map {
            if !valid_question_id(field) {
                return Err("invalid question id".into());
            }
            if let Some(text) = text.as_str() {
                replies.replies.insert(field.clone(), text.to_owned());
            }
        }
    }
    if let Some(list) = value.get("comments").and_then(serde_json::Value::as_array) {
        for item in list {
            let (Some(src), Some(text)) = (
                item.get("src").and_then(serde_json::Value::as_str),
                item.get("text").and_then(serde_json::Value::as_str),
            ) else {
                continue;
            };
            let turn = item
                .get("turn")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let key = if turn.is_empty() {
                src.to_owned()
            } else {
                format!("{turn}:{src}")
            };
            replies.comments.insert(
                key,
                Comment {
                    text: text.to_owned(),
                    quote: item
                        .get("quote")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    start_line: item
                        .get("lineStart")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0) as usize,
                    end_line: item
                        .get("lineEnd")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0) as usize,
                },
            );
        }
    }
    Ok(replies)
}

pub fn compose_pending(
    request: &Handoff,
    title: &str,
    value: &serde_json::Value,
) -> Result<String, Box<dyn Error>> {
    compose_for_page(request, title, &replies_from_value(value)?)
}

pub fn save_pending(
    paths: &Paths,
    request: &mut Handoff,
    value: &serde_json::Value,
) -> Result<bool, Box<dyn Error>> {
    let replies = replies_from_value(value)?;
    let comments = value
        .get("comments")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let deletions = value
        .get("deletions")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let (Some(source), Some(hash)) = (request.source.clone(), request.source_hash.clone()) {
        let mut edits = Vec::new();
        for (field, text) in &replies.replies {
            edits.push(FileEdit::Reply {
                field: field.clone(),
                text: text.clone(),
            });
        }
        for item in &comments {
            let Some(text) = item.get("text").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let key = item
                .get("key")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if let Some(range) = key.strip_prefix("file:") {
                let (start, end) = parse_range(range)?;
                edits.push(FileEdit::CommentReplace {
                    start,
                    end,
                    text: text.to_owned(),
                });
                continue;
            }
            let Some(src) = item.get("src").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let (start, byte_end) = src.split_once('-').ok_or("invalid source range")?;
            let start = start.parse::<usize>()?;
            let byte_end = byte_end.parse::<usize>()?;
            edits.push(FileEdit::Comment {
                start,
                byte_end,
                text: text.to_owned(),
            });
        }
        for key in &deletions {
            let Some(range) = key.as_str().and_then(|key| key.strip_prefix("file:")) else {
                continue;
            };
            let (start, end) = parse_range(range)?;
            edits.push(FileEdit::CommentDelete { start, end });
        }
        let revision = FileRevision::open_checked(&source, &hash)?;
        revision.apply(&edits)?;
        rerender_file(paths, request, &source)?;
        Ok(true)
    } else {
        let mut saved = read_annotations_file(&request.path)?;
        for (field, text) in replies.replies {
            saved.replies.insert(field, text);
        }
        for (key, comment) in replies.comments {
            saved.comments.insert(key, comment);
        }
        for key in &deletions {
            if let Some(key) = key.as_str() {
                saved.comments.remove(key);
            }
        }
        write_annotations_file(&request.path, &saved)?;
        Ok(false)
    }
}

pub fn parse_range(range: &str) -> Result<(usize, usize), Box<dyn Error>> {
    let (start, end) = range.split_once('-').ok_or("invalid source range")?;
    Ok((start.parse()?, end.parse()?))
}

pub fn rerender_file(
    paths: &Paths,
    request: &mut Handoff,
    source: &Path,
) -> Result<(), Box<dyn Error>> {
    let updated = fs::read_to_string(source)?;
    if request.path == source {
        // The page is the Markdown itself (the native viewer): nothing to render.
        request.source_hash = Some(source_hash(updated.as_bytes()));
        return Ok(());
    }
    let config_dir = paths.config_dir();
    let settings = config_dir
        .as_deref()
        .map(crate::settings::Settings::load_from)
        .transpose()?
        .unwrap_or_default();
    let rendered = crate::render::render_with_paths(
        &updated,
        crate::render::RenderMode::File,
        &settings.questions.headings,
        paths,
    );
    let html = crate::render::page_with_paths(&rendered, "", paths);
    let cache = request
        .path
        .parent()
        .ok_or("page has no parent directory")?;
    fs::write(
        &request.path,
        crate::render::externalize_assets(&html, cache, paths)?,
    )?;
    request.source_hash = Some(source_hash(updated.as_bytes()));
    Ok(())
}

pub fn wake_message(page: &Path, message: &str) -> String {
    format!(
        "{message}\n\nThis feedback is complete; only run `limpid-core feedback {}` if something is unclear.",
        page.display()
    )
}

pub fn deliver_or_wake(
    paths: &Paths,
    request: &Handoff,
    message: &str,
) -> Result<(), Box<dyn Error>> {
    let settings = load_settings(paths)?;
    deliver_or_wake_with(request, message, &settings.reply.command)
}

fn load_settings(paths: &Paths) -> Result<crate::settings::Settings, Box<dyn Error>> {
    match paths.config_dir() {
        Some(dir) => crate::settings::Settings::load_from(&dir),
        None => Ok(crate::settings::Settings::default()),
    }
}

/// A page imported over the bridge is a read-only preview until the return
/// path exists; it must never reach a local pane, clipboard or listener.
fn delivery_meta(request: &Handoff) -> Result<serde_json::Value, Box<dyn Error>> {
    let meta = page_meta(request)?;
    if meta.get("remote").is_some_and(|remote| !remote.is_null()) {
        return Err("remote page preview: submission is unavailable".into());
    }
    Ok(meta)
}

pub fn deliver_or_wake_with(
    request: &Handoff,
    message: &str,
    command: &str,
) -> Result<(), Box<dyn Error>> {
    let meta = delivery_meta(request)?;
    if let Some(socket) = meta
        .get("feedback_sock")
        .and_then(serde_json::Value::as_str)
        .filter(|socket| !socket.is_empty())
    {
        let signal = FeedbackSignal {
            page: request.path.clone(),
            message: wake_message(&request.path, message),
        };
        if let Ok(true) = send_feedback(Path::new(socket), &signal) {
            return Ok(());
        }
    }
    if meta.get("agent").and_then(serde_json::Value::as_str) == Some("codex") {
        return deliver_with_command(request, &wake_message(&request.path, message), command);
    }
    deliver_with_command(request, message, command)
}

pub fn deliver(paths: &Paths, request: &Handoff, message: &str) -> Result<(), Box<dyn Error>> {
    let settings = load_settings(paths)?;
    deliver_with_command(request, message, &settings.reply.command)
}

pub fn deliver_with_command(
    request: &Handoff,
    message: &str,
    command: &str,
) -> Result<(), Box<dyn Error>> {
    let meta = delivery_meta(request)?;
    let source = request.source.clone().or_else(|| {
        meta.get("source")
            .and_then(serde_json::Value::as_str)
            .map(std::path::PathBuf::from)
    });
    deliver_reply(
        command,
        message,
        meta.get("agent")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("file"),
        meta.get("session_id").and_then(serde_json::Value::as_str),
        source.as_deref(),
        request.pane.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Scheme;
    #[cfg(unix)]
    use std::os::unix::net::UnixListener;

    #[test]
    fn should_percent_encode_spaces_brackets_and_unicode_when_building_a_file_url() {
        assert_eq!(
            crate::page_meta::file_url(Path::new("/a/b-c_d.e~f.md")),
            "file:///a/b-c_d.e~f.md"
        );
        assert_eq!(
            crate::page_meta::file_url(Path::new("/my notes/[draft] (1).md")),
            "file:///my%20notes/%5Bdraft%5D%20%281%29.md"
        );
        assert_eq!(
            crate::page_meta::file_url(Path::new("/café.md")),
            "file:///caf%C3%A9.md"
        );
    }

    #[test]
    fn should_escape_brackets_in_the_link_text_when_linking_a_file() {
        assert_eq!(
            file_link(Path::new("/a/[draft].md")),
            "[/a/\\[draft\\].md](file:///a/%5Bdraft%5D.md)"
        );
    }

    #[test]
    fn block_replacement_checks_utf8_ranges_and_rejects_a_changed_revision() {
        let dir =
            std::env::temp_dir().join(format!("limpid-block-revision-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("document.md");
        fs::write(&path, "before\n\ncafé\n\nafter\n").unwrap();
        let revision = FileRevision::open(&path).unwrap();
        assert!(
            revision.replace_range(8..12, "bad").is_err(),
            "range splits é"
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "before\n\ncafé\n\nafter\n"
        );
        assert_eq!(
            revision.replace_range(8..13, "better").unwrap(),
            "before\n\nbetter\n\nafter\n"
        );
        assert!(revision.replace_range(8..13, "stale").is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "before\n\nbetter\n\nafter\n"
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn file_replies_are_atomic_escaped_and_refuse_stale_content() {
        let path = std::env::temp_dir().join(format!("limpid-replies-{}.md", std::process::id()));
        fs::write(&path, "## Questions\n\n1. Pick?\n").unwrap();
        let revision =
            FileRevision::open_checked(&path, &source_hash(&fs::read(&path).unwrap())).unwrap();
        for field in ["q", "q0", "q01", "q-1", "q184467440737095516160"] {
            assert!(
                revision
                    .insert_after(0, FileAnnotation::Reply { field, text: "bad" })
                    .unwrap_err()
                    .to_string()
                    .contains("invalid question id")
            );
        }
        revision
            .insert_after(
                revision.source.len(),
                FileAnnotation::Reply {
                    field: "q1",
                    text: "A --> B",
                },
            )
            .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("<!-- limpid reply q1\nA --&gt; B\n-->"));
        assert!(
            revision
                .insert_after(0, FileAnnotation::Comment { text: "late" })
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
        assert!(FileRevision::open_checked(&path, &source_hash(b"different")).is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn applies_a_batch_of_replies_and_comments_in_one_pass() {
        let path = std::env::temp_dir().join(format!(
            "limpid-batch-{}-{:?}.md",
            std::process::id(),
            std::thread::current().id()
        ));
        let source = "## Questions\n\n1. Pick?\n   - SQLite\n   - Postgres\n\nTail.\n";
        fs::write(&path, source).unwrap();
        let revision = FileRevision::open(&path).unwrap();
        let pick = source.find("SQLite").unwrap() + "SQLite".len();
        let tail = source.find("Tail.").unwrap();
        revision
            .apply(&[
                FileEdit::Reply {
                    field: "q1".into(),
                    text: "SQLite".into(),
                },
                FileEdit::Comment {
                    start: 0,
                    byte_end: pick,
                    text: "why sqlite".into(),
                },
                FileEdit::Comment {
                    start: tail,
                    byte_end: tail,
                    text: "and the tail".into(),
                },
            ])
            .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        let parsed = from_file_annotations(&saved);
        assert_eq!(parsed.replies["q1"], "SQLite");
        assert_eq!(parsed.comments.len(), 2);
        assert!(parsed.comments.values().any(|c| c.text == "why sqlite"));
        assert!(parsed.comments.values().any(|c| c.text == "and the tail"));
        fs::write(
            &path,
            "## Questions\n\n1. Pick?\n\n<!-- limpid reply q1\nOld\n-->\n",
        )
        .unwrap();
        let revision = FileRevision::open(&path).unwrap();
        revision
            .apply(&[
                FileEdit::Reply {
                    field: "q1".into(),
                    text: "New".into(),
                },
                FileEdit::Comment {
                    start: 0,
                    byte_end: 0,
                    text: "early".into(),
                },
            ])
            .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert_eq!(saved.matches("<!-- limpid reply q1").count(), 1);
        assert_eq!(from_file_annotations(&saved).replies["q1"], "New");
        assert!(revision.apply(&[]).is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn indents_a_new_comment_when_it_is_about_a_list_item() {
        let path = std::env::temp_dir().join(format!(
            "limpid-indent-comment-{}-{:?}.md",
            std::process::id(),
            std::thread::current().id()
        ));
        let source = "- one\n- two\n- three\n";
        fs::write(&path, source).unwrap();
        let revision = FileRevision::open(&path).unwrap();
        let start = source.find("two").unwrap();
        revision
            .apply(&[FileEdit::Comment {
                start,
                byte_end: start + 3,
                text: "first\n\nsecond".into(),
            }])
            .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert_eq!(
            saved,
            "- one\n- two\n\n  <!-- limpid comment\n  first\n\n  second\n  -->\n\n- three\n"
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn keeps_the_indent_when_a_comment_inside_a_list_item_is_replaced() {
        let path = std::env::temp_dir().join(format!(
            "limpid-indent-replace-{}-{:?}.md",
            std::process::id(),
            std::thread::current().id()
        ));
        let source = "1. one\n\n   <!-- limpid comment\n   old\n   -->\n2. two\n";
        fs::write(&path, source).unwrap();
        let revision = FileRevision::open(&path).unwrap();
        let start = source.find("<!--").unwrap();
        let end = source.find("-->").unwrap() + 4;
        revision
            .apply(&[FileEdit::CommentReplace {
                start,
                end,
                text: "new\nlines".into(),
            }])
            .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert_eq!(
            saved,
            "1. one\n\n   <!-- limpid comment\n   new\n   lines\n   -->\n2. two\n"
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn does_not_indent_a_comment_when_the_block_starts_at_the_left_margin() {
        assert_eq!(list_indent("para\n\nnext\n", 6), 0);
        assert_eq!(list_indent("> quoted\n", 2), 0);
        assert_eq!(list_indent("- [ ] task\n", 6), 2);
        assert_eq!(list_indent("  - [x] task\n", 8), 4);
        assert_eq!(list_indent("short", 99), 0);
    }

    #[test]
    fn edits_and_deletes_a_file_comment_by_annotation_range() {
        let path = std::env::temp_dir().join(format!(
            "limpid-edit-comment-{}-{:?}.md",
            std::process::id(),
            std::thread::current().id()
        ));
        let source = "## Heading\n\nBody.\n\n<!-- limpid comment\nFirst note\n-->\n";
        fs::write(&path, source).unwrap();
        let start = source.find("<!-- limpid comment").unwrap();
        let end = source[start..].find("-->").unwrap() + start + "-->".len();
        let revision = FileRevision::open(&path).unwrap();
        revision
            .apply(&[FileEdit::CommentReplace {
                start,
                end,
                text: "Edited note".into(),
            }])
            .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert_eq!(saved.matches("<!-- limpid comment").count(), 1);
        assert_eq!(
            from_file_annotations(&saved)
                .comments
                .values()
                .next()
                .unwrap()
                .text,
            "Edited note"
        );

        let start = saved.find("<!-- limpid comment").unwrap();
        let end = saved[start..].find("-->").unwrap() + start + "-->".len();
        let revision = FileRevision::open(&path).unwrap();
        revision
            .apply(&[FileEdit::CommentDelete { start, end }])
            .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("limpid comment"));
        assert!(from_file_annotations(&saved).comments.is_empty());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn editing_a_file_reply_replaces_its_annotation() {
        let path =
            std::env::temp_dir().join(format!("limpid-edit-reply-{}.md", std::process::id()));
        fs::write(&path, "## Questions\n\n1. Pick?\n").unwrap();
        let first = FileRevision::open(&path).unwrap();
        first
            .upsert_reply(first.source.len(), "q1", "SQLite")
            .unwrap();
        let next = FileRevision::open(&path).unwrap();
        next.upsert_reply(0, "q1", "Postgres --> SQLite").unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert_eq!(saved.matches("<!-- limpid reply q1").count(), 1);
        assert_eq!(
            from_file_annotations(&saved).replies["q1"],
            "Postgres --> SQLite"
        );
        assert!(first.upsert_reply(0, "q1", "stale").is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn editing_a_legacy_file_with_duplicate_replies_keeps_one_answer() {
        let path =
            std::env::temp_dir().join(format!("limpid-duplicate-reply-{}.md", std::process::id()));
        fs::write(
            &path,
            "## Questions\n\n1. Pick?\n\n<!-- limpid reply q1\nFirst\n-->\n\n<!-- limpid reply q1\nSecond\n-->\n",
        )
        .unwrap();
        FileRevision::open(&path)
            .unwrap()
            .upsert_reply(0, "q1", "Final")
            .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert_eq!(saved.matches("<!-- limpid reply q1").count(), 1);
        assert_eq!(from_file_annotations(&saved).replies["q1"], "Final");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn agent_replies_round_trip() {
        let path = std::env::temp_dir().join(format!("limpid-replies-{}.json", std::process::id()));
        let mut replies = AgentReplies::default();
        replies.replies.insert("q1".into(), "SQLite".into());
        replies.comments.insert(
            "12-34".into(),
            Comment {
                text: "Fix this".into(),
                quote: "Use the existing pool".into(),
                start_line: 42,
                end_line: 48,
            },
        );
        replies.save(&path).unwrap();
        assert_eq!(AgentReplies::load(&path).unwrap(), replies);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn embedded_annotations_round_trip() {
        let mut replies = AgentReplies::default();
        replies.replies.insert("q1".into(), "SQLite".into());
        replies.comments.insert(
            "turn-0:12-34".into(),
            Comment {
                text: "Fix <this> & that".into(),
                quote: "Use the existing pool".into(),
                start_line: 42,
                end_line: 48,
            },
        );
        let page = write_annotations("<html><body><p>Body</p></body></html>", &replies);
        assert!(page.contains("<p>Body</p>"));
        assert!(!page.contains("Fix <this>"));
        assert_eq!(read_annotations(&page), replies);
        let again = write_annotations(&page, &replies);
        assert_eq!(read_annotations(&again), replies);
        assert_eq!(again.matches("limpid-annotations").count(), 1);
    }

    #[test]
    fn missing_annotations_are_empty() {
        assert_eq!(read_annotations("<html></html>"), AgentReplies::default());
    }

    #[test]
    fn composes_answered_fields_and_comments_in_source_order() {
        let mut replies = AgentReplies::default();
        replies.replies.insert("q10".into(), "later".into());
        replies.replies.insert("q2".into(), "no".into());
        replies.replies.insert("q1".into(), "SQLite".into());
        replies.comments.insert(
            "42-48".into(),
            Comment {
                text: "this leaks".into(),
                quote: "Use the existing pool".into(),
                start_line: 42,
                end_line: 48,
            },
        );
        assert_eq!(
            compose_message("Plan", "claude", "turn 0", &replies),
            "re: Plan (claude, turn 0)\nq1: SQLite\nq2: no\nq10: later\n\"Use the existing pool\" (L42-48): user commented: \"this leaks\""
        );
    }

    #[test]
    fn composes_agent_comments_in_displayed_turn_order() {
        let mut replies = AgentReplies::default();
        for (key, text) in [
            ("turn-0:50-60", "newer late"),
            ("turn-1:40-50", "older late"),
            ("turn-0:10-20", "newer early"),
            ("turn-1:5-10", "older early"),
        ] {
            replies.comments.insert(
                key.into(),
                Comment {
                    text: text.into(),
                    quote: text.into(),
                    start_line: 1,
                    end_line: 1,
                },
            );
        }
        let message = compose_message("Plan", "codex", "turns 0–1", &replies);
        let comments = message
            .lines()
            .filter(|line| line.starts_with('"'))
            .collect::<Vec<_>>();
        assert_eq!(
            comments,
            [
                "\"older early\" (turn 1, L1-1): user commented: \"older early\"",
                "\"older late\" (turn 1, L1-1): user commented: \"older late\"",
                "\"newer early\" (turn 0, L1-1): user commented: \"newer early\"",
                "\"newer late\" (turn 0, L1-1): user commented: \"newer late\"",
            ]
        );
    }

    fn compose_handoff(page: &Path) -> Handoff {
        Handoff {
            path: page.to_path_buf(),
            theme: Scheme::Dark,
            pane: None,
            source: None,
            source_hash: None,
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        }
    }

    fn one_reply() -> AgentReplies {
        let mut replies = AgentReplies::default();
        replies.replies.insert("q1".into(), "SQLite".into());
        replies
    }

    #[test]
    fn should_lead_the_composed_message_with_a_file_link_naming_the_ordinal_and_excerpt() {
        let directory = scratch_dir("compose-link");
        let page = directory.join("claude-ab12 copy.html");
        fs::write(&page, "<html></html>").unwrap();
        fs::write(
            page.with_extension("meta.json"),
            r#"{"agent":"claude","turn_spec":"3","turn_ordinal":12,
                "turn_excerpt":"First line of it…","session_id":"s"}"#,
        )
        .unwrap();
        let message = compose_for_page(&compose_handoff(&page), "Plan", &one_reply()).unwrap();
        let url = crate::page_meta::file_url(&page);
        assert!(url.contains("claude-ab12%20copy.html"), "{url}");
        assert_eq!(
            message,
            format!(
                "[turn 3 · response #12 · \"First line of it…\"]({url})\nre: Plan (claude, turn 3)\nq1: SQLite"
            )
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn should_lead_copied_feedback_with_one_link_when_the_page_is_an_agent_page() {
        let directory = scratch_dir("copy-agent-link");
        let page = directory.join("claude-cd34.html");
        fs::write(&page, "<html></html>").unwrap();
        fs::write(
            page.with_extension("meta.json"),
            r#"{"agent":"claude","turn_spec":"1","turn_ordinal":4,"session_id":"s"}"#,
        )
        .unwrap();
        let text = copied_feedback(&compose_handoff(&page), "Plan", &one_reply()).unwrap();
        assert_eq!(text.matches("file://").count(), 1, "{text}");
        assert!(text.starts_with("[turn 1 · response #4"), "{text}");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn should_label_the_link_turn_n_when_the_meta_lacks_turn_ordinal() {
        let directory = scratch_dir("compose-old-meta");
        let page = directory.join("claude-old.html");
        fs::write(&page, "<html></html>").unwrap();
        fs::write(
            page.with_extension("meta.json"),
            r#"{"agent":"claude","session_id":"s","turn_spec":"2","source":null}"#,
        )
        .unwrap();
        let message = compose_for_page(&compose_handoff(&page), "Plan", &one_reply()).unwrap();
        let first = message.lines().next().unwrap();
        assert_eq!(
            first,
            format!("[turn 2]({})", crate::page_meta::file_url(&page))
        );
        assert_eq!(message.lines().nth(1), Some("re: Plan (claude, turn 2)"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn should_not_add_a_link_when_the_page_is_a_plain_file() {
        let directory = scratch_dir("compose-file");
        let page = directory.join("notes.md");
        fs::write(&page, "# Notes\n").unwrap();
        let message = compose_for_page(&compose_handoff(&page), "Notes", &one_reply()).unwrap();
        assert_eq!(message, "re: Notes (file, file)\nq1: SQLite");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn truncates_quotes_on_word_boundaries() {
        assert_eq!(truncate_words("one two three", 100), "one two three");
        assert_eq!(truncate_words("aaaa bbbb cccc dddd", 10), "aaaa bbbb…");
        assert_eq!(truncate_words("supercalifragilistic", 5), "super…");
    }

    #[test]
    fn reads_saved_annotations_for_review() {
        let source = "Use the pool.\n\n<!-- limpid comment\nA --&gt; B\n-->\n\n<!-- limpid reply q1\nSQLite --&gt; Postgres\n-->\n";
        let saved = from_file_annotations(source);
        assert_eq!(saved.replies["q1"], "SQLite --> Postgres");
        assert_eq!(
            saved.comments.values().next().unwrap().quote,
            "Use the pool."
        );
    }

    #[test]
    fn repeated_file_annotations_keep_the_source_quote() {
        let source = "Use the pool.\n\n<!-- limpid comment\nFirst note\n-->\n\n<!-- limpid reply q1\nSQLite\n-->\n\n<!-- limpid comment\nSecond note\n-->\n";
        let saved = from_file_annotations(source);
        assert_eq!(saved.comments.len(), 2);
        for comment in saved.comments.values() {
            assert_eq!(comment.quote, "Use the pool.");
            assert_eq!(comment.start_line, 1);
        }
    }

    #[test]
    fn reply_markers_in_code_examples_are_not_saved_annotations() {
        let path =
            std::env::temp_dir().join(format!("limpid-reply-example-{}.md", std::process::id()));
        let source = "```markdown\n<!-- limpid reply q1\nExample only\n-->\n```\n\n## Questions\n\n1. Pick?\n";
        fs::write(&path, source).unwrap();
        assert!(from_file_annotations(source).replies.is_empty());
        let revision = FileRevision::open(&path).unwrap();
        revision
            .upsert_reply(source.len(), "q1", "Actual answer")
            .unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("<!-- limpid reply q1\nExample only\n-->"));
        assert_eq!(from_file_annotations(&saved).replies["q1"], "Actual answer");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn reply_does_not_wait_for_background_stderr_to_close() {
        let start = std::time::Instant::now();
        deliver_reply(
            "cat >/dev/null; sleep 5 & exit 0",
            "reply",
            "pi",
            None,
            None,
            None,
        )
        .unwrap();
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn reply_errors_preserve_non_utf8_stderr() {
        let error = deliver_reply(
            "cat >/dev/null; printf 'bad \\377 error' >&2; exit 7",
            "reply",
            "pi",
            None,
            None,
            None,
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("7"));
        assert!(message.contains("bad \u{fffd} error"), "{message}");
    }

    #[cfg(unix)]
    #[test]
    fn should_put_its_own_directory_first_on_path_when_running_the_reply_command() {
        let dir = std::env::temp_dir().join(format!("limpid-send-path-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let seen = dir.join("path");
        let command = format!("cat >/dev/null; printf '%s' \"$PATH\" > {}", seen.display());
        deliver_reply(&command, "reply", "pi", None, None, None).unwrap();
        let own = std::env::current_exe().unwrap();
        let own = own.parent().unwrap();
        let path = fs::read_to_string(&seen).unwrap();
        let mut entries = std::env::split_paths(&path);
        assert_eq!(entries.next().as_deref(), Some(own), "{path}");
        // What was on PATH before is still there, after it.
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        assert_eq!(
            entries.collect::<Vec<_>>(),
            std::env::split_paths(&inherited).collect::<Vec<_>>()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn stderr_guard_removes_private_file_on_early_return() {
        use std::os::unix::fs::PermissionsExt;
        let mut path = PathBuf::new();
        let result = (|| -> std::io::Result<()> {
            let errors = ReplyStderr::new()?;
            path = errors.path.clone();
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
            Err(std::io::Error::other("early exit"))
        })();
        assert!(result.is_err());
        assert!(!path.exists());
    }

    #[test]
    fn fake_reply_command_receives_message_and_context() {
        let dir = std::env::temp_dir().join(format!("limpid-send-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let message_path = dir.join("message");
        let context_path = dir.join("context");
        let command = format!(
            "cat > {}; printf '%s|%s|%s|%s' \"$LIMPID_AGENT\" \"$LIMPID_SESSION\" \"$LIMPID_SOURCE\" \"$LIMPID_PANE\" > {}",
            message_path.display(),
            context_path.display()
        );
        deliver_reply(
            &command,
            "q1: SQLite",
            "pi",
            Some("session-42"),
            Some(Path::new("/tmp/turn.jsonl")),
            Some("7"),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&message_path).unwrap(), "q1: SQLite");
        assert_eq!(
            fs::read_to_string(&context_path).unwrap(),
            "pi|session-42|/tmp/turn.jsonl|7"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn agent_handoff_saves_fields_and_comments_for_review() {
        let directory = std::env::temp_dir().join(format!(
            "limpid-core-replies-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let page = directory.join("agent.html");
        let meta = directory.join("agent.meta.json");
        let delivered = directory.join("delivered.txt");
        let context = directory.join("context.txt");
        let source = directory.join("transcript.jsonl");
        fs::write(&page, "<html></html>").unwrap();
        fs::write(
            &meta,
            serde_json::to_vec(&serde_json::json!({
                "agent": "codex",
                "session_id": "session-1",
                "turn_spec": "0",
                "source": source,
            }))
            .unwrap(),
        )
        .unwrap();
        let mut request = Handoff {
            path: page.clone(),
            theme: Scheme::Dark,
            pane: Some("7".into()),
            source: None,
            source_hash: None,
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        };

        assert!(!save_reply(&Paths::default(), &mut request, "q1", "Use SQLite", "10-20").unwrap());
        assert!(
            !save_comment(
                &Paths::default(),
                &mut request,
                "30-40",
                "t0",
                "quoted",
                "Check size",
                3,
                4
            )
            .unwrap()
        );
        let stored = read_annotations_file(&page).unwrap();
        assert_eq!(stored.replies["q1"], "Use SQLite");
        assert_eq!(stored.comments["t0:30-40"].text, "Check size");
        let review = compose_review(&request, "Design decision").unwrap();
        assert!(review.contains("Use SQLite"));
        assert!(review.contains("Check size"));
        let command = format!(
            "cat > '{}'; printf '%s\\n' \"$LIMPID_AGENT\" \"$LIMPID_SESSION\" \"$LIMPID_SOURCE\" \"$LIMPID_PANE\" > '{}'",
            delivered.display(),
            context.display()
        );
        deliver_with_command(&request, &review, &command).unwrap();
        assert_eq!(fs::read_to_string(&delivered).unwrap(), review);
        assert_eq!(
            fs::read_to_string(&context)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            vec!["codex", "session-1", source.to_str().unwrap(), "7"]
        );

        fs::remove_file(context).unwrap();
        fs::remove_file(delivered).unwrap();
        fs::remove_file(meta).unwrap();
        fs::remove_file(page).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn wake_message_appends_the_pull_command() {
        assert_eq!(
            wake_message(Path::new("/tmp/page.html"), "q1: yes"),
            "q1: yes\n\nThis feedback is complete; only run `limpid-core feedback /tmp/page.html` if something is unclear."
        );
    }

    #[cfg(unix)]
    #[test]
    fn deliver_or_wake_prefers_the_socket_then_falls_back() {
        use std::{
            io::{BufRead, BufReader, Write},
            sync::{Arc, Mutex},
        };
        let directory = std::env::temp_dir().join(format!(
            "limpid-core-wake-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let page = directory.join("agent.html");
        fs::write(&page, "<html></html>").unwrap();
        let meta = directory.join("agent.meta.json");
        let delivered = directory.join("delivered.txt");
        let command = format!("cat > '{}'", delivered.display());
        let request = Handoff {
            path: page.clone(),
            theme: Scheme::Dark,
            pane: None,
            source: None,
            source_hash: None,
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        };

        let socket = directory.join("wake.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let captured = Arc::new(Mutex::new(String::new()));
        let captured_server = captured.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            *captured_server.lock().unwrap() = line;
            stream.write_all(b"{\"ok\":true}\n").unwrap();
        });
        fs::write(
            &meta,
            serde_json::to_vec(&serde_json::json!({
                "agent": "pi", "session_id": "s", "turn_spec": "0",
                "source": null, "feedback_sock": socket,
            }))
            .unwrap(),
        )
        .unwrap();
        deliver_or_wake_with(&request, "q1: yes", &command).unwrap();
        server.join().unwrap();
        let frame: serde_json::Value =
            serde_json::from_str(captured.lock().unwrap().trim()).unwrap();
        assert_eq!(frame["page"], page.to_str().unwrap());
        let message = frame["message"].as_str().unwrap();
        assert!(message.contains(&format!("limpid-core feedback {}", page.display())));
        assert!(message.contains("This feedback is complete"));
        assert!(!delivered.exists());

        fs::write(
            &meta,
            serde_json::to_vec(&serde_json::json!({
                "agent": "pi", "session_id": "s", "turn_spec": "0",
                "source": null, "feedback_sock": directory.join("missing.sock"),
            }))
            .unwrap(),
        )
        .unwrap();
        deliver_or_wake_with(&request, "q1: yes", &command).unwrap();
        assert_eq!(fs::read_to_string(&delivered).unwrap(), "q1: yes");
        fs::remove_dir_all(directory).unwrap();
    }

    /// An agent page as the native viewer opens it: `agent.md` beside its
    /// meta and a replies sidecar holding one answer.
    #[cfg(unix)]
    struct DeliveryFixture {
        directory: PathBuf,
        request: Handoff,
        delivered: PathBuf,
    }

    #[cfg(unix)]
    impl DeliveryFixture {
        fn new(name: &str) -> Self {
            // Under `/tmp`, not `temp_dir()`: a socket path must stay shorter
            // than `SUN_LEN`, and the macOS temporary directory uses half of it.
            let directory = Path::new("/tmp").join(format!(
                "limpid-delivery-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&directory);
            fs::create_dir_all(&directory).unwrap();
            let page = directory.join("agent.md");
            fs::write(&page, "# Answer\n").unwrap();
            fs::write(
                directory.join("agent.meta.json"),
                serde_json::to_vec(&serde_json::json!({
                    "agent": "claude", "session_id": "session-1", "turn_spec": "0",
                    "title": "Answer", "turn_ordinal": 12, "feedback_sock": null,
                }))
                .unwrap(),
            )
            .unwrap();
            let mut saved = AgentReplies::default();
            saved.replies.insert("q1".into(), "Use SQLite".into());
            saved.save(&sidecar_path(&page)).unwrap();
            Self {
                delivered: directory.join("delivered.txt"),
                request: Handoff {
                    path: page,
                    theme: Scheme::Dark,
                    pane: None,
                    source: None,
                    source_hash: None,
                    source_backed: false,
                    args: Vec::new(),
                    cwd: None,
                },
                directory,
            }
        }

        fn working_command(&self) -> String {
            format!("cat > '{}'", self.delivered.display())
        }

        fn socket(&self) -> PathBuf {
            self.directory.join("agent.sock")
        }

        /// Points the page's meta at [`Self::socket`].
        fn with_socket(self) -> Self {
            let meta_path = self.directory.join("agent.meta.json");
            let mut meta: serde_json::Value =
                serde_json::from_slice(&fs::read(&meta_path).unwrap()).unwrap();
            meta["feedback_sock"] = serde_json::json!(self.socket());
            fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
            self
        }

        fn attempt(&self, command: &str) -> DeliveryReport {
            match deliver_changed_checked(
                &self.request,
                "Answer",
                command,
                std::time::Duration::from_secs(2),
            )
            .unwrap()
            {
                CheckedDelivery::Attempted(report) => report,
                other => panic!("expected an attempt, got {other:?}"),
            }
        }
    }

    #[cfg(unix)]
    impl Drop for DeliveryFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    /// A feedback listener that reads one frame and answers `reply`, or
    /// closes without answering when `reply` is `None`.
    #[cfg(unix)]
    fn fake_feedback_listener(
        socket: &Path,
        reply: Option<&'static [u8]>,
    ) -> std::thread::JoinHandle<String> {
        use std::io::{BufRead, BufReader};
        let listener = UnixListener::bind(socket).unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            if let Some(reply) = reply {
                stream.write_all(reply).unwrap();
            }
            line
        })
    }

    #[cfg(unix)]
    #[test]
    fn should_deliver_via_socket_and_record_it_when_the_listener_accepts() {
        let fixture = DeliveryFixture::new("accepted").with_socket();
        let server = fake_feedback_listener(&fixture.socket(), Some(b"{\"ok\":true}\n"));

        let report = fixture.attempt(&fixture.working_command());
        let frame = server.join().unwrap();

        assert_eq!(report.via, DeliveryVia::Socket);
        assert_eq!(report.socket_outcome, Some(FeedbackOutcome::Accepted));
        assert_eq!(report.error, None);
        assert!(frame.contains("Use SQLite"));
        assert!(!fixture.delivered.exists());
        assert_eq!(
            delivered_hash(&fixture.request).unwrap(),
            Some(report.feedback_hash)
        );
        assert!(!feedback_changed(&fixture.request).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn should_fall_back_to_the_reply_command_when_the_socket_outcome_is_not_accepted() {
        let cases: [(&str, Option<&'static [u8]>, &str); 3] = [
            (
                "refused",
                Some(b"{\"ok\":false,\"error\":\"busy\"}\n"),
                "refused",
            ),
            ("uncertain", None, "uncertain"),
            ("not-delivered", None, "not_delivered"),
        ];
        for (name, reply, label) in cases {
            let fixture = DeliveryFixture::new(name).with_socket();
            let server =
                (name != "not-delivered").then(|| fake_feedback_listener(&fixture.socket(), reply));

            let report = fixture.attempt(&fixture.working_command());
            if let Some(server) = server {
                server.join().unwrap();
            }

            assert_eq!(report.via, DeliveryVia::Pane, "{name}");
            assert_eq!(
                crate::delivery_log::socket_label(report.socket_outcome.as_ref()),
                label
            );
            assert_eq!(report.error, None, "{name}");
            assert!(
                fs::read_to_string(&fixture.delivered)
                    .unwrap()
                    .contains("Use SQLite"),
                "{name}"
            );
            assert!(!feedback_changed(&fixture.request).unwrap(), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn should_report_via_none_with_both_errors_when_socket_and_reply_command_fail() {
        let fixture = DeliveryFixture::new("both-fail").with_socket();

        // Reading stdin first keeps the write from racing the exit (EPIPE).
        let report = fixture.attempt("cat > /dev/null; echo pane is gone >&2; exit 3");

        assert_eq!(report.via, DeliveryVia::None);
        assert!(matches!(
            report.socket_outcome,
            Some(FeedbackOutcome::NotDelivered(_))
        ));
        let error = report.error.unwrap();
        assert!(error.contains("no agent is listening"), "{error}");
        assert!(error.contains("pane is gone"), "{error}");
        assert!(feedback_changed(&fixture.request).unwrap());
        assert!(deliver_changed_with(&fixture.request, "Answer", "exit 3").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn should_report_absent_socket_and_use_the_reply_command_when_the_page_has_no_socket() {
        let fixture = DeliveryFixture::new("no-socket");

        let report = fixture.attempt(&fixture.working_command());

        assert_eq!(report.via, DeliveryVia::Pane);
        assert_eq!(report.socket_outcome, None);
        assert!(fixture.delivered.exists());
    }

    #[cfg(unix)]
    #[test]
    fn should_skip_the_attempt_when_the_feedback_was_already_delivered() {
        let fixture = DeliveryFixture::new("unchanged");
        fixture.attempt(&fixture.working_command());

        let again = deliver_changed_checked(
            &fixture.request,
            "Answer",
            "exit 3",
            std::time::Duration::from_secs(1),
        )
        .unwrap();

        assert_eq!(again, CheckedDelivery::Unchanged);
    }

    #[cfg(unix)]
    #[test]
    fn should_append_one_log_line_per_attempt_with_via_and_socket_outcome() {
        let fixture = DeliveryFixture::new("logged").with_socket();
        let paths = Paths {
            data: Some(fixture.directory.join("data")),
            ..Paths::default()
        };
        let wait = std::time::Duration::from_secs(1);
        let log = crate::delivery_log::log_path(&paths).unwrap();
        let log_lines = || -> Vec<serde_json::Value> {
            fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        };

        deliver_changed_logged(&paths, &fixture.request, "Answer", "exit 3", wait).unwrap();
        let after_failure = log_lines();
        let meta_after_failure = page_meta(&fixture.request).unwrap();
        deliver_changed_logged(
            &paths,
            &fixture.request,
            "Answer",
            &fixture.working_command(),
            wait,
        )
        .unwrap();
        deliver_changed_logged(&paths, &fixture.request, "Answer", "exit 3", wait).unwrap();
        let lines = log_lines();

        assert_eq!(after_failure.len(), 1);
        assert_eq!(meta_after_failure["last_delivery"]["via"], "none");
        assert!(meta_after_failure["last_delivery"]["error"].is_string());
        assert_eq!(lines.len(), 2, "an unchanged send is not an attempt");
        let page = fixture.directory.join("agent.html");
        for line in &lines {
            assert_eq!(line["page"], page.to_str().unwrap());
            assert_eq!(line["agent"], "claude");
            assert_eq!(line["session_id"], "session-1");
            assert_eq!(line["turn_ordinal"], 12);
            assert_eq!(line["socket"], "not_delivered");
            assert!(line["at"].as_str().unwrap().ends_with('Z'));
        }
        assert_eq!(lines[0]["via"], "none");
        assert!(
            lines[0]["error"]
                .as_str()
                .unwrap()
                .contains("reply command")
        );
        assert_eq!(lines[1]["via"], "pane");
        assert!(lines[1]["error"].is_null());
        assert_eq!(
            lines[1]["feedback_hash"],
            delivered_hash(&fixture.request).unwrap().unwrap()
        );
        let meta = page_meta(&fixture.request).unwrap();
        assert_eq!(meta["last_delivery"]["via"], "pane");
        assert!(meta["last_delivery"]["error"].is_null());
    }

    #[test]
    fn save_pending_merges_agent_replies_and_comments() {
        let directory = std::env::temp_dir().join(format!(
            "limpid-core-save-agent-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let page = directory.join("agent.html");
        fs::write(
            &page,
            r#"<html><body><script type="application/json" id="limpid-annotations">{"replies":{"q9":"old"},"comments":{}}</script></body></html>"#,
        )
        .unwrap();
        let mut request = Handoff {
            path: page.clone(),
            theme: Scheme::Dark,
            pane: None,
            source: None,
            source_hash: None,
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        };
        let value = serde_json::json!({
            "replies": {"q1": "SQLite", "q9": "new"},
            "comments": [{"src": "10-20", "turn": "turn-0", "lineStart": 1, "lineEnd": 2, "quote": "q", "text": "fix"}],
        });
        assert!(!save_pending(&Paths::default(), &mut request, &value).unwrap());
        let saved = read_annotations_file(&page).unwrap();
        assert_eq!(saved.replies["q1"], "SQLite");
        assert_eq!(saved.replies["q9"], "new");
        assert_eq!(saved.comments["turn-0:10-20"].text, "fix");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn has_feedback_reports_only_non_empty_text() {
        let directory = std::env::temp_dir().join(format!(
            "limpid-core-feedback-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let page = directory.join("agent.html");
        let request = Handoff {
            path: page.clone(),
            theme: Scheme::Dark,
            pane: None,
            source: None,
            source_hash: None,
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        };
        assert!(!has_feedback(&request).unwrap());
        fs::write(&page, r#"<html><body><script type="application/json" id="limpid-annotations">{"replies":{"q1":"  "},"comments":{}}</script></body></html>"#).unwrap();
        assert!(!has_feedback(&request).unwrap());
        fs::write(&page, r#"<html><body><script type="application/json" id="limpid-annotations">{"replies":{},"comments":{"1-2":{"text":"note","quote":"q","start_line":1,"end_line":1}}}</script></body></html>"#).unwrap();
        assert!(has_feedback(&request).unwrap());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn save_pending_batches_file_edits_and_refuses_stale() {
        let directory = std::env::temp_dir().join(format!(
            "limpid-core-save-file-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let source = directory.join("questions.md");
        let markdown = "## Questions\n\n1. Pick?\n   - SQLite\n   - Postgres\n\nTail.\n";
        fs::write(&source, markdown).unwrap();
        let page = directory.join("questions.html");
        let mut request = Handoff {
            path: page.clone(),
            theme: Scheme::Dark,
            pane: None,
            source: Some(source.clone()),
            source_hash: Some(source_hash(markdown.as_bytes())),
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        };
        let pick = markdown.find("SQLite").unwrap() + "SQLite".len();
        let value = serde_json::json!({
            "replies": {"q1": "SQLite"},
            "comments": [
                {"src": format!("0-{pick}"), "turn": "", "lineStart": 3, "lineEnd": 3, "quote": "SQLite", "text": "why sqlite"},
                {"src": format!("0-{}", markdown.len()), "turn": "", "lineStart": 7, "lineEnd": 7, "quote": "Tail.", "text": "tail note"},
            ],
        });
        assert!(save_pending(&Paths::default(), &mut request, &value).unwrap());
        assert!(
            fs::read_to_string(&page)
                .unwrap()
                .contains("question-field")
        );
        let saved = fs::read_to_string(&source).unwrap();
        let parsed = from_file_annotations(&saved);
        assert_eq!(parsed.replies["q1"], "SQLite");
        assert_eq!(parsed.comments.len(), 2);
        assert!(parsed.comments.values().any(|c| c.text == "why sqlite"));
        assert!(parsed.comments.values().any(|c| c.text == "tail note"));

        fs::write(&source, format!("{saved}\nexternal\n")).unwrap();
        assert!(
            save_pending(
                &Paths::default(),
                &mut request,
                &serde_json::json!({"replies": {"q1": "later"}, "comments": []})
            )
            .is_err()
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn save_pending_replaces_and_deletes_file_comments() {
        let directory = std::env::temp_dir().join(format!(
            "limpid-core-edit-comment-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let source = directory.join("notes.md");
        let markdown = "## Heading\n\nBody.\n\n<!-- limpid comment\nFirst\n-->\n";
        fs::write(&source, markdown).unwrap();
        let page = directory.join("notes.html");
        let mut request = Handoff {
            path: page.clone(),
            theme: Scheme::Dark,
            pane: None,
            source: Some(source.clone()),
            source_hash: Some(source_hash(markdown.as_bytes())),
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        };
        let start = markdown.find("<!-- limpid comment").unwrap();
        let end = markdown[start..].find("-->").unwrap() + start + "-->".len();
        let value = serde_json::json!({
            "replies": {},
            "comments": [{"key": format!("file:{start}-{end}"), "src": format!("{start}-{end}"), "turn": "", "text": "Edited", "quote": "Body."}],
            "deletions": [],
        });
        assert!(save_pending(&Paths::default(), &mut request, &value).unwrap());
        let saved = fs::read_to_string(&source).unwrap();
        assert_eq!(saved.matches("<!-- limpid comment").count(), 1);
        assert_eq!(
            from_file_annotations(&saved)
                .comments
                .values()
                .next()
                .unwrap()
                .text,
            "Edited"
        );

        let start = saved.find("<!-- limpid comment").unwrap();
        let end = saved[start..].find("-->").unwrap() + start + "-->".len();
        let value = serde_json::json!({
            "replies": {},
            "comments": [],
            "deletions": [format!("file:{start}-{end}")],
        });
        assert!(save_pending(&Paths::default(), &mut request, &value).unwrap());
        let saved = fs::read_to_string(&source).unwrap();
        assert!(!saved.contains("limpid comment"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn file_handoff_restores_edited_reply_and_rejects_stale_source() {
        let directory = std::env::temp_dir().join(format!(
            "limpid-core-file-reply-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let source = directory.join("questions.md");
        let page = directory.join("questions.html");
        let markdown = "## Questions\n\n1. Pick?\n   - SQLite\n   - Postgres\n";
        fs::write(&source, markdown).unwrap();
        let mut request = Handoff {
            path: page.clone(),
            theme: Scheme::Dark,
            pane: None,
            source: Some(source.clone()),
            source_hash: Some(source_hash(markdown.as_bytes())),
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        };
        assert!(
            save_reply(
                &Paths::default(),
                &mut request,
                "q1",
                "SQLite",
                &format!("0-{}", markdown.len())
            )
            .unwrap()
        );
        assert!(
            fs::read_to_string(&page)
                .unwrap()
                .contains("class=\"question-reply\" aria-label=\"Reply\">SQLite</div>")
        );
        assert!(save_reply(&Paths::default(), &mut request, "q1", "Postgres", "0-0").unwrap());
        let saved = fs::read_to_string(&source).unwrap();
        assert_eq!(saved.matches("<!-- limpid reply q1").count(), 1);
        assert_eq!(from_file_annotations(&saved).replies["q1"], "Postgres");
        assert!(
            compose_review(&request, "Questions")
                .unwrap()
                .contains("q1: Postgres")
        );
        fs::write(&source, format!("{saved}\nExternal edit\n")).unwrap();
        assert!(save_reply(&Paths::default(), &mut request, "q1", "stale", "0-0").is_err());
        fs::remove_dir_all(directory).unwrap();
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "limpid-replies-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn should_keep_replies_in_a_sidecar_when_the_page_is_not_html() {
        let directory = scratch_dir("sidecar");
        let page = directory.join("agent.md");
        fs::write(&page, "## Questions\n\n1. Pick?\n").unwrap();
        let mut replies = AgentReplies::default();
        replies.replies.insert("q1".into(), "SQLite".into());
        write_annotations_file(&page, &replies).unwrap();
        assert_eq!(
            fs::read_to_string(&page).unwrap(),
            "## Questions\n\n1. Pick?\n",
            "the page itself must not be touched"
        );
        assert!(directory.join("agent.replies.json").exists());
        assert_eq!(read_annotations_file(&page).unwrap(), replies);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn should_read_empty_replies_when_the_sidecar_does_not_exist() {
        let directory = scratch_dir("nosidecar");
        let page = directory.join("fresh.md");
        assert_eq!(
            read_annotations_file(&page).unwrap(),
            AgentReplies::default()
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn should_not_overwrite_the_markdown_when_the_page_is_the_source() {
        let directory = scratch_dir("selfsource");
        let page = directory.join("notes.md");
        fs::write(&page, "## Questions\n\n1. Pick?\n").unwrap();
        let hash = source_hash(&fs::read(&page).unwrap());
        let mut request = Handoff {
            path: page.clone(),
            theme: Scheme::Dark,
            pane: None,
            source: Some(page.clone()),
            source_hash: Some(hash),
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        };
        let value = serde_json::json!({"replies": {"q1": "yes"}});
        assert!(save_pending(&Paths::default(), &mut request, &value).unwrap());
        let written = fs::read_to_string(&page).unwrap();
        assert!(written.starts_with("## Questions"), "{written}");
        assert!(written.contains("limpid reply q1"), "{written}");
        assert!(!written.contains("<html"), "markdown must not become html");
        assert_eq!(
            request.source_hash.as_deref(),
            Some(source_hash(written.as_bytes()).as_str())
        );
        fs::remove_dir_all(directory).unwrap();
    }
}
