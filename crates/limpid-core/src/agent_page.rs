use crate::{
    codex::Turn,
    paths::Paths,
    render::{self, RenderMode, Rendered, TocItem},
    spec::{self, ResolvedTurnSpec},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    error::Error,
    path::{Path, PathBuf},
};

/// How many agent pages without feedback the cache keeps.
pub const KEEP_AGENT_PAGES: usize = 500;

/// The `<page>.meta.json` written beside every agent page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PageMeta {
    pub agent: String,
    pub session_id: Option<String>,
    pub turn_spec: String,
    pub source: Option<PathBuf>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub feedback_sock: Option<String>,
    /// Working directory and branch the session was in when the page was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Position of the response from the start of the session, from 1, for a
    /// single-turn spec. Stable as later turns arrive, unlike `turn_spec`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_ordinal: Option<usize>,
    /// Positions from the start of the session, ascending, for a range spec.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_ordinals: Option<Vec<usize>>,
    /// First non-empty line of the (newest) response, Markdown removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_excerpt: Option<String>,
    /// Timestamp of the response, when the transcript records one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_at: Option<String>,
}

/// Where the turns of a page came from: everything the meta records besides
/// what the turns themselves say.
#[derive(Debug, Clone, Default)]
pub struct PageSession<'a> {
    pub agent: &'a str,
    pub model: Option<&'a str>,
    pub session_id: Option<String>,
    pub source: Option<PathBuf>,
    pub feedback_sock: Option<String>,
    pub cwd: Option<String>,
}

/// Render the turns `spec` picks out of `turns` (oldest first) into the cache
/// as `<agent>-<hash>.html` with its `.md` and `.meta.json`, and return the
/// HTML path. Does not prune; call [`prune_pages`] after.
pub fn write_page(
    turns: &[Turn],
    spec: &str,
    session: PageSession<'_>,
    headings: &[String],
    paths: &Paths,
) -> Result<PathBuf, Box<dyn Error>> {
    let page = build_with_paths(turns, spec, session.model, headings, paths)?;
    let cache = paths.cache_dir().ok_or("a cache directory is required")?;
    std::fs::create_dir_all(&cache)?;
    let filename = page_filename(
        session.agent,
        session.session_id.as_deref(),
        spec,
        &page.content_hash,
    );
    let destination = cache.join(filename);
    std::fs::write(
        &destination,
        render::externalize_assets(&page.html, &cache, paths)?,
    )?;
    // The native viewer opens this; its replies sidecar is keyed by the same
    // page stem as the HTML page's.
    let mut markdown_path = destination.clone();
    markdown_path.set_extension("md");
    std::fs::write(&markdown_path, &page.markdown)?;
    let mut meta_path = destination.clone();
    meta_path.set_extension("meta.json");
    let identity = crate::page_meta::response_identity(turns, spec);
    std::fs::write(
        meta_path,
        serde_json::to_vec_pretty(&PageMeta {
            agent: session.agent.to_owned(),
            session_id: session.session_id,
            turn_spec: spec.to_owned(),
            source: session.source,
            title: page.title.clone(),
            feedback_sock: session.feedback_sock,
            branch: session
                .cwd
                .as_deref()
                .and_then(|cwd| crate::page_meta::git_branch(Path::new(cwd))),
            cwd: session.cwd,
            turn_ordinal: identity.ordinal,
            turn_ordinals: Some(identity.ordinals).filter(|ordinals| !ordinals.is_empty()),
            turn_excerpt: identity.excerpt,
            turn_at: newest_chosen_time(turns, spec),
        })?,
    )?;
    Ok(destination)
}

/// The time of the newest response `spec` picks out of `turns`, skipping
/// empty responses as the page builder does.
fn newest_chosen_time(turns: &[Turn], spec: &str) -> Option<String> {
    let kept: Vec<_> = turns
        .iter()
        .filter(|turn| !turn.response.trim().is_empty())
        .collect();
    let resolved = spec::resolve(&spec::parse(spec).ok()?, kept.len()).ok()?;
    let newest = resolved.indices.iter().min().copied()?;
    kept[kept.len() - 1 - newest].at.clone()
}

pub fn page_filename(agent: &str, session: Option<&str>, spec: &str, content_hash: &str) -> String {
    let joined = format!("{agent}\0{}\0{spec}\0{content_hash}", session.unwrap_or(""));
    let digest = blake3::hash(joined.as_bytes()).to_hex().to_string();
    format!("{agent}-{}.html", &digest[..16])
}

/// Keep the newest [`KEEP_AGENT_PAGES`] agent pages in `cache`, plus every
/// page with feedback and `preserve`, removing the rest with their sidecars.
pub fn prune_pages(cache: &Path, preserve: &Path) -> Result<(), Box<dyn Error>> {
    let mut pages = std::fs::read_dir(cache)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|extension| extension.to_str()) == Some("html")
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        ["codex-", "claude-", "pi-", "opencode-"]
                            .iter()
                            .any(|prefix| name.starts_with(prefix))
                    })
        })
        .collect::<Vec<_>>();
    pages.sort_by_key(|path| {
        std::cmp::Reverse(
            std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok(),
        )
    });
    let (protected, unprotected): (Vec<_>, Vec<_>) =
        pages.into_iter().partition(|page| page_has_feedback(page));
    let keep = KEEP_AGENT_PAGES.saturating_sub(protected.len());
    for page in unprotected.into_iter().skip(keep) {
        if page == preserve {
            continue;
        }
        std::fs::remove_file(&page)?;
        for extension in ["meta.json", "md", "replies.json", "revision"] {
            let mut associated = page.clone();
            associated.set_extension(extension);
            if associated.exists() {
                std::fs::remove_file(associated)?;
            }
        }
    }
    Ok(())
}

/// Annotations of an agent page: those embedded in the HTML plus those the
/// native viewer saved to the `<page>.replies.json` sidecar. The sidecar is
/// newer, so its entries win.
pub fn page_annotations(page: &Path) -> Result<crate::replies::AgentReplies, Box<dyn Error>> {
    let mut merged = crate::replies::read_annotations_file(page)?;
    let sidecar = crate::replies::AgentReplies::load(&crate::replies::sidecar_path(page))?;
    merged.replies.extend(sidecar.replies);
    merged.comments.extend(sidecar.comments);
    if crate::replies::sidecar_path(page).exists() {
        merged.edits = sidecar.edits;
    }
    Ok(merged)
}

pub fn page_has_feedback(page: &Path) -> bool {
    match page_annotations(page) {
        Ok(replies) => {
            !replies.replies.is_empty() || !replies.comments.is_empty() || !replies.edits.is_empty()
        }
        Err(_) => false,
    }
}

#[derive(Debug, Clone)]
pub struct AgentPage {
    pub html: String,
    pub context: String,
    pub title: String,
    pub content_hash: String,
    /// The Markdown the page was rendered from, for the native viewer.
    pub markdown: String,
}

/// One turn per `# Turn N` section, oldest first, the prompt quoted above
/// the response; a single turn is just its response.
fn markdown_for(kind: &str, turns: &[(usize, &Turn)]) -> String {
    if kind == "single" {
        return turns
            .first()
            .map(|(_, turn)| turn.response.clone())
            .unwrap_or_default();
    }
    let mut markdown = String::new();
    for (index, turn) in turns {
        markdown.push_str(&format!("# Turn {index}\n\n"));
        if !turn.prompt.trim().is_empty() {
            for line in turn.prompt.trim().lines() {
                markdown.push_str(&format!("> {line}\n"));
            }
            markdown.push('\n');
        }
        markdown.push_str(turn.response.trim_end());
        markdown.push_str("\n\n");
    }
    markdown
}

pub fn first_line(source: &str) -> String {
    let line = source
        .lines()
        .map(|line| line.trim_start_matches('#').trim())
        .map(|line| line.trim_matches(['*', '_', '`', '>', '#', ' ']))
        .map(crate::page_meta::clean_title)
        .find(|line| !line.is_empty())
        .unwrap_or_else(|| "Response".to_owned());
    crate::page_meta::shorten(&line, 80)
}

pub fn build(
    turns: &[Turn],
    requested: &str,
    model: Option<&str>,
    headings: &[String],
) -> Result<AgentPage, String> {
    build_with_paths(turns, requested, model, headings, &Paths::default())
}

pub fn build_with_paths(
    turns: &[Turn],
    requested: &str,
    model: Option<&str>,
    headings: &[String],
    paths: &Paths,
) -> Result<AgentPage, String> {
    let kept: Vec<_> = turns
        .iter()
        .filter(|turn| !turn.response.trim().is_empty())
        .collect();
    let spec = spec::parse(requested)?;
    let ResolvedTurnSpec { kind, indices } = spec::resolve(&spec, kept.len())?;
    let newest = *indices.iter().min().ok_or("No response to read yet.")?;
    let oldest = *indices.iter().max().ok_or("No response to read yet.")?;
    let response = &kept[kept.len() - 1 - newest].response;
    let title = first_line(response);
    let context = if kind == "single" || indices.len() == 1 {
        format!("turn {newest}")
    } else {
        format!("turns {newest}–{oldest}")
    };
    let mut content = String::new();
    for index in &indices {
        let turn = kept[kept.len() - 1 - index];
        content.push_str(&format!("{index}\0{}\0{}", turn.prompt, turn.response));
    }
    let content_hash = crate::replies::source_hash(content.as_bytes());
    let rendered = if kind == "single" {
        let mut rendered = render::render_with_paths(response, RenderMode::Agent, headings, paths);
        rendered.title.clone_from(&title);
        rendered
    } else {
        let mut used = HashMap::<String, usize>::new();
        let mut question_number = 0usize;
        let mut toc = Vec::<TocItem>::new();
        let mut body = String::new();
        let mut sources = HashMap::new();
        for index in indices.iter().rev() {
            let turn = kept[kept.len() - 1 - index];
            sources.insert(format!("turn-{index}"), turn.response.clone());
            let rendered = render::render_with_state_paths(
                &turn.response,
                RenderMode::Agent,
                headings,
                &mut used,
                &mut question_number,
                paths,
            );
            let turn_id = format!("turn-{index}");
            toc.push(TocItem {
                depth: 1,
                id: turn_id.clone(),
                text: format!("Turn {index}"),
            });
            toc.extend(rendered.toc.into_iter().map(|mut item| {
                item.depth = 2;
                item
            }));
            let tag = if *index == 0 {
                "<span class=\"turn-tag\">most recent</span>"
            } else {
                ""
            };
            let prompt = if turn.prompt.trim().is_empty() {
                "<div class=\"prompt-text placeholder\">(no prompt recorded)</div>".into()
            } else {
                format!(
                    "<div class=\"prompt-text\">{}</div>",
                    render::escape_html(&turn.prompt)
                )
            };
            body.push_str(&format!("<section class=\"turn\" id=\"{turn_id}\"><div class=\"turn-head\"><span class=\"turn-index\">Turn {index}</span>{tag}</div><div class=\"prompt\"><span class=\"role\">You</span>{prompt}</div><div class=\"response\">{}</div></section>", rendered.body));
        }
        Rendered {
            title: title.clone(),
            body,
            toc,
            sources,
        }
    };
    let meta = [model.unwrap_or(""), &context]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let chosen: Vec<(usize, &Turn)> = indices
        .iter()
        .rev()
        .map(|index| (*index, kept[kept.len() - 1 - index]))
        .collect();
    Ok(AgentPage {
        markdown: markdown_for(kind, &chosen),
        html: render::page_with_paths(&rendered, &meta, paths),
        context,
        title,
        content_hash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renders_selected_turns_oldest_first_with_shared_heading_ids() {
        let turns = [
            Turn {
                prompt: "first".into(),
                response: "## Plan\n\none".into(),
                at: None,
            },
            Turn {
                prompt: "second".into(),
                response: "## Plan\n\ntwo".into(),
                at: None,
            },
        ];
        let page = build(&turns, "0..2", Some("model"), &["Questions".into()]).unwrap();
        assert_eq!(page.context, "turns 0–1");
        assert!(page.html.find("Turn 1").unwrap() < page.html.find("Turn 0").unwrap());
        assert!(page.html.contains("id=\"plan\""));
        assert!(page.html.contains("id=\"plan-2\""));
        assert!(page.html.contains("model · turns 0–1"));
    }

    #[test]
    fn should_use_the_response_as_markdown_when_one_turn_is_selected() {
        let turns = [Turn {
            prompt: "p".into(),
            response: "## Plan\n\n- a\n".into(),
            at: None,
        }];
        let page = build(&turns, "", None, &[]).unwrap();
        assert_eq!(page.markdown, "## Plan\n\n- a\n");
    }

    #[test]
    fn should_write_turn_sections_oldest_first_when_several_turns_are_selected() {
        let turn = |prompt: &str, response: &str| Turn {
            prompt: prompt.into(),
            response: response.into(),
            at: None,
        };
        let page = build(
            &[turn("first\nask", "one"), turn("", "two")],
            "0..2",
            None,
            &[],
        )
        .unwrap();
        assert_eq!(
            page.markdown,
            "# Turn 1\n\n> first\n> ask\n\none\n\n# Turn 0\n\ntwo\n\n"
        );
    }

    #[test]
    fn multi_turn_pages_embed_per_turn_sources() {
        let turn = |response: &str| Turn {
            prompt: "p".into(),
            response: response.into(),
            at: None,
        };
        let page = build(
            &[turn("## one\n\nalpha"), turn("## two\n\nbeta")],
            "0..2",
            None,
            &[],
        )
        .unwrap();
        assert!(page.html.contains("\"turn-0\":\"## two\\n\\nbeta\""));
        assert!(page.html.contains("\"turn-1\":\"## one\\n\\nalpha\""));
    }

    #[test]
    fn content_hash_tracks_only_the_selected_turns() {
        let turn = |prompt: &str, response: &str| Turn {
            prompt: prompt.into(),
            response: response.into(),
            at: None,
        };
        let before = [turn("x", "oldest"), turn("a", "one"), turn("b", "two")];
        let after = [
            turn("x", "oldest"),
            turn("a", "one"),
            turn("b", "two"),
            turn("c", "three"),
        ];
        let first = build(&before, "0", None, &[]).unwrap();
        assert_eq!(
            first.content_hash,
            build(&before, "0", None, &[]).unwrap().content_hash
        );
        assert_ne!(
            first.content_hash,
            build(&after, "0", None, &[]).unwrap().content_hash
        );
        assert_ne!(
            first.content_hash,
            build(&before, "0..3", None, &[]).unwrap().content_hash
        );
    }

    #[test]
    fn meta_line_title_and_escaping_follow_the_page_contract() {
        let turn = |response: &str| Turn {
            prompt: "p".into(),
            response: response.into(),
            at: None,
        };
        let no_model = build(&[turn("# Hi")], "", None, &[]).unwrap();
        assert!(no_model.html.contains("<p class=\"meta\">turn 0</p>"));
        let escaped = build(&[turn("x")], "", Some("<b>m</b>"), &[]).unwrap();
        assert!(escaped.html.contains("&lt;b&gt;m&lt;/b&gt;"));
        assert!(!escaped.html.contains("<b>m</b>"));
        assert_eq!(
            build(&[turn("***")], "", None, &[]).unwrap().title,
            "Response"
        );
        let long = format!("# {}", "x".repeat(200));
        assert_eq!(
            build(&[turn(&long)], "", None, &[]).unwrap().title.len(),
            80
        );
    }

    #[test]
    fn page_filename_is_deterministic_and_separates_sessions() {
        let name = page_filename("pi", Some("s1"), "0", "abc");
        assert_eq!(name, page_filename("pi", Some("s1"), "0", "abc"));
        assert!(name.starts_with("pi-"));
        assert!(name.ends_with(".html"));
        assert_eq!(name.len(), "pi-".len() + 16 + ".html".len());
        assert_ne!(name, page_filename("pi", Some("s2"), "0", "abc"));
        assert_ne!(name, page_filename("pi", Some("s1"), "1", "abc"));
        assert_ne!(name, page_filename("pi", Some("s1"), "0", "def"));
        assert_ne!(name, page_filename("claude", Some("s1"), "0", "abc"));
    }

    #[test]
    fn should_remove_the_markdown_sidecar_when_pruning_an_old_page() {
        use std::fs::{File, FileTimes};
        let cache = std::env::temp_dir().join(format!("limpid-prune-md-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        std::fs::create_dir_all(&cache).unwrap();
        let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        for index in 0..(KEEP_AGENT_PAGES as u64 + 1) {
            let page = cache.join(format!("pi-{index:03}.html"));
            File::create(&page).unwrap();
            File::create(page.with_extension("md")).unwrap();
            File::open(&page)
                .unwrap()
                .set_times(
                    FileTimes::new().set_modified(base + std::time::Duration::from_secs(index)),
                )
                .unwrap();
        }
        let newest = cache.join(format!("pi-{:03}.html", KEEP_AGENT_PAGES));
        prune_pages(&cache, &newest).unwrap();
        assert!(!cache.join("pi-000.html").exists());
        assert!(
            !cache.join("pi-000.md").exists(),
            "the sidecar goes with its page"
        );
        assert!(
            cache
                .join(format!("pi-{:03}.md", KEEP_AGENT_PAGES))
                .exists()
        );
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn pruning_keeps_pages_with_feedback() {
        use std::fs::{File, FileTimes};
        let cache = std::env::temp_dir().join(format!("limpid-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        std::fs::create_dir_all(&cache).unwrap();
        let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        for index in 0..(KEEP_AGENT_PAGES as u64 + 5) {
            let page = cache.join(format!("pi-{index:02}.html"));
            File::create(&page).unwrap();
            File::open(&page)
                .unwrap()
                .set_times(
                    FileTimes::new().set_modified(base + std::time::Duration::from_secs(index)),
                )
                .unwrap();
        }
        let protected = cache.join("pi-00.html");
        std::fs::write(
            &protected,
            r#"<html><body><script type="application/json" id="limpid-annotations">{"replies":{"q1":"keep"},"comments":{}}</script></body></html>"#,
        )
        .unwrap();
        let corrupt = cache.join("pi-02.html");
        std::fs::write(&corrupt, b"<html>not json</html>").unwrap();
        File::open(&protected)
            .unwrap()
            .set_times(FileTimes::new().set_modified(base))
            .unwrap();
        File::open(&corrupt)
            .unwrap()
            .set_times(FileTimes::new().set_modified(base + std::time::Duration::from_secs(2)))
            .unwrap();

        let newest = cache.join(format!("pi-{:02}.html", KEEP_AGENT_PAGES + 4));
        prune_pages(&cache, &newest).unwrap();

        let pages = std::fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("html"))
            .count();
        assert_eq!(pages, KEEP_AGENT_PAGES);
        assert!(cache.join("pi-00.html").exists());
        assert!(protected.exists());
        assert!(!cache.join("pi-01.html").exists());
        assert!(!cache.join("pi-02.html").exists());
        assert!(cache.join("pi-06.html").exists());
        std::fs::remove_dir_all(&cache).unwrap();
    }

    fn write_agent_page_set(cache: &Path, name: &str, sidecar: Option<&str>) -> PathBuf {
        let page = cache.join(format!("{name}.html"));
        std::fs::write(&page, "<html><body></body></html>").unwrap();
        std::fs::write(page.with_extension("md"), "# Q\n").unwrap();
        std::fs::write(
            page.with_extension("meta.json"),
            r#"{"agent":"claude","turn_spec":"2","title":"Pick a store"}"#,
        )
        .unwrap();
        if let Some(sidecar) = sidecar {
            std::fs::write(page.with_extension("replies.json"), sidecar).unwrap();
        }
        page
    }

    #[test]
    fn should_prefer_the_sidecar_when_html_and_sidecar_answer_the_same_question() {
        let cache = std::env::temp_dir().join(format!("limpid-side2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        std::fs::create_dir_all(&cache).unwrap();
        let page = write_agent_page_set(&cache, "claude-def", Some(r#"{"replies":{"q1":"new"}}"#));
        std::fs::write(
            &page,
            r#"<html><body><script type="application/json" id="limpid-annotations">{"replies":{"q1":"old","q2":"kept"},"comments":{}}</script></body></html>"#,
        )
        .unwrap();
        let merged = page_annotations(&page).unwrap();
        assert_eq!(merged.replies["q1"], "new");
        assert_eq!(merged.replies["q2"], "kept");
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn should_keep_and_clean_sidecars_when_pruning_agent_pages() {
        use std::fs::{File, FileTimes};
        let cache = std::env::temp_dir().join(format!("limpid-side3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        std::fs::create_dir_all(&cache).unwrap();
        let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let answered =
            write_agent_page_set(&cache, "claude-000", Some(r#"{"replies":{"q1":"keep"}}"#));
        let blank = write_agent_page_set(&cache, "claude-001", Some(r#"{}"#));
        File::open(&answered)
            .unwrap()
            .set_times(FileTimes::new().set_modified(base))
            .unwrap();
        File::open(&blank)
            .unwrap()
            .set_times(FileTimes::new().set_modified(base + std::time::Duration::from_secs(1)))
            .unwrap();
        let mut newest = blank.clone();
        for index in 0..KEEP_AGENT_PAGES {
            newest = write_agent_page_set(&cache, &format!("claude-1{index:02}"), None);
            File::open(&newest)
                .unwrap()
                .set_times(
                    FileTimes::new()
                        .set_modified(base + std::time::Duration::from_secs(10 + index as u64)),
                )
                .unwrap();
        }
        prune_pages(&cache, &newest).unwrap();
        assert!(answered.exists());
        assert!(answered.with_extension("replies.json").exists());
        assert!(!blank.exists());
        assert!(
            !blank.with_extension("replies.json").exists(),
            "no orphan sidecar"
        );
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn pruning_keeps_the_new_page_when_feedback_fills_the_cache() {
        use std::fs::File;
        let cache = std::env::temp_dir().join(format!("limpid-prune-full-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        std::fs::create_dir_all(&cache).unwrap();
        for index in 0..KEEP_AGENT_PAGES as u64 {
            let page = cache.join(format!("pi-{index:02}.html"));
            std::fs::write(
                &page,
                r#"<html><body><script type="application/json" id="limpid-annotations">{"replies":{"q1":"keep"},"comments":{}}</script></body></html>"#,
            )
            .unwrap();
        }
        let fresh = cache.join("pi-fresh.html");
        File::create(&fresh).unwrap();
        prune_pages(&cache, &fresh).unwrap();
        assert!(fresh.exists());
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn page_meta_reads_old_files_without_new_fields() {
        let old: PageMeta = serde_json::from_str(
            r#"{"agent":"pi","session_id":"s","turn_spec":"0","source":"/tmp/a.jsonl"}"#,
        )
        .unwrap();
        assert_eq!(old.agent, "pi");
        assert!(old.title.is_empty());
        assert!(old.feedback_sock.is_none());
        let new: PageMeta = serde_json::from_str(
            r#"{"agent":"pi","session_id":null,"turn_spec":"0","source":null,"title":"T","feedback_sock":"/run/s.sock"}"#,
        )
        .unwrap();
        assert_eq!(new.title, "T");
        assert_eq!(new.feedback_sock.as_deref(), Some("/run/s.sock"));
        assert!(new.turn_ordinal.is_none());
        assert!(new.turn_ordinals.is_none());
        assert!(new.turn_excerpt.is_none());
        assert!(new.turn_at.is_none());
    }

    fn written_meta(cache: &Path, spec: &str) -> PageMeta {
        let turns = ["## First answer", "Second *answer*", "", "Third answer"]
            .iter()
            .map(|response| crate::codex::Turn {
                prompt: "question".into(),
                response: (*response).into(),
                at: None,
            })
            .collect::<Vec<_>>();
        let paths = Paths {
            cache: Some(cache.to_path_buf()),
            ..Paths::default()
        };
        write_page(
            &turns,
            spec,
            PageSession {
                agent: "claude",
                session_id: Some(format!("session-{spec}")),
                ..PageSession::default()
            },
            &[],
            &paths,
        )
        .unwrap();
        let meta_path = std::fs::read_dir(cache.join("limpid"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.to_string_lossy().ends_with(".meta.json")
                    && std::fs::read_to_string(path)
                        .unwrap()
                        .contains(&format!("session-{spec}"))
            })
            .unwrap();
        serde_json::from_slice(&std::fs::read(meta_path).unwrap()).unwrap()
    }

    #[test]
    fn should_round_trip_ordinal_and_excerpt_when_writing_a_single_turn_page() {
        let cache =
            std::env::temp_dir().join(format!("limpid-meta-ordinal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let meta = written_meta(&cache, "1");
        assert_eq!(meta.turn_spec, "1");
        assert_eq!(meta.turn_ordinal, Some(2));
        assert_eq!(meta.turn_ordinals, None);
        assert_eq!(meta.turn_excerpt.as_deref(), Some("Second answer"));
        assert_eq!(meta.turn_at, None);
        let again: PageMeta = serde_json::from_slice(&serde_json::to_vec(&meta).unwrap()).unwrap();
        assert_eq!(again.turn_ordinal, Some(2));
        assert_eq!(again.turn_excerpt, meta.turn_excerpt);
        let text = serde_json::to_string(&meta).unwrap();
        assert!(!text.contains("turn_at"), "unknown time is omitted: {text}");
        assert!(!text.contains("turn_ordinals"), "{text}");
        std::fs::remove_dir_all(&cache).unwrap();
    }

    fn timed_meta(cache: &Path, spec: &str) -> PageMeta {
        let turns = [
            ("one", Some("2026-11-28T10:00:00.000Z")),
            ("", Some("2026-11-28T10:30:00.000Z")),
            ("two", None),
            ("three", Some("2026-11-28T12:00:00.000Z")),
        ]
        .iter()
        .map(|(response, at)| Turn {
            prompt: "q".into(),
            response: (*response).into(),
            at: at.map(str::to_owned),
        })
        .collect::<Vec<_>>();
        let paths = Paths {
            cache: Some(cache.to_path_buf()),
            ..Paths::default()
        };
        let page = write_page(
            &turns,
            spec,
            PageSession {
                agent: "claude",
                session_id: Some("timed".into()),
                ..PageSession::default()
            },
            &[],
            &paths,
        )
        .unwrap();
        serde_json::from_slice(&std::fs::read(page.with_extension("meta.json")).unwrap()).unwrap()
    }

    #[test]
    fn should_record_the_chosen_turn_time_when_the_turn_has_one() {
        let cache = std::env::temp_dir().join(format!("limpid-meta-at-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        assert_eq!(
            timed_meta(&cache, "2").turn_at.as_deref(),
            Some("2026-11-28T10:00:00.000Z"),
            "the empty response is skipped when counting back"
        );
        assert_eq!(timed_meta(&cache, "1").turn_at, None);
        assert_eq!(
            timed_meta(&cache, "0..=2").turn_at.as_deref(),
            Some("2026-11-28T12:00:00.000Z"),
            "a range records its newest response's time"
        );
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn should_write_turn_ordinals_when_writing_a_range_page() {
        let cache = std::env::temp_dir().join(format!("limpid-meta-range-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let meta = written_meta(&cache, "0..=1");
        assert_eq!(meta.turn_ordinal, None);
        assert_eq!(meta.turn_ordinals, Some(vec![2, 3]));
        assert_eq!(meta.turn_excerpt.as_deref(), Some("Third answer"));
        std::fs::remove_dir_all(&cache).unwrap();
    }
}
