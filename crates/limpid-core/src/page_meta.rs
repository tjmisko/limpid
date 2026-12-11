//! What the picker shows about an agent page: its title, the project it was
//! written from, the branch, and the session. All of it comes from the page's
//! `<stem>.meta.json`; pages written before `cwd` was recorded are backfilled
//! from the agent's own transcript. The delivery state of its feedback comes
//! from the meta and the replies sidecar beside it.

use crate::{delivery_log, paths::Paths, replies};
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// How many transcript lines to scan for the session's working directory. It
/// sits in the first handful of records.
const TRANSCRIPT_SCAN_LINES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageInfo {
    pub title: String,
    pub project: Option<String>,
    pub branch: Option<String>,
    pub session: Option<String>,
    /// Where the page's saved feedback stands; `None` without feedback.
    pub delivery: Option<DeliveryState>,
}

/// Whether a page's saved feedback reached an agent. It agrees with
/// `limpid-core unsent`: a page is `Unsent` or `Failed` exactly when that
/// command, given the same cutoff, lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryState {
    /// Saved feedback that no attempt has failed to deliver, and that is not
    /// what was last delivered.
    Unsent,
    /// The last attempt reached no agent, and the feedback is still
    /// undelivered.
    Failed { error: Option<String> },
    /// The saved feedback is what was delivered. `at` is the last attempt's
    /// time, when the meta records it.
    Sent { at: Option<SystemTime> },
}

/// Whether `path` is an agent page: an `X.md` with the `X.meta.json` Limpid
/// writes beside it. Feedback on an agent page goes to its sidecar; feedback
/// on any other Markdown file goes into that file, so a `.meta.json` some
/// other tool wrote must not count. One that cannot be read does count: the
/// sidecar is the place that never damages a file.
pub fn is_agent_page(path: &Path) -> bool {
    if path.extension().is_none_or(|extension| extension != "md") || !path.is_file() {
        return false;
    }
    let Ok(bytes) = std::fs::read(path.with_extension("meta.json")) else {
        return path.with_extension("meta.json").is_file();
    };
    serde_json::from_slice::<Value>(&bytes).map_or(true, |meta| meta["agent"].is_string())
}

/// Read the display info for an agent page (`X.md` beside `X.meta.json`). `None` for a plain file or a page with no title. Its
/// delivery state applies no cutoff: see [`page_info_since`].
pub fn page_info(page: &Path, home: Option<&Path>) -> Option<PageInfo> {
    page_info_since(page, home, None)
}

/// [`page_info`], with feedback saved before `since` and never attempted left
/// without a delivery state, as `limpid-core unsent` leaves it out.
pub fn page_info_since(
    page: &Path,
    home: Option<&Path>,
    since: Option<SystemTime>,
) -> Option<PageInfo> {
    let bytes = std::fs::read(page.with_extension("meta.json")).ok()?;
    let meta: Value = serde_json::from_slice(&bytes).ok()?;
    let title = clean_title(meta["title"].as_str()?);
    if title.is_empty() {
        return None;
    }
    let text = |key: &str| {
        meta[key]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let session = text("session_id");
    let (cwd, branch) = recorded_context(&meta, home);
    Some(PageInfo {
        title,
        project: cwd.and_then(|cwd| project_name(Path::new(&cwd), home)),
        branch,
        session,
        delivery: delivery_state(page, &meta, since),
    })
}

/// The cutoff `limpid-core unsent` applies, read without writing: the time in
/// the data directory's `deliveries.since`. A missing file means no delivery
/// was ever recorded, so the cutoff is now, as `unsent` would write it. A file
/// that is not a time is the epoch. `None` without a data directory, where
/// `unsent` lists every page.
pub fn delivery_cutoff(paths: &Paths) -> Option<SystemTime> {
    let path = delivery_log::since_path(paths)?;
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            Some(delivery_log::parse_utc_timestamp(text.trim()).unwrap_or(SystemTime::UNIX_EPOCH))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(SystemTime::now()),
        Err(_) => Some(SystemTime::UNIX_EPOCH),
    }
}

/// Where the feedback saved beside `page` stands, read from its parsed `meta`
/// and its replies sidecar, the way `delivery_log::unsent_pages` reads them.
fn delivery_state(page: &Path, meta: &Value, since: Option<SystemTime>) -> Option<DeliveryState> {
    let saved = replies::read_annotations_file(page).ok()?;
    if !saved.has_feedback() {
        return None;
    }
    let last_delivery: Option<delivery_log::LastDelivery> = meta
        .get(delivery_log::LAST_DELIVERY)
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    let delivered =
        meta[replies::DELIVERED_HASH].as_str() == Some(replies::feedback_hash(&saved).as_str());
    if delivered {
        let at = last_delivery
            .as_ref()
            .and_then(|last| delivery_log::parse_utc_timestamp(&last.at));
        return Some(DeliveryState::Sent { at });
    }
    if let Some(last) = last_delivery {
        if last.via == replies::DeliveryVia::None {
            return Some(DeliveryState::Failed { error: last.error });
        }
        return Some(DeliveryState::Unsent);
    }
    let Some(since) = since else {
        return Some(DeliveryState::Unsent);
    };
    // Only stat the sidecar for undelivered, never-attempted feedback.
    let saved_at = std::fs::metadata(replies::sidecar_path(page))
        .or_else(|_| std::fs::metadata(page.with_extension("meta.json")))
        .and_then(|metadata| metadata.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    if saved_at < since {
        return None;
    }
    Some(DeliveryState::Unsent)
}

/// The working directory of the agent session that wrote `page`: the meta
/// file's `cwd`, else the session transcript's. `None` for a plain file.
pub fn session_cwd(page: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let bytes = std::fs::read(page.with_extension("meta.json")).ok()?;
    let meta: Value = serde_json::from_slice(&bytes).ok()?;
    recorded_context(&meta, home).0.map(PathBuf::from)
}

/// The `cwd` and branch of the session behind a meta file: as recorded, else
/// read from the session transcript.
fn recorded_context(meta: &Value, home: Option<&Path>) -> (Option<String>, Option<String>) {
    let text = |key: &str| {
        meta[key]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let cwd = text("cwd");
    let branch = text("branch");
    if cwd.is_some() {
        return (cwd, branch);
    }
    let transcript = text("source")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| find_claude_transcript(home?, text("session_id")?.as_str()));
    let Some(transcript) = transcript else {
        return (None, branch);
    };
    let (found_cwd, found_branch) = transcript_context(&transcript);
    (found_cwd, branch.or(found_branch))
}

/// Collapse whitespace and drop the markdown that survives in a stored title.
pub fn clean_title(raw: &str) -> String {
    raw.replace(['`', '*'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Cut `text` to at most `max` characters, at a word boundary when one is near
/// the end, with an ellipsis. A single long word is cut hard.
pub fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max).collect();
    let boundary = head
        .char_indices()
        .rev()
        .find(|(_, character)| *character == ' ')
        .filter(|(at, _)| head[..*at].chars().count() >= max / 2);
    match boundary {
        Some((at, _)) => format!(
            "{}…",
            head[..at].trim_end_matches([',', ';', ':', '.', '-', '(', ' '])
        ),
        None => head,
    }
}

/// The project a working directory belongs to: the repository name, looking
/// through worktrees (`~/.worktrees/<repo>/<branch>` and `<repo>/.worktrees/<branch>`).
pub fn project_name(cwd: &Path, home: Option<&Path>) -> Option<String> {
    let parts: Vec<_> = cwd.components().collect();
    if let Some(at) = parts
        .iter()
        .position(|part| part.as_os_str() == ".worktrees")
    {
        let store = cwd.components().take(at).collect::<PathBuf>();
        let global = home.is_some_and(|home| store == home);
        let pick = if global {
            parts.get(at + 1)
        } else {
            at.checked_sub(1).and_then(|before| parts.get(before))
        };
        if let Some(name) = pick.and_then(|part| part.as_os_str().to_str()) {
            return Some(name.to_owned());
        }
    }
    if home.is_some_and(|home| cwd == home) {
        return Some("~".into());
    }
    cwd.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
}

/// The checked-out branch of the repository containing `dir`, read from
/// `.git/HEAD` without running git. `None` outside a repository or detached.
pub fn git_branch(dir: &Path) -> Option<String> {
    for ancestor in dir.ancestors() {
        let dot_git = ancestor.join(".git");
        let git_dir = if dot_git.is_dir() {
            dot_git
        } else if dot_git.is_file() {
            let pointer = std::fs::read_to_string(&dot_git).ok()?;
            let target = pointer.trim().strip_prefix("gitdir:")?.trim();
            ancestor.join(target)
        } else {
            continue;
        };
        let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
        return head
            .trim()
            .strip_prefix("ref: refs/heads/")
            .map(str::to_owned);
    }
    None
}

/// `~/.claude/projects/*/<session>.jsonl`, for a session whose page predates
/// the recorded `cwd`.
pub fn find_claude_transcript(home: &Path, session: &str) -> Option<PathBuf> {
    // The id comes from a file on disk; keep it from naming a path.
    if session.is_empty()
        || !session
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return None;
    }
    let projects = home.join(".claude").join("projects");
    std::fs::read_dir(projects)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join(format!("{session}.jsonl")))
        .find(|path| path.is_file())
}

/// The working directory and branch recorded in a transcript's first records:
/// Claude and Pi put `cwd` on a record, Codex under `payload`.
pub fn transcript_context(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(file) = File::open(path) else {
        return (None, None);
    };
    for line in BufReader::new(file)
        .lines()
        .take(TRANSCRIPT_SCAN_LINES)
        .map_while(Result::ok)
    {
        if !line.contains("\"cwd\"") {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let cwd = record["cwd"]
            .as_str()
            .or_else(|| record.pointer("/payload/cwd").and_then(Value::as_str));
        let Some(cwd) = cwd else {
            continue;
        };
        let branch = record["gitBranch"]
            .as_str()
            .filter(|branch| !branch.is_empty())
            .map(str::to_owned);
        return (Some(cwd.to_owned()), branch);
    }
    (None, None)
}

/// Longest excerpt of a response kept in a page's meta.
const TURN_EXCERPT_CHARS: usize = 80;

/// Which response(s) of a session a page shows, independent of how many
/// responses came after it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResponseIdentity {
    /// Position from the start of the session, from 1, for a single-turn spec.
    pub ordinal: Option<usize>,
    /// Positions from the start of the session, ascending, for a range spec.
    pub ordinals: Vec<usize>,
    /// First non-empty line of the newest response shown, Markdown removed.
    pub excerpt: Option<String>,
}

/// Name the responses `spec` picks out of `turns` (oldest first) by their
/// position from the start of the session. Turns with an empty response are
/// skipped, as the page builder skips them. A spec that does not resolve
/// names nothing.
pub fn response_identity(turns: &[crate::codex::Turn], spec: &str) -> ResponseIdentity {
    let kept: Vec<_> = turns
        .iter()
        .filter(|turn| !turn.response.trim().is_empty())
        .collect();
    let Ok(parsed) = crate::spec::parse(spec) else {
        return ResponseIdentity::default();
    };
    let Ok(resolved) = crate::spec::resolve(&parsed, kept.len()) else {
        return ResponseIdentity::default();
    };
    let Some(newest) = resolved.indices.iter().min().copied() else {
        return ResponseIdentity::default();
    };
    let mut ordinals: Vec<usize> = resolved
        .indices
        .iter()
        .map(|relative| kept.len() - relative)
        .collect();
    ordinals.sort_unstable();
    let excerpt = turn_excerpt(&kept[kept.len() - 1 - newest].response);
    if matches!(parsed, crate::spec::TurnSpec::Single(_)) {
        return ResponseIdentity {
            ordinal: ordinals.first().copied(),
            ordinals: Vec::new(),
            excerpt,
        };
    }
    ResponseIdentity {
        ordinal: None,
        ordinals,
        excerpt,
    }
}

/// The first non-empty line of `response`, without heading, quote, list and
/// emphasis markers, at most 80 characters. `None` when no line has text.
pub fn turn_excerpt(response: &str) -> Option<String> {
    let line = response
        .lines()
        .map(strip_line_markers)
        .map(clean_title)
        .map(|line| line.trim_matches(['_', ' ']).to_owned())
        .find(|line| !line.is_empty())?;
    Some(shorten(&line, TURN_EXCERPT_CHARS))
}

/// Drop the block markers at the start of a Markdown line: headings, quotes,
/// bullets and ordered-list numbers.
fn strip_line_markers(line: &str) -> &str {
    let mut rest = line.trim();
    loop {
        let before = rest;
        rest = rest.trim_start_matches(['#', '>']).trim_start();
        for bullet in ["- ", "* ", "+ "] {
            if let Some(after) = rest.strip_prefix(bullet) {
                rest = after.trim_start();
            }
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && let Some(after) = rest[digits..]
                .strip_prefix(". ")
                .or_else(|| rest[digits..].strip_prefix(") "))
        {
            rest = after.trim_start();
        }
        if rest == before {
            return rest;
        }
    }
}

/// A `file://` URL for `path`, percent-encoding every byte outside the
/// unreserved set and `/`, so spaces and parentheses survive inside a
/// Markdown link target.
pub fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for byte in path.as_os_str().as_encoded_bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || b"-._~/".contains(byte);
        if unreserved {
            url.push(char::from(*byte));
            continue;
        }
        url.push_str(&format!("%{byte:02X}"));
    }
    url
}

/// The Markdown link that leads a feedback message: it names the response by
/// its turn spec, its position in the session and its first line, and points
/// at the page. Meta written before the position was recorded gives a label
/// of just `turn N`.
pub fn response_link(meta: &Value, page: &Path) -> String {
    let spec = meta["turn_spec"]
        .as_str()
        .filter(|spec| !spec.is_empty())
        .unwrap_or("0");
    let mut parts = vec![format!("turn {spec}")];
    let ordinals: Vec<u64> = meta["turn_ordinals"]
        .as_array()
        .map(|values| values.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    if let Some(ordinal) = meta["turn_ordinal"].as_u64() {
        parts.push(format!("response #{ordinal}"));
    } else if let [only] = ordinals[..] {
        parts.push(format!("response #{only}"));
    } else if let (Some(first), Some(last)) = (ordinals.iter().min(), ordinals.iter().max()) {
        parts.push(format!("responses #{first}–#{last}"));
    }
    if let Some(excerpt) = meta["turn_excerpt"]
        .as_str()
        .filter(|excerpt| !excerpt.is_empty())
    {
        parts.push(format!("\"{excerpt}\""));
    }
    let label = parts
        .join(" · ")
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    let absolute = std::path::absolute(page).unwrap_or_else(|_| page.to_path_buf());
    format!("[{label}]({})", file_url(&absolute))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("limpid-page-meta-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn should_name_the_repository_when_the_directory_is_a_global_worktree() {
        let home = Path::new("/home/me");
        assert_eq!(
            project_name(
                Path::new("/home/me/.worktrees/limpid/feat/picker"),
                Some(home)
            )
            .as_deref(),
            Some("limpid")
        );
    }

    #[test]
    fn should_name_the_repository_when_the_directory_is_a_project_local_worktree() {
        let home = Path::new("/home/me");
        assert_eq!(
            project_name(
                Path::new("/home/me/Projects/limpid/.worktrees/fix"),
                Some(home)
            )
            .as_deref(),
            Some("limpid")
        );
    }

    #[test]
    fn should_use_the_directory_name_when_it_is_an_ordinary_checkout() {
        assert_eq!(
            project_name(
                Path::new("/home/me/Projects/limpid"),
                Some(Path::new("/home/me"))
            )
            .as_deref(),
            Some("limpid")
        );
        assert_eq!(
            project_name(Path::new("/home/me"), Some(Path::new("/home/me"))).as_deref(),
            Some("~")
        );
    }

    #[test]
    fn should_cut_a_title_at_a_word_boundary_when_it_is_too_long() {
        assert_eq!(shorten("short", 20), "short");
        assert_eq!(
            shorten("Versioning hurts because a durable run outlives", 30),
            "Versioning hurts because a…"
        );
        assert_eq!(shorten(&"x".repeat(100), 10), "x".repeat(10));
    }

    #[test]
    fn should_strip_markdown_and_extra_whitespace_when_cleaning_a_title() {
        assert_eq!(
            clean_title("Fixed on `fix/x`  **now**\n"),
            "Fixed on fix/x now"
        );
    }

    #[test]
    fn should_read_the_branch_from_head_when_the_directory_is_a_repository() {
        let dir = scratch("branch");
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join(".git/HEAD"), "ref: refs/heads/feat/x\n").unwrap();
        fs::create_dir_all(dir.join("src/deep")).unwrap();
        assert_eq!(git_branch(&dir.join("src/deep")).as_deref(), Some("feat/x"));
        fs::write(dir.join(".git/HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(git_branch(&dir), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_follow_the_gitdir_pointer_when_the_directory_is_a_linked_worktree() {
        let dir = scratch("worktree");
        fs::create_dir_all(dir.join("admin")).unwrap();
        fs::write(dir.join("admin/HEAD"), "ref: refs/heads/wt\n").unwrap();
        fs::create_dir_all(dir.join("checkout")).unwrap();
        fs::write(
            dir.join("checkout/.git"),
            format!("gitdir: {}\n", dir.join("admin").display()),
        )
        .unwrap();
        assert_eq!(git_branch(&dir.join("checkout")).as_deref(), Some("wt"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_backfill_project_and_branch_from_the_session_transcript_when_meta_has_no_cwd() {
        let home = scratch("backfill");
        let projects = home.join(".claude/projects/-p");
        fs::create_dir_all(&projects).unwrap();
        fs::write(
            projects.join("abc-123.jsonl"),
            concat!(
                "{\"type\":\"mode\"}\n",
                "{\"type\":\"user\",\"cwd\":\"/work/limpid\",\"gitBranch\":\"main\"}\n"
            ),
        )
        .unwrap();
        let cache = home.join("cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            cache.join("claude-1.meta.json"),
            r#"{"agent":"claude","session_id":"abc-123","title":"A `title`"}"#,
        )
        .unwrap();
        let info = page_info(&cache.join("claude-1.md"), Some(&home)).unwrap();
        assert_eq!(
            info,
            PageInfo {
                title: "A title".into(),
                project: Some("limpid".into()),
                branch: Some("main".into()),
                session: Some("abc-123".into()),
                delivery: None,
            }
        );
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn should_prefer_recorded_cwd_over_the_transcript_when_meta_has_one() {
        let dir = scratch("recorded");
        fs::write(
            dir.join("claude-1.meta.json"),
            r#"{"title":"T","session_id":"s","cwd":"/work/other","branch":"dev"}"#,
        )
        .unwrap();
        let info = page_info(&dir.join("claude-1.md"), None).unwrap();
        assert_eq!(info.project.as_deref(), Some("other"));
        assert_eq!(info.branch.as_deref(), Some("dev"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_return_nothing_when_the_page_has_no_meta_or_no_title() {
        let dir = scratch("none");
        assert_eq!(page_info(&dir.join("plain.md"), None), None);
        fs::write(dir.join("claude-1.meta.json"), "{}").unwrap();
        assert_eq!(page_info(&dir.join("claude-1.md"), None), None);
        fs::write(dir.join("claude-2.meta.json"), "{not json").unwrap();
        assert_eq!(page_info(&dir.join("claude-2.md"), None), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_refuse_a_session_id_that_names_a_path() {
        let home = scratch("traversal");
        assert_eq!(find_claude_transcript(&home, "../../etc/passwd"), None);
        assert_eq!(find_claude_transcript(&home, ""), None);
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn should_read_a_codex_cwd_from_the_session_meta_payload() {
        let dir = scratch("codex");
        let rollout = dir.join("rollout.jsonl");
        fs::write(
            &rollout,
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"x\",\"cwd\":\"/work/app\"}}\n",
        )
        .unwrap();
        assert_eq!(
            transcript_context(&rollout),
            (Some("/work/app".into()), None)
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_read_session_cwd_when_meta_records_it() {
        let dir = scratch("cwd-recorded");
        fs::write(
            dir.join("claude-1.meta.json"),
            r#"{"cwd":"/work/app","session_id":"s"}"#,
        )
        .unwrap();
        assert_eq!(
            session_cwd(&dir.join("claude-1.md"), None),
            Some(PathBuf::from("/work/app"))
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_read_session_cwd_from_transcript_when_meta_has_no_cwd_or_title() {
        let home = scratch("cwd-transcript");
        let projects = home.join(".claude/projects/-p");
        fs::create_dir_all(&projects).unwrap();
        fs::write(
            projects.join("abc-1.jsonl"),
            "{\"type\":\"user\",\"cwd\":\"/work/limpid\"}\n",
        )
        .unwrap();
        fs::write(home.join("claude-1.meta.json"), r#"{"session_id":"abc-1"}"#).unwrap();
        assert_eq!(
            session_cwd(&home.join("claude-1.md"), Some(&home)),
            Some(PathBuf::from("/work/limpid"))
        );
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn should_return_no_session_cwd_when_meta_is_missing_or_unparseable() {
        let dir = scratch("cwd-none");
        assert_eq!(session_cwd(&dir.join("plain.md"), None), None);
        fs::write(dir.join("bad.meta.json"), "{nope").unwrap();
        assert_eq!(session_cwd(&dir.join("bad.md"), None), None);
        fs::write(dir.join("empty.meta.json"), "{}").unwrap();
        assert_eq!(session_cwd(&dir.join("empty.md"), None), None);
        let _ = fs::remove_dir_all(dir);
    }

    fn turns(responses: &[&str]) -> Vec<crate::codex::Turn> {
        responses
            .iter()
            .map(|response| crate::codex::Turn {
                prompt: "p".into(),
                response: (*response).into(),
                at: None,
            })
            .collect()
    }

    #[test]
    fn should_count_the_ordinal_from_the_session_start_when_the_spec_is_relative() {
        let session = turns(&["one", "two", "three", "four"]);
        let newest = response_identity(&session, "0");
        assert_eq!(newest.ordinal, Some(4));
        assert!(newest.ordinals.is_empty());
        assert_eq!(newest.excerpt.as_deref(), Some("four"));
        assert_eq!(response_identity(&session, "").ordinal, Some(4));
        assert_eq!(response_identity(&session, "3").ordinal, Some(1));
    }

    #[test]
    fn should_skip_empty_responses_when_counting_ordinals() {
        let session = turns(&["one", "  ", "three"]);
        assert_eq!(response_identity(&session, "1").ordinal, Some(1));
        assert_eq!(response_identity(&session, "0").ordinal, Some(2));
    }

    #[test]
    fn should_store_ascending_ordinals_and_the_newest_excerpt_when_the_spec_is_a_range() {
        let session = turns(&["one", "two", "three", "four", "five"]);
        let range = response_identity(&session, "1..=3");
        assert_eq!(range.ordinal, None);
        assert_eq!(range.ordinals, vec![2, 3, 4]);
        assert_eq!(range.excerpt.as_deref(), Some("four"));
        assert_eq!(response_identity(&session, "3..").ordinals, vec![1, 2]);
        assert_eq!(response_identity(&session, "0..1").ordinals, vec![5]);
    }

    #[test]
    fn should_name_nothing_when_the_spec_does_not_resolve() {
        let session = turns(&["one"]);
        assert_eq!(
            response_identity(&session, "4"),
            ResponseIdentity::default()
        );
        assert_eq!(
            response_identity(&session, "x"),
            ResponseIdentity::default()
        );
        assert_eq!(response_identity(&[], "0"), ResponseIdentity::default());
    }

    #[test]
    fn should_strip_markdown_markers_when_taking_the_excerpt() {
        assert_eq!(
            turn_excerpt("\n\n## **Plan** for `limpid`\nbody").as_deref(),
            Some("Plan for limpid")
        );
        assert_eq!(turn_excerpt("> - item one").as_deref(), Some("item one"));
        assert_eq!(turn_excerpt("12. twelfth").as_deref(), Some("twelfth"));
        assert_eq!(
            turn_excerpt("_emphasis_ here").as_deref(),
            Some("emphasis_ here")
        );
        assert_eq!(
            turn_excerpt("snake_case_name").as_deref(),
            Some("snake_case_name")
        );
        assert_eq!(turn_excerpt("#\n> \n---x").as_deref(), Some("---x"));
        assert_eq!(turn_excerpt("   \n#  \n"), None);
    }

    #[test]
    fn should_cut_the_excerpt_to_80_characters_when_the_line_is_long() {
        let long = "word ".repeat(40);
        let excerpt = turn_excerpt(&long).unwrap();
        assert!(excerpt.chars().count() <= 81, "{excerpt}");
        assert!(excerpt.ends_with('…'));
        let wide = "é".repeat(200);
        assert_eq!(turn_excerpt(&wide).unwrap().chars().count(), 80);
    }

    #[test]
    fn should_percent_encode_spaces_and_link_syntax_when_building_a_file_url() {
        assert_eq!(
            file_url(Path::new("/home/me/My Pages/a (1)[x].md")),
            "file:///home/me/My%20Pages/a%20%281%29%5Bx%5D.md"
        );
        assert_eq!(file_url(Path::new("/c/é%.md")), "file:///c/%C3%A9%25.md");
    }

    #[test]
    fn should_be_an_agent_page_only_when_limpids_meta_is_beside_a_markdown_file() {
        let dir = scratch("is-agent");
        let page = dir.join("claude-1.md");
        let meta = dir.join("claude-1.meta.json");
        fs::write(&meta, r#"{"agent":"claude"}"#).unwrap();
        assert!(!is_agent_page(&page), "the page itself is missing");
        fs::write(&page, "# Answer\n").unwrap();
        fs::write(dir.join("claude-1.html"), "<p>x</p>").unwrap();
        assert!(is_agent_page(&page));
        assert!(!is_agent_page(&dir.join("claude-1.html")));
        assert!(!is_agent_page(&meta));
        fs::write(&meta, "{half").unwrap();
        assert!(is_agent_page(&page), "never write into a page in doubt");
        fs::write(&meta, r#"{"title":"mine"}"#).unwrap();
        assert!(!is_agent_page(&page), "another tool's meta file");
        fs::remove_file(&meta).unwrap();
        assert!(!is_agent_page(&page));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_name_a_range_of_responses_when_the_meta_has_turn_ordinals() {
        let link = response_link(
            &serde_json::json!({
                "turn_spec": "0..=2", "turn_ordinals": [10, 11, 12],
                "turn_excerpt": "Use [SQLite]"
            }),
            Path::new("/c/p.md"),
        );
        assert_eq!(
            link,
            "[turn 0..=2 · responses #10–#12 · \"Use \\[SQLite\\]\"](file:///c/p.md)"
        );
    }

    /// An agent page `stem` in `dir`, with `feedback` saved beside it.
    fn agent_page(dir: &Path, stem: &str, feedback: Option<&str>) -> crate::transport::Handoff {
        let markdown = dir.join(format!("{stem}.md"));
        fs::write(&markdown, "# Answer\n").unwrap();
        fs::write(
            dir.join(format!("{stem}.meta.json")),
            r#"{"agent":"claude","session_id":"s","title":"Answer"}"#,
        )
        .unwrap();
        if let Some(text) = feedback {
            let mut saved = replies::AgentReplies::default();
            saved.replies.insert("q1".into(), text.into());
            saved.save(&replies::sidecar_path(&markdown)).unwrap();
        }
        crate::transport::Handoff {
            path: markdown,
            theme: crate::transport::Scheme::Dark,
            source: None,
            source_hash: None,
            source_backed: false,
            args: Vec::new(),
            cwd: None,
        }
    }

    fn last_delivery(via: replies::DeliveryVia, error: Option<&str>) -> delivery_log::LastDelivery {
        delivery_log::LastDelivery {
            at: "2026-11-28T21:04:11Z".into(),
            via,
            error: error.map(str::to_owned),
        }
    }

    fn state(page: &Path, since: Option<SystemTime>) -> Option<DeliveryState> {
        page_info_since(page, None, since).unwrap().delivery
    }

    #[test]
    fn should_give_no_delivery_state_when_the_page_has_no_feedback() {
        let dir = scratch("delivery-none");
        agent_page(&dir, "claude-1", None);
        agent_page(&dir, "claude-2", Some("   "));
        assert_eq!(state(&dir.join("claude-1.md"), None), None);
        assert_eq!(state(&dir.join("claude-2.md"), None), None, "blank text");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_be_unsent_when_feedback_was_never_delivered() {
        let dir = scratch("delivery-unsent");
        agent_page(&dir, "claude-1", Some("yes"));
        assert_eq!(
            state(&dir.join("claude-1.md"), None),
            Some(DeliveryState::Unsent)
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_be_failed_when_the_last_attempt_reached_no_agent() {
        let dir = scratch("delivery-failed");
        let request = agent_page(&dir, "claude-1", Some("yes"));
        let last = last_delivery(replies::DeliveryVia::None, Some("socket gone"));
        delivery_log::write_last_delivery(&request, &last).unwrap();
        // A failed attempt shows however old the feedback is.
        assert_eq!(
            state(
                &dir.join("claude-1.md"),
                Some(SystemTime::now() + std::time::Duration::from_secs(60))
            ),
            Some(DeliveryState::Failed {
                error: Some("socket gone".into())
            })
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_be_sent_at_the_last_attempt_when_the_feedback_was_delivered() {
        let dir = scratch("delivery-sent");
        let request = agent_page(&dir, "claude-1", Some("yes"));
        replies::record_delivered(&request).unwrap();
        assert_eq!(
            state(&dir.join("claude-1.md"), None),
            Some(DeliveryState::Sent { at: None })
        );
        let last = last_delivery(replies::DeliveryVia::Socket, None);
        delivery_log::write_last_delivery(&request, &last).unwrap();
        assert_eq!(
            state(&dir.join("claude-1.md"), None),
            Some(DeliveryState::Sent {
                at: delivery_log::parse_utc_timestamp(&last.at)
            })
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_be_unsent_when_feedback_changed_after_a_successful_delivery() {
        let dir = scratch("delivery-changed");
        let request = agent_page(&dir, "claude-1", Some("yes"));
        replies::record_delivered(&request).unwrap();
        delivery_log::write_last_delivery(
            &request,
            &last_delivery(replies::DeliveryVia::Command, None),
        )
        .unwrap();
        let mut saved = replies::AgentReplies::default();
        saved.replies.insert("q1".into(), "no, actually".into());
        saved.save(&replies::sidecar_path(&request.path)).unwrap();
        let cutoff = SystemTime::now() + std::time::Duration::from_secs(60);
        assert_eq!(
            state(&dir.join("claude-1.md"), Some(cutoff)),
            Some(DeliveryState::Unsent),
            "an attempted page shows past the cutoff, as unsent lists it"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_give_no_delivery_state_when_untried_feedback_predates_the_cutoff() {
        let dir = scratch("delivery-cutoff");
        let request = agent_page(&dir, "claude-1", Some("old"));
        let old = SystemTime::now() - std::time::Duration::from_secs(30 * 86_400);
        fs::File::options()
            .write(true)
            .open(replies::sidecar_path(&request.path))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let cutoff = SystemTime::now() - std::time::Duration::from_secs(86_400);
        assert_eq!(state(&dir.join("claude-1.md"), Some(cutoff)), None);
        assert_eq!(
            state(&dir.join("claude-1.md"), None),
            Some(DeliveryState::Unsent)
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_read_the_cutoff_without_writing_it_when_the_since_file_is_missing() {
        let dir = scratch("delivery-since");
        let paths = Paths {
            data: Some(dir.join("data")),
            ..Paths::default()
        };
        let before = SystemTime::now();
        let cutoff = delivery_cutoff(&paths).unwrap();
        assert!(cutoff >= before, "a missing file is now");
        assert!(
            !delivery_log::since_path(&paths).unwrap().exists(),
            "nothing written"
        );
        fs::create_dir_all(paths.data_dir().unwrap()).unwrap();
        fs::write(
            delivery_log::since_path(&paths).unwrap(),
            "2026-11-25T00:00:00Z\n",
        )
        .unwrap();
        assert_eq!(
            delivery_cutoff(&paths),
            delivery_log::parse_utc_timestamp("2026-11-25T00:00:00Z")
        );
        fs::write(delivery_log::since_path(&paths).unwrap(), "garbage").unwrap();
        assert_eq!(delivery_cutoff(&paths), Some(SystemTime::UNIX_EPOCH));
        assert_eq!(delivery_cutoff(&Paths::default()), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn should_label_turn_0_when_the_meta_has_no_turn_spec() {
        assert_eq!(
            response_link(&Value::Null, Path::new("/c/p.md")),
            "[turn 0](file:///c/p.md)"
        );
    }
}
