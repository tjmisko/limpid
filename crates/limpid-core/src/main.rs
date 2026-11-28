mod page_cmd;

use limpid_core::{AGENT_INSTRUCTIONS, paths::Paths, render};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    error::Error,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const KEEP_AGENT_PAGES: usize = 500;

fn main() {
    if let Err(error) = run() {
        eprintln!("limpid-core: {error}");
        std::process::exit(1);
    }
}

fn paths() -> Paths {
    Paths {
        home: limpid_platform::dirs::home(),
        config: limpid_platform::dirs::config(),
        cache: limpid_platform::dirs::cache(),
        data: limpid_platform::dirs::data(),
    }
}

fn load_settings(paths: &Paths) -> Result<limpid_core::settings::Settings, Box<dyn Error>> {
    match paths.config_dir() {
        Some(dir) => limpid_core::settings::Settings::load_from(&dir),
        None => Ok(Default::default()),
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let paths = paths();
    match args.first().and_then(|arg| arg.to_str()) {
        Some("instructions") if args.len() == 1 => println!("{AGENT_INSTRUCTIONS}"),
        Some("render") if args.len() == 2 => {
            let path = Path::new(&args[1]);
            let source = std::fs::read_to_string(path)?;
            let settings = load_settings(&paths)?;
            let rendered = render::render_with_paths(
                &source,
                render::RenderMode::File,
                &settings.questions.headings,
                &paths,
            );
            let html = render::page_with_paths(&rendered, "", &paths);
            let cache = cache_dir(&paths)?;
            std::fs::create_dir_all(&cache)?;
            let name = path
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("page");
            let destination = cache.join(format!("{name}-{}.html", std::process::id()));
            std::fs::write(
                &destination,
                render::externalize_assets(&html, &cache, &paths)?,
            )?;
            println!("{}", destination.display());
        }
        Some("send") if args.len() == 1 => send()?,
        Some("feedback") => feedback(&args[1..], &paths)?,
        Some("codex") => codex(&args[1..], &paths)?,
        Some("codex-hook") if args.len() == 1 => codex_hook()?,
        Some("claude") if args.len() <= 2 => stdin_agent(
            "claude",
            args.get(1).and_then(|arg| arg.to_str()).unwrap_or(""),
            &paths,
        )?,
        Some("pi") if args.len() <= 2 => stdin_agent(
            "pi",
            args.get(1).and_then(|arg| arg.to_str()).unwrap_or(""),
            &paths,
        )?,
        Some("transcript") => transcript(&args[1..], &paths)?,
        Some("grammars") => grammars(&args[1..], &paths)?,
        Some("math") => math(&args[1..], &paths)?,
        Some("page") => page_cmd::run(&args[1..], &paths)?,
        Some("unsent") => unsent(&args[1..], &paths)?,
        Some("clipboard") if args.len() == 2 && args[1] == "image" => clipboard_image()?,
        _ => {
            return Err(
                "usage: limpid-core render FILE.md | math FILE.md [--json] | claude [spec] | codex [spec] [--session ID] [--transcript PATH] | codex-hook | pi [spec] | transcript AGENT PATH|- [spec] [--feedback-sock PATH] | feedback [--json] [--session ID [--spec S]] [PAGE] | grammars list|sync | instructions | send | page blocks|save|edit-block|review|deliver|send|close|export PAGE [FILE] | unsent [--json] [--all] | clipboard image".into(),
            );
        }
    }
    Ok(())
}

// A clipboard image saved to a private file; prints its path.
const PASTE_IMAGE: &str = r#"
if [ -n "$WAYLAND_DISPLAY" ] && command -v wl-paste >/dev/null; then
  types=$(wl-paste --list-types) || exit 1; get() { wl-paste --no-newline --type "$1"; }
elif [ -n "$DISPLAY" ] && command -v xclip >/dev/null; then
  types=$(xclip -selection clipboard -o -t TARGETS) || exit 1; get() { xclip -selection clipboard -o -t "$1"; }
else exit 1; fi
for pair in image/png:png image/jpeg:jpg image/webp:webp image/gif:gif image/bmp:bmp image/tiff:tiff; do
  mime=${pair%%:*}
  printf '%s\n' "$types" | grep -qx "$mime" || continue
  dir=$(mktemp -d "${TMPDIR:-/tmp}/limpid-clipboard-XXXXXX") || exit 1
  file="$dir/screenshot.${pair##*:}"
  (umask 077; get "$mime" > "$file") && [ -s "$file" ] && { echo "$file"; exit 0; }
  rm -rf "$dir"; exit 1
done
exit 1"#;

fn clipboard_image() -> Result<(), Box<dyn Error>> {
    let output = limpid_platform::shell(PASTE_IMAGE).output()?;
    let path = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || path.trim().is_empty() {
        return Err("could not read clipboard image".into());
    }
    println!("{}", path.trim());
    Ok(())
}

fn math(args: &[std::ffi::OsString], paths: &Paths) -> Result<(), Box<dyn Error>> {
    let mut json = false;
    let mut file = None;
    for arg in args {
        match arg.to_str() {
            Some("--json") => json = true,
            Some(option) if option.starts_with("--") => {
                return Err(format!("unknown option: {option}").into());
            }
            _ if file.is_some() => return Err("only one file is allowed".into()),
            _ => file = Some(PathBuf::from(arg)),
        }
    }
    let file = file.ok_or("usage: limpid-core math FILE.md [--json]")?;
    let source = std::fs::read_to_string(&file)?;
    let settings = load_math_settings(paths)?;
    settings.validate()?;
    let formulas = limpid_core::math::collect(&source);
    let report = limpid_core::math::render_missing(paths, &formulas, &settings);
    if json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        println!(
            "{} formulas: {} rendered, {} cached, {} failed",
            formulas.len(),
            report.rendered,
            report.cached,
            report.failed.len()
        );
        for (hash, reason) in &report.failed {
            eprintln!("{hash}: {reason}");
        }
    }
    if report.failed.is_empty() {
        return Ok(());
    }
    std::process::exit(2);
}

fn load_math_settings(paths: &Paths) -> Result<limpid_core::math::MathSettings, Box<dyn Error>> {
    let dir = paths.config_dir().ok_or("a config directory is required")?;
    match std::fs::read_to_string(dir.join("config.toml")) {
        Ok(source) => Ok(limpid_core::math::MathSettings::from_config_source(
            &source,
        )?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(error) => Err(Box::new(error)),
    }
}

fn grammars(args: &[std::ffi::OsString], paths: &Paths) -> Result<(), Box<dyn Error>> {
    let data = paths.data_dir().ok_or("a data directory is required")?;
    let directory = limpid_core::grammars::grammar_dir(&data);
    match args.first().and_then(|arg| arg.to_str()) {
        Some("list") if args.len() == 1 => {
            print!("{}", limpid_core::grammars::list(&directory)?)
        }
        Some("sync") if args.len() == 1 => {
            let settings = load_settings(paths)?;
            limpid_core::grammars::sync(&settings.highlight.grammars, &directory)?;
        }
        Some("generate") if args.len() == 3 => {
            let source = std::fs::read_to_string(&args[1])?;
            let catalog = limpid_core::grammars::generate(&source)?;
            std::fs::write(&args[2], toml::to_string_pretty(&catalog)?)?;
        }
        _ => {
            return Err(
                "usage: limpid-core grammars list | sync | generate HELIX_LANGUAGES_TOML OUTPUT"
                    .into(),
            );
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct PageMeta {
    agent: String,
    session_id: Option<String>,
    turn_spec: String,
    source: Option<PathBuf>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    feedback_sock: Option<String>,
    /// Working directory and branch the session was in when the page was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    /// Position of the response from the start of the session, from 1, for a
    /// single-turn spec. Stable as later turns arrive, unlike `turn_spec`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn_ordinal: Option<usize>,
    /// Positions from the start of the session, ascending, for a range spec.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn_ordinals: Option<Vec<usize>>,
    /// First non-empty line of the (newest) response, Markdown removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn_excerpt: Option<String>,
    /// Timestamp of the response, when the transcript records one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn_at: Option<String>,
}

fn codex(args: &[std::ffi::OsString], paths: &Paths) -> Result<(), Box<dyn Error>> {
    let mut spec = None;
    let mut transcript = None;
    let mut thread = std::env::var("CODEX_THREAD_ID")
        .ok()
        .or_else(|| std::env::var("CODEX_SESSION_ID").ok())
        .filter(|id| !id.is_empty());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--session") => {
                thread = Some(
                    args.next()
                        .and_then(|v| v.to_str())
                        .filter(|v| !v.is_empty())
                        .ok_or("--session requires a session ID")?
                        .to_owned(),
                );
            }
            Some("--transcript") => {
                transcript = Some(PathBuf::from(
                    args.next().ok_or("--transcript requires a path")?,
                ))
            }
            Some(value) if !value.starts_with('-') && spec.is_none() => {
                spec = Some(value.to_owned())
            }
            _ => {
                return Err(
                    "usage: limpid-core codex [spec] [--session ID] [--transcript PATH]".into(),
                );
            }
        }
    }
    let spec = spec.as_deref().unwrap_or("0");
    let home = paths.home.as_ref().ok_or("HOME is required")?;
    let root = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"))
        .join("sessions");
    let source = match transcript {
        Some(path) => path,
        None => {
            limpid_core::codex::find_rollout(&root, thread.as_deref(), &std::env::current_dir()?)
                .ok_or("no Codex rollout found for this session or directory")?
        }
    };
    let input = std::fs::read_to_string(&source)?;
    let identity = input
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|record| record["type"] == "session_meta")
        .and_then(|record| {
            record
                .pointer("/payload/id")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .ok_or("Codex transcript has no session identity")?;
    if thread.as_ref().is_some_and(|id| id != &identity) {
        return Err("Codex transcript belongs to a different session".into());
    }
    let turns = limpid_core::codex::parse_rollout(&input);
    let cwd = limpid_core::page_meta::transcript_context(&source).0;
    write_agent_page(
        "codex",
        &turns.turns,
        turns.model.as_deref(),
        spec,
        Some(identity),
        Some(source),
        None,
        cwd,
        paths,
    )
}

/// A read request is handled locally, then blocked before model generation.
/// Errors also block: a failed reader must never turn /read into a model task.
fn codex_hook() -> Result<(), Box<dyn Error>> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let event: Value = serde_json::from_str(&input)?;
    if event["hook_event_name"] != "UserPromptSubmit" {
        return Ok(());
    }
    let prompt = event["prompt"].as_str().unwrap_or("").trim();
    let mut words = prompt.split_whitespace();
    if !matches!(
        words.next(),
        Some("/read" | "/limpid-read" | "$read" | "limpid-read")
    ) {
        return Ok(());
    }
    let result = (|| -> Result<String, Box<dyn Error>> {
        let spec = words.next().unwrap_or("0");
        if words.next().is_some() {
            return Err("usage: /read [0 | 0..2 | 1..=3 | 2.. | ..4]".into());
        }
        limpid_core::spec::parse(spec)?;
        let session = event["session_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Codex hook has no session ID")?;
        let source = event["transcript_path"]
            .as_str()
            .filter(|path| !path.is_empty())
            .ok_or("Codex hook has no transcript path; paginated history is not supported yet")?;
        let executable = std::env::current_exe()?;
        let mut render = Command::new(&executable);
        render.args(["codex", spec, "--session", session, "--transcript", source]);
        if let Some(cwd) = event["cwd"].as_str() {
            render.current_dir(cwd);
        }
        let output = render.output()?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr)
                .trim()
                .to_owned()
                .into());
        }
        let page = String::from_utf8(output.stdout)?.trim().to_owned();
        if page.is_empty() {
            return Err("limpid-core returned no page".into());
        }
        let sibling = executable.with_file_name("limpid");
        let viewer = if sibling.is_file() {
            sibling
        } else {
            PathBuf::from("limpid")
        };
        let opened = Command::new(viewer)
            .args(["--source-backed", &page])
            .output()?;
        if !opened.status.success() {
            return Err(format!(
                "could not open Limpid: {}",
                String::from_utf8_lossy(&opened.stderr).trim()
            )
            .into());
        }
        Ok(format!(
            "Opened Limpid: {page}. :wq sends feedback to this conversation."
        ))
    })();
    let reason = result.unwrap_or_else(|error| format!("Limpid: {error}"));
    println!(
        "{}",
        serde_json::json!({"decision": "block", "reason": reason})
    );
    Ok(())
}

fn stdin_agent(agent: &'static str, spec: &str, paths: &Paths) -> Result<(), Box<dyn Error>> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let value: Value = serde_json::from_str(&input)?;
    let model = value.get("model").and_then(Value::as_str);
    let session = value
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let source = value
        .get("source")
        .or_else(|| value.get("transcript_path"))
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let feedback_sock = value
        .get("feedback_sock")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let turns = match agent {
        "pi" => limpid_core::pi::parse_branch(
            value
                .get("branch")
                .and_then(Value::as_array)
                .ok_or("pi input requires a branch array")?,
        ),
        "claude" => {
            if let Some(response) = value.get("last_assistant_message").and_then(Value::as_str) {
                vec![limpid_core::codex::Turn {
                    prompt: String::new(),
                    response: response.to_owned(),
                }]
            } else {
                let messages = value
                    .get("messages")
                    .and_then(Value::as_array)
                    .ok_or("claude input requires a messages array or last_assistant_message")?;
                let messages = messages
                    .iter()
                    .filter_map(|message| {
                        let role = match message.get("role")?.as_str()? {
                            "user" => limpid_core::claude::Role::User,
                            "assistant" => limpid_core::claude::Role::Assistant,
                            _ => return None,
                        };
                        Some(limpid_core::claude::Message {
                            role,
                            text: message.get("text")?.as_str()?,
                        })
                    })
                    .collect::<Vec<_>>();
                limpid_core::claude::collect_turns(&messages)
            }
        }
        _ => return Err("unsupported agent".into()),
    };
    // The hook runs in the agent's working directory unless it says otherwise.
    let cwd = value
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|dir| dir.to_string_lossy().into_owned())
        });
    write_agent_page(
        agent,
        &turns,
        model,
        spec,
        session,
        source,
        feedback_sock,
        cwd,
        paths,
    )
}

/// Render from a transcript on disk, for readers outside the agent (herdr).
/// `-` reads it from stdin.
fn transcript(args: &[std::ffi::OsString], paths: &Paths) -> Result<(), Box<dyn Error>> {
    const USAGE: &str = "usage: limpid-core transcript pi|claude|codex|opencode PATH|- [spec] [--feedback-sock PATH]";
    let mut positional = Vec::new();
    let mut feedback_sock = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--feedback-sock" {
            feedback_sock = Some(
                args.next()
                    .and_then(|v| v.to_str())
                    .ok_or(USAGE)?
                    .to_owned(),
            );
        } else {
            positional.push(arg.to_str().ok_or(USAGE)?);
        }
    }
    let (agent, path, spec) = match positional[..] {
        [agent, path] => (agent, path, "0"),
        [agent, path, spec] => (agent, path, spec),
        _ => return Err(USAGE.into()),
    };
    limpid_core::spec::parse(spec)?;
    let (input, source) = if path == "-" {
        let mut input = String::new();
        std::io::stdin().read_to_string(&mut input)?;
        (input, None)
    } else {
        (std::fs::read_to_string(path)?, Some(PathBuf::from(path)))
    };
    let (agent, (turns, session, model)): (&'static str, _) = match agent {
        "pi" => ("pi", limpid_core::pi::parse_session(&input)),
        "claude" => ("claude", limpid_core::claude::parse_transcript(&input)),
        "opencode" => ("opencode", limpid_core::opencode::parse_export(&input)?),
        "codex" => {
            let parsed = limpid_core::codex::parse_rollout(&input);
            let session = input
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|record| record["type"] == "session_meta")
                .and_then(|record| record.pointer("/payload/id")?.as_str().map(str::to_owned));
            ("codex", (parsed.turns, session, parsed.model))
        }
        _ => return Err(USAGE.into()),
    };
    let cwd = source
        .as_deref()
        .and_then(|path| limpid_core::page_meta::transcript_context(path).0);
    write_agent_page(
        agent,
        &turns,
        model.as_deref(),
        spec,
        session,
        source,
        feedback_sock,
        cwd,
        paths,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_agent_page(
    agent: &'static str,
    turns: &[limpid_core::codex::Turn],
    model: Option<&str>,
    spec: &str,
    session_id: Option<String>,
    source: Option<PathBuf>,
    feedback_sock: Option<String>,
    cwd: Option<String>,
    paths: &Paths,
) -> Result<(), Box<dyn Error>> {
    let settings = load_settings(paths)?;
    let page = limpid_core::agent_page::build_with_paths(
        turns,
        spec,
        model,
        &settings.questions.headings,
        paths,
    )?;
    let cache = cache_dir(paths)?;
    std::fs::create_dir_all(&cache)?;
    let filename = page_filename(agent, session_id.as_deref(), spec, &page.content_hash);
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
    let identity = limpid_core::page_meta::response_identity(turns, spec);
    std::fs::write(
        meta_path,
        serde_json::to_vec_pretty(&PageMeta {
            agent: agent.to_owned(),
            session_id,
            turn_spec: spec.to_owned(),
            source,
            title: page.title.clone(),
            feedback_sock,
            branch: cwd
                .as_deref()
                .and_then(|cwd| limpid_core::page_meta::git_branch(Path::new(cwd))),
            cwd,
            turn_ordinal: identity.ordinal,
            turn_ordinals: Some(identity.ordinals).filter(|ordinals| !ordinals.is_empty()),
            turn_excerpt: identity.excerpt,
            turn_at: None,
        })?,
    )?;
    println!("{}", destination.display());
    prune_agent_pages(&cache, &destination)?;
    Ok(())
}

fn page_filename(agent: &str, session: Option<&str>, spec: &str, content_hash: &str) -> String {
    let joined = format!("{agent}\0{}\0{spec}\0{content_hash}", session.unwrap_or(""));
    let digest = blake3::hash(joined.as_bytes()).to_hex().to_string();
    format!("{agent}-{}.html", &digest[..16])
}

fn prune_agent_pages(cache: &Path, preserve: &Path) -> Result<(), Box<dyn Error>> {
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
fn agent_page_annotations(
    page: &Path,
) -> Result<limpid_core::replies::AgentReplies, Box<dyn Error>> {
    let mut merged = limpid_core::replies::read_annotations_file(page)?;
    let sidecar =
        limpid_core::replies::AgentReplies::load(&limpid_core::replies::sidecar_path(page))?;
    merged.replies.extend(sidecar.replies);
    merged.comments.extend(sidecar.comments);
    if limpid_core::replies::sidecar_path(page).exists() {
        merged.edits = sidecar.edits;
    }
    Ok(merged)
}

fn page_has_feedback(page: &Path) -> bool {
    match agent_page_annotations(page) {
        Ok(replies) => {
            !replies.replies.is_empty() || !replies.comments.is_empty() || !replies.edits.is_empty()
        }
        Err(_) => false,
    }
}

fn send() -> Result<(), Box<dyn Error>> {
    let mut message = String::new();
    std::io::stdin().read_to_string(&mut message)?;
    let message = message.trim_end_matches(['\r', '\n']);
    if message.is_empty() {
        return Err("reply message is empty".into());
    }
    if std::env::var("LIMPID_AGENT").as_deref() == Ok("codex") {
        let session = std::env::var("LIMPID_SESSION")
            .ok()
            .filter(|id| !id.is_empty())
            .ok_or("Codex feedback has no session ID")?;
        let output = Command::new("codex")
            .args([
                "queue",
                "--thread",
                &session,
                "--message",
                message,
                "--resume",
            ])
            .output()?;
        // queue can return success when resume fails. Keep that failure visible;
        // do not retry automatically because the message may already be queued.
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() || stderr.to_ascii_lowercase().contains("warning") {
            return Err(format!("Codex feedback delivery needs attention (do not resend without checking the queue): {}", stderr.trim()).into());
        }
        return Ok(());
    }
    let pane = std::env::var("LIMPID_PANE")
        .ok()
        .filter(|pane| !pane.is_empty());
    if let Some(pane) = pane {
        let mut command = Command::new("wezterm");
        command.args(["cli", "send-text", "--pane-id", &pane]);
        let mut child = command.stdin(Stdio::piped()).spawn()?;
        child
            .stdin
            .take()
            .ok_or("reply command has no stdin")?
            .write_all(message.as_bytes())?;
        if !child.wait()?.success() {
            return Err("reply command failed".into());
        }
        return Ok(());
    }
    limpid_platform::copy_to_clipboard(message).map_err(std::io::Error::other)?;
    Ok(())
}

#[derive(Debug, PartialEq)]
struct FeedbackArgs {
    json: bool,
    session: Option<String>,
    spec: Option<String>,
    page: Option<PathBuf>,
}

fn parse_feedback_args(args: &[std::ffi::OsString]) -> Result<FeedbackArgs, String> {
    let mut parsed = FeedbackArgs {
        json: false,
        session: None,
        spec: None,
        page: None,
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.to_str() {
            Some("--json") => parsed.json = true,
            Some("--session") => {
                let value = rest.next().ok_or("--session requires an id")?;
                parsed.session = Some(value.to_string_lossy().into_owned());
            }
            Some("--spec") => {
                let value = rest.next().ok_or("--spec requires a value")?;
                parsed.spec = Some(value.to_string_lossy().into_owned());
            }
            Some(value) if value.starts_with("--") => {
                return Err(format!("unknown option: {value}"));
            }
            _ => {
                if parsed.page.is_some() {
                    return Err("only one page is allowed".into());
                }
                parsed.page = Some(PathBuf::from(arg));
            }
        }
    }
    if parsed.session.is_none() && parsed.page.is_none() {
        return Err("feedback requires a page or --session".into());
    }
    if parsed.session.is_some() && parsed.page.is_some() {
        return Err("a page cannot be combined with --session".into());
    }
    Ok(parsed)
}

fn feedback(args: &[std::ffi::OsString], paths: &Paths) -> Result<(), Box<dyn Error>> {
    let parsed = parse_feedback_args(args)?;
    let page = if let Some(session) = &parsed.session {
        resolve_session_page(session, parsed.spec.as_deref(), paths)?
    } else {
        parsed.page.ok_or("feedback requires a page or --session")?
    };
    let is_agent_markdown = page.extension().and_then(|extension| extension.to_str()) == Some("md")
        && page.with_extension("meta.json").exists();
    let page = if is_agent_markdown {
        page.with_extension("html")
    } else {
        page
    };
    let (title, agent, context, replies) =
        if page.extension().and_then(|extension| extension.to_str()) == Some("md") {
            let title = page
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            (
                title,
                "file".to_owned(),
                "file".to_owned(),
                limpid_core::replies::read_file_feedback(&page, &page)?,
            )
        } else {
            let mut meta_path = page.clone();
            meta_path.set_extension("meta.json");
            let meta: PageMeta = serde_json::from_slice(&std::fs::read(&meta_path)?)?;
            let spec = if meta.turn_spec.is_empty() {
                "0".to_owned()
            } else {
                meta.turn_spec.clone()
            };
            let title = if meta.title.is_empty() {
                page.file_stem()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                meta.title.clone()
            };
            let context = if meta.agent == "file" {
                "file".to_owned()
            } else {
                format!("turn {spec}")
            };
            (
                title,
                meta.agent.clone(),
                context,
                agent_page_annotations(&page)?,
            )
        };
    if parsed.json {
        println!("{}", serde_json::to_string(&replies)?);
    } else if !replies.has_feedback() {
        println!("No feedback for {}.", page.display());
    } else {
        println!(
            "{}",
            limpid_core::replies::compose_message(&title, &agent, &context, &replies)
        );
    }
    Ok(())
}

fn page_for_meta(meta: &Path) -> PathBuf {
    let name = meta
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = name.strip_suffix(".meta.json").unwrap_or(&name);
    meta.with_file_name(format!("{stem}.html"))
}

fn resolve_session_page(
    session: &str,
    spec: Option<&str>,
    paths: &Paths,
) -> Result<PathBuf, Box<dyn Error>> {
    let cache = cache_dir(paths)?;
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(&cache)?.flatten() {
        let meta_path = entry.path();
        let Some(name) = meta_path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.ends_with(".meta.json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&meta_path) else {
            continue;
        };
        let Ok(meta) = serde_json::from_slice::<PageMeta>(&bytes) else {
            continue;
        };
        if meta.session_id.as_deref() != Some(session) {
            continue;
        }
        if let Some(spec) = spec
            && meta.turn_spec != spec
        {
            continue;
        }
        let modified = std::fs::metadata(&meta_path)
            .and_then(|meta| meta.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
            newest = Some((modified, page_for_meta(&meta_path)));
        }
    }
    newest
        .map(|(_, page)| page)
        .ok_or_else(|| format!("no page found for session {session}").into())
}

/// `limpid-core unsent [--json] [--all]`: every agent page whose saved
/// feedback is not what was last delivered, newest feedback first. Without
/// `--all`, feedback saved before delivery recording started is left out
/// unless a delivery of it was attempted.
fn unsent(args: &[std::ffi::OsString], paths: &Paths) -> Result<(), Box<dyn Error>> {
    let (mut json, mut all) = (false, false);
    for arg in args {
        match arg.to_str() {
            Some("--json") => json = true,
            Some("--all") => all = true,
            _ => return Err("usage: limpid-core unsent [--json] [--all]".into()),
        }
    }
    let since = if all {
        None
    } else {
        match limpid_core::delivery_log::recording_since(paths) {
            Ok(since) => Some(since),
            Err(error) => {
                eprintln!("limpid-core: listing every page: {error}");
                None
            }
        }
    };
    let cache = cache_dir(paths)?;
    let pages = match limpid_core::delivery_log::unsent_pages(&cache, since) {
        Ok(pages) => pages,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(format!("{}: {error}", cache.display()).into()),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&pages)?);
        return Ok(());
    }
    if pages.is_empty() {
        println!("No unsent feedback.");
        return Ok(());
    }
    for page in pages {
        println!(
            "{}  {}  (session {})",
            page.feedback_at.as_deref().unwrap_or("unknown time"),
            page.title,
            page.session_id.as_deref().unwrap_or("none")
        );
        if let Some(error) = page.last_delivery.and_then(|last| last.error) {
            println!("    last error: {error}");
        }
        println!("    {}", page.page.display());
    }
    Ok(())
}

fn cache_dir(paths: &Paths) -> Result<PathBuf, Box<dyn Error>> {
    paths
        .cache_dir()
        .ok_or_else(|| "a cache directory is required".into())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        prune_agent_pages(&cache, &newest).unwrap();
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
        prune_agent_pages(&cache, &newest).unwrap();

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
    fn should_read_view_saved_replies_when_the_page_has_a_sidecar() {
        let cache = std::env::temp_dir().join(format!("limpid-side-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        std::fs::create_dir_all(&cache).unwrap();
        let page =
            write_agent_page_set(&cache, "claude-abc", Some(r#"{"replies":{"q1":"SQLite"}}"#));
        let from_html = agent_page_annotations(&page).unwrap();
        assert_eq!(
            from_html.replies.get("q1").map(String::as_str),
            Some("SQLite")
        );
        assert!(page_has_feedback(&page));
        let args = vec![page.with_extension("md").into_os_string(), "--json".into()];
        feedback(&args, &Paths::default()).unwrap();
        let args = vec![page.clone().into_os_string(), "--json".into()];
        feedback(&args, &Paths::default()).unwrap();
        std::fs::remove_dir_all(&cache).unwrap();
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
        let merged = agent_page_annotations(&page).unwrap();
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
        prune_agent_pages(&cache, &newest).unwrap();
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
        prune_agent_pages(&cache, &fresh).unwrap();
        assert!(fresh.exists());
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn feedback_arguments_are_parsed_and_validated() {
        use std::ffi::OsString;
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            parse_feedback_args(&args(&["a.html"])).unwrap(),
            FeedbackArgs {
                json: false,
                session: None,
                spec: None,
                page: Some(PathBuf::from("a.html")),
            }
        );
        assert_eq!(
            parse_feedback_args(&args(&["--json", "--session", "s", "--spec", "0"])).unwrap(),
            FeedbackArgs {
                json: true,
                session: Some("s".into()),
                spec: Some("0".into()),
                page: None,
            }
        );
        for bad in [
            vec![],
            vec!["--session", "s", "b.html"],
            vec!["a.html", "b.html"],
            vec!["--session"],
            vec!["--nope"],
        ] {
            assert!(parse_feedback_args(&args(&bad)).is_err(), "{bad:?}");
        }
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
            .map(|response| limpid_core::codex::Turn {
                prompt: "question".into(),
                response: (*response).into(),
            })
            .collect::<Vec<_>>();
        let paths = Paths {
            cache: Some(cache.to_path_buf()),
            ..Paths::default()
        };
        write_agent_page(
            "claude",
            &turns,
            None,
            spec,
            Some(format!("session-{spec}")),
            None,
            None,
            None,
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
