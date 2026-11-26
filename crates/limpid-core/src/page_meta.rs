//! What the picker shows about an agent page: its title, the project it was
//! written from, the branch, and the session. All of it comes from the page's
//! `<stem>.meta.json`; pages written before `cwd` was recorded are backfilled
//! from the agent's own transcript.

use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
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
}

/// Read the display info for an agent page (`X.html` or `X.md` beside
/// `X.meta.json`). `None` for a plain file or a page with no title.
pub fn page_info(page: &Path, home: Option<&Path>) -> Option<PageInfo> {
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
    })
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
        let info = page_info(&cache.join("claude-1.html"), Some(&home)).unwrap();
        assert_eq!(
            info,
            PageInfo {
                title: "A title".into(),
                project: Some("limpid".into()),
                branch: Some("main".into()),
                session: Some("abc-123".into()),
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
            session_cwd(&home.join("claude-1.html"), Some(&home)),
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
}
