#![cfg(unix)]

use limpid_core::transport::{Handoff, Scheme, socket_path, view_socket_path};
use std::{
    fs,
    io::{Read, Write},
    os::unix::net::UnixListener,
    path::Path,
    process::{Command, Stdio},
    thread::JoinHandle,
    time::{Duration, Instant},
};

fn receive_handoff(runtime: &Path, scheme: Scheme) -> JoinHandle<Option<Handoff>> {
    listen_on(socket_path(runtime, scheme))
}

fn receive_view_handoff(runtime: &Path, scheme: Scheme) -> JoinHandle<Option<Handoff>> {
    listen_on(view_socket_path(runtime, scheme))
}

fn listen_on(socket: std::path::PathBuf) -> JoinHandle<Option<Handoff>> {
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    // An accepted socket inherits non-blocking mode on macOS, which                    // also refuses a timeout once the client has closed.                    let _ = stream.set_nonblocking(false);                    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                    let mut bytes = Vec::new();
                    stream.read_to_end(&mut bytes).unwrap();
                    if !bytes.is_empty() {
                        return Some(serde_json::from_slice::<Handoff>(&bytes).unwrap());
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("socket accept failed: {error}"),
            }
        }
        None
    })
}

#[test]
fn markdown_open_hands_the_file_to_the_view() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!(
            "limpid-front-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
    fs::create_dir_all(&directory).unwrap();
    let source = directory.join("notes.md");
    fs::write(
        &source,
        "# Notes\n\n## Questions\n\n1. Which?\n   - SQLite\n",
    )
    .unwrap();
    let receiver = receive_view_handoff(&directory, Scheme::Light);

    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--light")
        .arg(&source)
        .env(limpid_platform::dirs::RUNTIME_DIR, &directory)
        .env(limpid_platform::dirs::CACHE_HOME, &directory)
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .env("WEZTERM_PANE", "4242")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let request = receiver.join().unwrap().expect("no handoff received");
    assert_eq!(request.theme, Scheme::Light);
    assert_eq!(request.pane.as_deref(), Some("4242"));
    assert_eq!(request.source, Some(source.canonicalize().unwrap()));
    assert!(request.source_hash.is_some());
    assert!(request.source_backed);
    assert_eq!(request.path, source.canonicalize().unwrap());
    assert_eq!(
        request.source_hash.as_deref(),
        Some(limpid_core::replies::source_hash(&fs::read(&source).unwrap()).as_str())
    );

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_hand_the_first_file_and_the_whole_argument_list_when_given_several() {
    let directory = std::env::temp_dir().join(format!(
        "limpid-args-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let names = ["a.md", "b.md", "c.md"];
    for name in names {
        fs::write(directory.join(name), format!("# {name}\n")).unwrap();
    }
    let receiver = receive_view_handoff(&directory, Scheme::Dark);
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args(names.map(|name| directory.join(name)))
        .env(limpid_platform::dirs::RUNTIME_DIR, &directory)
        .env(limpid_platform::dirs::CACHE_HOME, &directory)
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let request = receiver.join().unwrap().expect("no handoff received");
    let canonical = |name: &str| directory.join(name).canonicalize().unwrap();
    assert_eq!(request.path, canonical("a.md"), "the first opens");
    assert_eq!(request.args, names.map(canonical).to_vec());
    fs::remove_dir_all(directory).unwrap();
}

/// Run `limpid` in `cwd` with `args` against a fake viewer socket in
/// `runtime`, and return the one frame the launcher sent it.
fn pick_frame(runtime: &Path, cwd: &Path, args: &[&str]) -> String {
    let listener = UnixListener::bind(view_socket_path(runtime, Scheme::Dark)).unwrap();
    let frame = std::thread::spawn(move || {
        // The launcher first connects only to see that the viewer is up.
        loop {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = String::new();
            stream.read_to_string(&mut bytes).unwrap();
            if !bytes.is_empty() {
                return bytes;
            }
        }
    });
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args(args)
        .current_dir(cwd)
        .env(limpid_platform::dirs::RUNTIME_DIR, runtime)
        .env(limpid_platform::dirs::CACHE_HOME, runtime)
        .env(limpid_platform::dirs::CONFIG_HOME, runtime)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    frame.join().unwrap()
}

fn scratch_dir(name: &str) -> std::path::PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "limpid-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    directory.canonicalize().unwrap()
}

#[test]
fn should_ask_the_view_for_a_picker_window_in_the_callers_directory_when_given_no_target() {
    let directory = scratch_dir("pick");
    let frame = pick_frame(&directory, &directory, &[]);
    let value: serde_json::Value = serde_json::from_str(frame.trim()).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"pick": true, "dir": directory}),
        "no picker process, no second window: one frame to the viewer"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_ask_for_a_picker_over_that_directory_only_when_given_a_directory() {
    let directory = scratch_dir("pick-dir");
    let plans = directory.join("2026-11-25 - Sprint Master Plan");
    fs::create_dir_all(&plans).unwrap();
    let frame = pick_frame(&directory, &plans, &["."]);
    let value: serde_json::Value = serde_json::from_str(frame.trim()).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"pick": true, "dir": plans, "dir_only": true})
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_resolve_a_relative_directory_against_the_callers_directory() {
    let directory = scratch_dir("pick-relative");
    fs::create_dir_all(directory.join("notes/sub")).unwrap();
    let frame = pick_frame(&directory, &directory.join("notes"), &["sub/"]);
    let value: serde_json::Value = serde_json::from_str(frame.trim()).unwrap();
    assert_eq!(value["dir"], serde_json::json!(directory.join("notes/sub")));
    assert_eq!(value["dir_only"], serde_json::json!(true));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_send_the_callers_directory_with_a_file_it_opens() {
    let directory = scratch_dir("open-cwd");
    fs::write(directory.join("a.md"), "# A\n").unwrap();
    let frame = pick_frame(&directory, &directory, &["a.md"]);
    let handoff: Handoff = serde_json::from_str(frame.trim()).unwrap();
    assert_eq!(handoff.cwd.as_deref(), Some(directory.as_path()));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_refuse_a_directory_among_several_targets() {
    let directory = scratch_dir("dir-among");
    fs::write(directory.join("a.md"), "# A\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args([".", "a.md"])
        .current_dir(&directory)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("directory"), "{stderr}");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_refuse_a_directory_with_out() {
    let directory = scratch_dir("dir-out");
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args(["--out", "/dev/null", "."])
        .current_dir(&directory)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("directory"), "{stderr}");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_refuse_several_targets_with_out() {
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args(["--out", "/dev/null", "a.md", "b.md"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--out takes one target"), "{stderr}");
}

#[test]
fn markdown_open_with_the_host_forced_renders_html_and_uses_the_host_socket() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!(
            "limpid-forced-host-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
    fs::create_dir_all(&directory).unwrap();
    let source = directory.join("notes.md");
    fs::write(
        &source,
        "# Notes\n\n## Questions\n\n1. Which?\n   - SQLite\n",
    )
    .unwrap();
    let receiver = receive_handoff(&directory, Scheme::Dark);
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args(["--viewer", "host"])
        .arg(&source)
        .env(limpid_platform::dirs::RUNTIME_DIR, &directory)
        .env(limpid_platform::dirs::CACHE_HOME, &directory)
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let request = receiver.join().unwrap().expect("no handoff received");
    assert!(request.path.starts_with(&directory));
    assert!(
        fs::read_to_string(&request.path)
            .unwrap()
            .contains("class=\"question-field\"")
    );
    assert_eq!(request.source, Some(source.canonicalize().unwrap()));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn agent_page_with_a_markdown_sidecar_opens_the_sidecar_in_the_view() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!(
            "limpid-agent-route-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
    fs::create_dir_all(&directory).unwrap();
    let page = directory.join("claude-abc.html");
    fs::write(&page, "<!doctype html><p>page</p>").unwrap();
    fs::write(directory.join("claude-abc.md"), "# Answer\n").unwrap();
    fs::write(directory.join("claude-abc.meta.json"), "{}").unwrap();
    let receiver = receive_view_handoff(&directory, Scheme::Dark);
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--source-backed")
        .arg(&page)
        .env(limpid_platform::dirs::RUNTIME_DIR, &directory)
        .env(limpid_platform::dirs::CACHE_HOME, &directory)
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let request = receiver.join().unwrap().expect("no handoff received");
    assert_eq!(
        request.path,
        directory.join("claude-abc.md").canonicalize().unwrap()
    );
    assert_eq!(request.source, None, "replies go to the page's sidecar");
    assert!(request.source_backed);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn standard_input_opens_as_cached_markdown_in_the_view() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!(
            "limpid-stdin-route-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
    fs::create_dir_all(&directory).unwrap();
    let receiver = receive_view_handoff(&directory, Scheme::Dark);
    let mut child = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("-")
        .env(limpid_platform::dirs::RUNTIME_DIR, &directory)
        .env(limpid_platform::dirs::CACHE_HOME, &directory)
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"# From a pipe\n")
        .unwrap();
    assert!(child.wait().unwrap().success());
    let request = receiver.join().unwrap().expect("no handoff received");
    assert_eq!(request.path.extension().unwrap(), "md");
    assert_eq!(
        fs::read_to_string(&request.path).unwrap(),
        "# From a pipe\n"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn unknown_viewer_names_are_rejected() {
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args(["--viewer", "gtk", "x.md"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown viewer"));
}

#[test]
fn forcing_the_view_on_plain_html_fails_before_starting_anything() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!("limpid-view-html-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let page = directory.join("page.html");
    fs::write(&page, "<p>x</p>").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args(["--viewer", "view"])
        .arg(&page)
        .env(limpid_platform::dirs::RUNTIME_DIR, &directory)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no Markdown"));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn html_source_backed_is_explicit() {
    for (suffix, flag, expected) in [("default", false, false), ("flagged", true, true)] {
        let directory = std::path::Path::new("/tmp")
            .canonicalize()
            .unwrap()
            .join(format!(
                "limpid-html-{suffix}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
        fs::create_dir_all(&directory).unwrap();
        let page = directory.join("page.html");
        fs::write(
            &page,
            "<!doctype html><html><body><p>Text</p></body></html>",
        )
        .unwrap();
        let receiver = receive_handoff(&directory, Scheme::Dark);
        let mut command = Command::new(env!("CARGO_BIN_EXE_limpid"));
        if flag {
            command.arg("--source-backed");
        }
        let output = command
            .arg("--dark")
            .arg(&page)
            .env(limpid_platform::dirs::RUNTIME_DIR, &directory)
            .env(limpid_platform::dirs::CACHE_HOME, &directory)
            .env(limpid_platform::dirs::CONFIG_HOME, &directory)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let request = receiver.join().unwrap().expect("no handoff received");
        assert_eq!(request.source_backed, expected);
        fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn export_writes_self_contained_page_without_a_display() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!(
            "limpid-export-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
    fs::create_dir_all(&directory).unwrap();
    let source = directory.join("notes.md");
    let output_path = directory.join("export.html");
    fs::write(&source, "# Exported page\n\nSome text.\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--out")
        .arg(&output_path)
        .arg(&source)
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(&output_path).unwrap();
    assert!(html.contains("Exported page"));
    assert!(html.contains("<style>"));
    assert!(html.contains("<script>"));
    assert!(!html.contains("href=\"assets/"));

    let existing = directory.join("existing.html");
    let copied = directory.join("copied.html");
    fs::write(&existing, "<!doctype html><title>Existing</title>").unwrap();
    let copy = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--out")
        .arg(&copied)
        .arg(&existing)
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .output()
        .unwrap();
    assert!(copy.status.success());
    assert_eq!(fs::read(&copied).unwrap(), fs::read(&existing).unwrap());

    let piped = directory.join("piped.html");
    let mut child = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--out")
        .arg(&piped)
        .arg("-")
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"# Piped page\n")
        .unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    assert!(fs::read_to_string(&piped).unwrap().contains("Piped page"));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn missing_markdown_fails_fast() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!("limpid-missing-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--out")
        .arg(directory.join("out.html"))
        .arg(directory.join("nope.md"))
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .env(limpid_platform::dirs::CACHE_HOME, &directory)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.to_lowercase().contains("no such file"), "{stderr}");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn missing_export_target_and_help_report_usage() {
    let missing = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--out")
        .arg("out.html")
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("usage"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );
    let help = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage: limpid"));
}

fn display_available() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some()
}

/// `limpid-view` is built by the same workspace build; it sits beside
/// `limpid`, which is where the command looks for it.
fn sibling_view() -> Option<std::path::PathBuf> {
    let view = Path::new(env!("CARGO_BIN_EXE_limpid")).with_file_name("limpid-view");
    view.exists().then_some(view)
}

/// Asks a test view to exit when dropped, so a failed assertion does not
/// leave a window and a process behind. Harmless once the socket is gone.
struct CloseViewOnDrop(std::path::PathBuf);

impl Drop for CloseViewOnDrop {
    fn drop(&mut self) {
        if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(&self.0) {
            let _ = stream.write_all(b"{\"close\":true}\n");
        }
    }
}

#[test]
fn opening_markdown_starts_the_view_and_its_socket_when_a_display_exists() {
    if !display_available() || sibling_view().is_none() {
        return;
    }
    let runtime = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!("limpid-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&runtime);
    fs::create_dir_all(&runtime).unwrap();
    if let (Some(display), Some(real)) = (
        std::env::var_os("WAYLAND_DISPLAY"),
        std::env::var_os(limpid_platform::dirs::RUNTIME_DIR),
    ) {
        let _ = std::os::unix::fs::symlink(Path::new(&real).join(&display), runtime.join(display));
    }
    let source = runtime.join("small.md");
    fs::write(&source, "# Small\n\nA paragraph.\n").unwrap();
    let _guard = CloseViewOnDrop(view_socket_path(&runtime, Scheme::Dark));
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg(&source)
        .env(limpid_platform::dirs::RUNTIME_DIR, &runtime)
        .env(limpid_platform::dirs::CACHE_HOME, &runtime)
        .env(limpid_platform::dirs::CONFIG_HOME, &runtime)
        .env(limpid_platform::dirs::DATA_HOME, &runtime)
        .env("LIMPID_WINDOW_CLASS", "limpid-test")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let socket = view_socket_path(&runtime, Scheme::Dark);
    assert!(socket.exists(), "the view should be listening");
    assert!(
        !socket_path(&runtime, Scheme::Dark).exists(),
        "the host must not have been started"
    );
    // Test-only close request: accepted because the class is set.
    let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    stream.write_all(b"{\"close\":true}\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while socket.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !socket.exists(),
        "the view should exit and remove its socket"
    );
    let _ = fs::remove_dir_all(runtime);
}

#[test]
fn should_print_help_when_the_environment_viewer_is_bogus() {
    let help = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--help")
        .env("LIMPID_VIEWER", "bogus")
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage: limpid"));
}

#[test]
fn should_export_when_the_environment_viewer_is_bogus() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!("limpid-bogus-out-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let source = directory.join("a.md");
    let out = directory.join("a.html");
    fs::write(&source, "# Title\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--out")
        .arg(&out)
        .arg(&source)
        .env("LIMPID_VIEWER", "bogus")
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(fs::read_to_string(&out).unwrap().contains("Title"));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_reject_a_bogus_environment_viewer_when_a_viewer_is_needed() {
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("x.md")
        .env("LIMPID_VIEWER", "bogus")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("LIMPID_VIEWER"), "{stderr}");
}

#[test]
fn should_let_the_viewer_flag_win_when_the_environment_viewer_is_bogus() {
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args(["--viewer", "view", "/nonexistent/x.md"])
        .env("LIMPID_VIEWER", "bogus")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("LIMPID_VIEWER"), "{stderr}");
}

#[test]
fn should_export_an_htm_page_untouched_when_given_one() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!("limpid-htm-out-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let page = directory.join("page.htm");
    let out = directory.join("copy.html");
    fs::write(&page, "<p>raw page</p>").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("--out")
        .arg(&out)
        .arg(&page)
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read_to_string(&out).unwrap(), "<p>raw page</p>");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_prune_old_stdin_pages_when_more_than_fifty_exist() {
    let directory = std::path::Path::new("/tmp")
        .canonicalize()
        .unwrap()
        .join(format!("limpid-stdin-prune-{}", std::process::id()));
    let cache = directory.join("limpid");
    fs::create_dir_all(&cache).unwrap();
    for index in 0..60 {
        let path = cache.join(format!("stdin-old-{index:02}.md"));
        fs::write(&path, "old").unwrap();
        let age = Duration::from_secs(1000 + index);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - age)
            .unwrap();
    }
    let receiver = receive_view_handoff(&directory, Scheme::Dark);
    let mut child = Command::new(env!("CARGO_BIN_EXE_limpid"))
        .arg("-")
        .env(limpid_platform::dirs::RUNTIME_DIR, &directory)
        .env(limpid_platform::dirs::CACHE_HOME, &directory)
        .env(limpid_platform::dirs::CONFIG_HOME, &directory)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"# new\n").unwrap();
    assert!(child.wait().unwrap().success());
    let request = receiver.join().unwrap().expect("no handoff received");
    let remaining = fs::read_dir(&cache)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("stdin-"))
        .count();
    assert_eq!(remaining, 50);
    assert!(request.path.exists());
    fs::remove_dir_all(directory).unwrap();
}

/// A one-turn index as `limpid-core claude-index` writes it.
fn write_turn_index(path: &Path) {
    let index = limpid_core::turn_index::TurnIndex {
        agent: "claude".into(),
        session_id: Some("session-1".into()),
        model: None,
        feedback_sock: None,
        cwd: None,
        source: None,
        created_at: "2026-11-28T21:04:11Z".into(),
        turns: vec![limpid_core::turn_index::IndexedTurn {
            rel: 0,
            ordinal: 1,
            at: None,
            prompt: "What?".into(),
            response: "This.".into(),
            title: "This.".into(),
            chars: 5,
        }],
    };
    fs::write(path, serde_json::to_vec(&index).unwrap()).unwrap();
}

/// `limpid` with `args` in `cwd`, with every directory it could touch
/// pointed at `scratch`.
fn run_limpid_isolated(scratch: &Path, cwd: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_limpid"))
        .args(args)
        .current_dir(cwd)
        .env(limpid_platform::dirs::RUNTIME_DIR, scratch)
        .env(limpid_platform::dirs::CACHE_HOME, scratch)
        .env(limpid_platform::dirs::CONFIG_HOME, scratch)
        .env(limpid_platform::dirs::DATA_HOME, scratch)
        .env(limpid_platform::dirs::HOME, scratch)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Run `limpid` isolated in `scratch` against a fake viewer socket for
/// `scheme`, and return the one frame the launcher sent it.
fn isolated_frame(scratch: &Path, scheme: Scheme, args: &[&str]) -> serde_json::Value {
    let listener = UnixListener::bind(view_socket_path(scratch, scheme)).unwrap();
    let receiver = std::thread::spawn(move || {
        // The launcher first connects only to see that the viewer is up.
        loop {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = String::new();
            stream.read_to_string(&mut bytes).unwrap();
            if !bytes.is_empty() {
                return bytes;
            }
        }
    });
    let output = run_limpid_isolated(scratch, scratch, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_str(receiver.join().unwrap().trim()).unwrap()
}

#[test]
fn should_send_a_pick_frame_with_turns_when_limpid_turns_is_given() {
    let directory = scratch_dir("pick-turns");
    write_turn_index(&directory.join("claude-ab-index.json"));
    let frame = isolated_frame(
        &directory,
        Scheme::Dark,
        &["--turns", "claude-ab-index.json"],
    );
    assert_eq!(
        frame,
        serde_json::json!({"pick": true, "turns": directory.join("claude-ab-index.json")}),
        "one pick frame, with a relative index sent as an absolute path"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_fail_with_a_plain_message_when_the_turns_index_file_is_missing() {
    let directory = scratch_dir("turns-missing");
    let output = run_limpid_isolated(&directory, &directory, &["--turns", "absent-index.json"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("limpid: cannot read turn index absent-index.json"),
        "{stderr}"
    );
    assert!(
        !view_socket_path(&directory, Scheme::Dark).exists(),
        "no viewer is started for a missing index"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_fail_with_a_plain_message_when_the_turns_index_is_malformed() {
    let directory = scratch_dir("turns-malformed");
    fs::write(directory.join("index.json"), "{not json").unwrap();
    let output = run_limpid_isolated(&directory, &directory, &["--turns", "index.json"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("malformed turn index"), "{stderr}");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_reject_turns_combined_with_a_file_target() {
    let directory = scratch_dir("turns-target");
    write_turn_index(&directory.join("index.json"));
    fs::write(directory.join("a.md"), "# A\n").unwrap();
    for args in [
        &["--turns", "index.json", "a.md"][..],
        &["a.md", "--turns", "index.json"],
    ] {
        let output = run_limpid_isolated(&directory, &directory, args);
        assert!(!output.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--turns"), "{args:?}: {stderr}");
        assert!(stderr.contains("usage"), "{args:?}: {stderr}");
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_reject_turns_combined_with_separate_or_out_or_given_twice() {
    let directory = scratch_dir("turns-conflicts");
    write_turn_index(&directory.join("index.json"));
    for (args, expected) in [
        (&["--turns", "index.json", "--separate"][..], "--separate"),
        (&["--out", "page.html", "--turns", "index.json"], "--out"),
        (
            &["--turns", "index.json", "--turns", "index.json"],
            "one turn index",
        ),
        (&["--turns"], "requires a turn index"),
    ] {
        let output = run_limpid_isolated(&directory, &directory, args);
        assert!(!output.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }
    assert!(!directory.join("page.html").exists());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn should_send_turns_on_the_light_socket_when_light_is_given() {
    let directory = scratch_dir("turns-light");
    write_turn_index(&directory.join("index.json"));
    let frame = isolated_frame(
        &directory,
        Scheme::Light,
        &["--light", "--turns", "index.json"],
    );
    assert_eq!(
        frame["turns"],
        serde_json::json!(directory.join("index.json"))
    );
    fs::remove_dir_all(directory).unwrap();
}
