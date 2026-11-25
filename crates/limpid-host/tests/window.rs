//! Behavioral window tests. Each test opens a real window briefly and is
//! skipped when no display is available.
//!
//! The host derives both its Wayland connection and its handoff socket from
//! `XDG_RUNTIME_DIR`, so each test uses a private runtime directory and links
//! the real Wayland socket into it.

#![cfg(unix)]

use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/hello");
const SETTLE: Duration = Duration::from_secs(4);

fn display_available() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some()
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "limpid-window-{}-{name}-{:?}",
        std::process::id(),
        thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn link_wayland(runtime: &Path) {
    if let (Some(display), Some(real)) = (
        std::env::var_os("WAYLAND_DISPLAY"),
        std::env::var_os(limpid_platform::dirs::RUNTIME_DIR),
    ) {
        let target = Path::new(&real).join(&display);
        let link = runtime.join(&display);
        if target.exists() && !link.exists() {
            let _ = std::os::unix::fs::symlink(&target, &link);
        }
    }
}

struct Host {
    child: Child,
    stdout: thread::JoinHandle<Vec<u8>>,
    socket: PathBuf,
    runtime: PathBuf,
}

impl Host {
    fn start(runtime: &Path, scheme: &str) -> Host {
        link_wayland(runtime);
        let mut child = Command::new(env!("CARGO_BIN_EXE_limpid-host"))
            .arg(scheme)
            .env(limpid_platform::dirs::RUNTIME_DIR, runtime)
            // Keeps test windows on a hidden workspace under a compositor
            // rule that matches this class (see bench/NOTES.md).
            .env("LIMPID_WINDOW_CLASS", "limpid-test")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // WebKit writes console.log to stdout. Drain it while the host runs,
        // so a chatty page cannot fill the pipe and block the window.
        let mut pipe = child.stdout.take().unwrap();
        let stdout = thread::spawn(move || {
            let mut bytes = Vec::new();
            pipe.read_to_end(&mut bytes).unwrap();
            bytes
        });
        let socket = runtime.join(format!("limpid-{}.sock", scheme.trim_start_matches("--")));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !socket.exists() {
            assert!(Instant::now() < deadline, "host did not open its socket");
            thread::sleep(Duration::from_millis(20));
        }
        Host {
            child,
            stdout,
            socket,
            runtime: runtime.to_path_buf(),
        }
    }

    fn open(&self, page: &Path, theme: &str) {
        self.send(&serde_json::json!({"path": page, "theme": theme}).to_string());
    }

    fn open_watched(&self, page: &Path, theme: &str, source: &Path, source_hash: &str) {
        self.send(
            &serde_json::json!({
                "path": page,
                "theme": theme,
                "source": source,
                "source_hash": source_hash,
            })
            .to_string(),
        );
    }

    fn send(&self, payload: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(mut stream) = UnixStream::connect(&self.socket) {
                stream.write_all(payload.as_bytes()).unwrap();
                stream.write_all(b"\n").unwrap();
                return;
            }
            assert!(Instant::now() < deadline, "could not connect to the host");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn stop(self) -> String {
        let _ = Command::new("kill")
            .arg("-INT")
            .arg(self.child.id().to_string())
            .status();
        let output = self.child.wait_with_output().unwrap();
        let stdout = self.stdout.join().unwrap();
        let _ = fs::remove_dir_all(&self.runtime);
        format!(
            "{}\n{}",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }
}

fn web_processes(root: u32) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for entry in fs::read_dir("/proc").unwrap().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(rest) = stat.rsplit(')').next() else {
            continue;
        };
        let Some(ppid) = rest
            .split_whitespace()
            .nth(1)
            .and_then(|value| value.parse().ok())
        else {
            continue;
        };
        children.entry(ppid).or_default().push(pid);
    }
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(pid) = stack.pop() {
        for &child in children.get(&pid).into_iter().flatten() {
            stack.push(child);
            let comm = fs::read_to_string(format!("/proc/{child}/comm")).unwrap_or_default();
            if comm.trim().starts_with("WebKitWebProces") {
                found.push(child);
            }
        }
    }
    found
}

#[test]
fn local_file_supports_fetch_modules_and_color_scheme() {
    if !display_available() {
        return;
    }
    let page = Path::new(FIXTURE).join("hello.html");
    for (scheme, expected) in [("--light", "light"), ("--dark", "dark")] {
        let runtime = temp_dir(&format!("fetch-{expected}"));
        let host = Host::start(&runtime, scheme);
        host.open(&page, scheme.trim_start_matches("--"));
        thread::sleep(SETTLE);
        let stderr = host.stop();
        assert!(
            stderr.contains(&format!("LIMPID_TEST scheme={expected}")),
            "{scheme}: {stderr}"
        );
        assert!(
            stderr.contains("LIMPID_TEST fetch=ok 42"),
            "{scheme}: {stderr}"
        );
        assert!(
            stderr.contains("LIMPID_TEST module=ok"),
            "{scheme}: {stderr}"
        );
        assert!(stderr.contains("LIMPID_TEST done"), "{scheme}: {stderr}");
    }
}

#[test]
fn second_handoff_shares_one_web_process() {
    if !display_available() {
        return;
    }
    let runtime = temp_dir("shared");
    let first = runtime.join("first.html");
    let second = runtime.join("second.html");
    fs::write(
        &first,
        "<title>First</title><script>console.log('LIMPID_TEST first')</script>",
    )
    .unwrap();
    fs::write(
        &second,
        "<title>Second</title><script>console.log('LIMPID_TEST second')</script>",
    )
    .unwrap();
    let host = Host::start(&runtime, "--light");
    host.open(&first, "light");
    thread::sleep(SETTLE);
    host.open(&second, "light");
    thread::sleep(SETTLE);
    let web = web_processes(host.pid());
    let stderr = host.stop();
    assert_eq!(web.len(), 1, "both windows should share one web process");
    assert!(stderr.contains("LIMPID_TEST first"), "{stderr}");
    assert!(stderr.contains("LIMPID_TEST second"), "{stderr}");
}

#[test]
fn comment_markdown_renders_in_the_client() {
    if !display_available() {
        return;
    }
    let runtime = temp_dir("comment-md");
    let source = "## Questions\n\n1. Pick?\n\n<!-- limpid reply q1\n- yes\n- no\n-->\n\n<!-- limpid comment\n**bold** _it_ `code` [link](https://example.com) [bad](javascript:alert(1)) &lt;tag&gt;\n- one\n- two\n-->\n";
    let headings = ["Questions".to_owned()];
    let rendered = limpid_core::render::render_with_questions(
        source,
        limpid_core::render::RenderMode::File,
        &headings,
    );
    let mut html = limpid_core::render::page(&rendered);
    html.push_str(
        "<script>console.log('LIMPID_TEST comment=' + document.querySelector('.limpid-comment .limpid-body').innerHTML);console.log('LIMPID_TEST reply=' + document.querySelector('.question-reply').innerHTML)</script>",
    );
    let page = runtime.join("comment.html");
    fs::write(&page, html).unwrap();

    let host = Host::start(&runtime, "--light");
    host.open(&page, "light");
    thread::sleep(SETTLE);
    let stderr = host.stop();
    assert!(stderr.contains("<strong>bold</strong>"), "{stderr}");
    assert!(stderr.contains("<em>it</em>"), "{stderr}");
    assert!(stderr.contains("<code>code</code>"), "{stderr}");
    assert!(
        stderr.contains("<a href=\"https://example.com\">link</a>"),
        "{stderr}"
    );
    assert!(stderr.contains("javascript:alert(1)"), "{stderr}");
    assert!(!stderr.contains("<a href=\"javascript"), "{stderr}");
    assert!(
        stderr.contains("<ul><li>one</li><li>two</li></ul>"),
        "{stderr}"
    );
    assert!(
        stderr.contains("<ul><li>yes</li><li>no</li></ul>"),
        "{stderr}"
    );
}

#[test]
fn contents_never_take_document_focus_in_rendered_and_injected_pages() {
    if !display_available() {
        return;
    }
    let runtime = temp_dir("toc-focus");
    let host = Host::start(&runtime, "--light");
    for source_backed in [false, true] {
        for compact in [false, true] {
            let case = format!("{source_backed}-{compact}");
            let page = runtime.join(format!("{case}.html"));
            let mut html = format!(
                r##"<!doctype html><meta charset="utf-8"><title>Contents focus</title>
<style>
body {{ margin: 0; }} article {{ padding: 12px; }}
.wide {{ display: {}; }} .compact {{ display: {}; }}
#first-text {{ margin-bottom: 900px; }}
</style>
<script id="limpid-sources" type="application/json">{{}}</script>
<article>
<nav class="wide"><h2 id="navigation-heading">Contents</h2><ul class="toc">
<li><a href="#first">First</a></li><li><a href="#second">Second</a></li>
</ul></nav>
<details class="toc-compact compact" open><summary>Contents</summary><ul class="toc">
<li><a href="#first">First</a></li><li><a href="#second">Second</a></li>
</ul></details>
<div role="navigation"><p>Other navigation</p></div>
<ul class="toc"><li><a href="#first">Standalone contents</a></li></ul>
<aside class="rail"><p>Rail item</p></aside>
<p hidden>Hidden content</p>
<details><summary>Collapsed extra</summary><p>Hidden details content</p></details>
<h1 id="first" data-src="0-1">First</h1>
<p id="first-text" data-src="2-3">First paragraph</p>
<h2 id="second" data-src="4-5">Second</h2>
<p id="last" data-src="6-7">Last paragraph</p>
</article>"##,
                if compact { "none" } else { "block" },
                if compact { "block" } else { "none" },
            );
            html.push_str(
                r##"<script>
window.addEventListener('load', () => {
  // Other window tests can obscure this page and pause animation frames.
  // Restoring annotations initializes focus through the same client path.
  window.limpidRestoreComments({});
  const check = (ok, message) => { if (!ok) throw new Error(message); };
  const focus = () => document.querySelector('.limpid-focused')?.id;
  const key = value => document.dispatchEvent(new KeyboardEvent('keydown', {key: value, bubbles: true, cancelable: true}));
  const active = id => [...document.querySelectorAll('.toc a.active')].every(link => link.hash === '#' + id)
    && !!document.querySelector('.toc a.active');
  check(focus() === 'first', 'initial focus must be the document title, got ' + document.querySelector('.limpid-focused')?.outerHTML);
  check(active('first'), 'initial section');
  key('j'); check(focus() === 'first-text', 'first paragraph');
  key('j'); check(focus() === 'second', 'second heading');
  check(active('second'), 'keyboard section follows content focus');
  key('j'); check(focus() === 'last', 'last paragraph');
  key('k'); check(focus() === 'second', 'reverse traversal skips contents');
  key('g'); key('g'); check(focus() === 'first', 'gg skips all navigation');
  key('j'); key('j');
  window.scrollTo({top: 0, behavior: 'instant'});
  window.dispatchEvent(new WheelEvent('wheel'));
  check(active('first'), 'mouse section follows viewport');
  key('k');
  check(focus() === 'first-text' && active('first'), 'keyboard resumes content section');
  check(!document.querySelector('nav .limpid-focused,.toc .limpid-focused,.toc-compact .limpid-focused,.rail .limpid-focused,[role=navigation] .limpid-focused'), 'navigation is never block focused');
  console.log('LIMPID_TEST toc-focus=' + CASE + ':ok');
});
</script>"##
                    .replace("CASE", &format!("'{case}'"))
                    .as_str(),
            );
            fs::write(&page, html).unwrap();
            host.send(
                &serde_json::json!({"path": page, "theme": "light", "source_backed": source_backed})
                    .to_string(),
            );
            thread::sleep(SETTLE);
        }
    }
    let stderr = host.stop();
    for source_backed in [false, true] {
        for compact in [false, true] {
            assert!(
                stderr.contains(&format!(
                    "LIMPID_TEST toc-focus={source_backed}-{compact}:ok"
                )),
                "{stderr}"
            );
        }
    }
}

#[test]
fn watched_markdown_reloads_after_an_edit() {
    if !display_available() {
        return;
    }
    let runtime = temp_dir("watch");
    let source = runtime.join("notes.md");
    fs::write(&source, "# Title\n\nfirst version\n").unwrap();
    let headings = ["Questions".to_owned()];
    let html = limpid_core::render::page(&limpid_core::render::render_with_questions(
        &fs::read_to_string(&source).unwrap(),
        limpid_core::render::RenderMode::File,
        &headings,
    ));
    let page = runtime.join("watch.html");
    fs::write(
        &page,
        limpid_core::render::externalize_assets(
            &html,
            &runtime,
            &limpid_core::paths::Paths::default(),
        )
        .unwrap(),
    )
    .unwrap();
    let hash = limpid_core::replies::source_hash(&fs::read(&source).unwrap());

    let host = Host::start(&runtime, "--light");
    host.open_watched(&page, "light", &source, &hash);
    thread::sleep(SETTLE);
    assert!(fs::read_to_string(&page).unwrap().contains("first version"));

    fs::write(&source, "# Title\n\nsecond version\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut updated = false;
    while Instant::now() < deadline {
        if fs::read_to_string(&page)
            .unwrap()
            .contains("second version")
        {
            updated = true;
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    host.stop();
    assert!(updated, "watch did not reload the edited markdown");
}
