//! `limpid-core listen` and `limpid-core ack`, driven as the Claude Code
//! plugin and the viewer drive them: the real binary, a real socket, and the
//! viewer's own sender where the test is about the answer it reads.
#![cfg(unix)]

use limpid_core::transport::{FeedbackOutcome, FeedbackSignal, send_feedback_checked};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Output, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const BINARY: &str = env!("CARGO_BIN_EXE_limpid-core");
/// Long enough that a test's own ack always arrives first.
const ACK_WAIT_LONG_MS: u64 = 20_000;
/// Short enough to test a frame nobody acknowledges.
const ACK_WAIT_SHORT_MS: u64 = 300;
const PATIENCE: Duration = Duration::from_secs(10);

/// A scratch directory with a short path: `sun_path` holds about 100 bytes.
fn scratch() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "ll-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn spawn_listener(socket: &Path, ack_wait_ms: u64) -> Child {
    Command::new(BINARY)
        .arg("listen")
        .arg(socket)
        .args(["--ack-wait-ms", &ack_wait_ms.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A running listener whose printed frames the test reads.
struct Listener {
    child: Child,
    frames: mpsc::Receiver<String>,
    socket: PathBuf,
    root: PathBuf,
}

impl Listener {
    fn start(ack_wait_ms: u64) -> Self {
        let root = scratch();
        let socket = root.join("run").join("s.sock");
        Self::start_at(root, socket, ack_wait_ms)
    }

    fn start_at(root: PathBuf, socket: PathBuf, ack_wait_ms: u64) -> Self {
        let mut child = spawn_listener(&socket, ack_wait_ms);
        let frames = read_lines(child.stdout.take().unwrap());
        wait_until("the listener to accept connections", || {
            UnixStream::connect(&socket).is_ok()
        });
        Self {
            child,
            frames,
            socket,
            root,
        }
    }

    /// The next frame the listener printed, parsed.
    fn printed(&self) -> Value {
        let line = self
            .frames
            .recv_timeout(PATIENCE)
            .expect("the listener printed no frame");
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("{error}: {line}"))
    }

    fn printed_nothing(&self) -> bool {
        self.frames
            .recv_timeout(Duration::from_millis(200))
            .is_err()
    }

    /// Opens a connection and writes `bytes` on it.
    fn client(&self, bytes: &[u8]) -> UnixStream {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        stream.write_all(bytes).unwrap();
        stream
    }

    /// Sends a frame the way the viewer does, on another thread.
    fn viewer(&self, message: &str) -> JoinHandle<FeedbackOutcome> {
        let socket = self.socket.clone();
        let signal = FeedbackSignal {
            page: PathBuf::from("/cache/claude-ab12.md"),
            message: message.to_owned(),
        };
        std::thread::spawn(move || send_feedback_checked(&socket, &signal, PATIENCE))
    }

    fn ack(&self, arguments: &[&str]) -> Output {
        Command::new(BINARY)
            .arg("ack")
            .arg(&self.socket)
            .args(arguments)
            .output()
            .unwrap()
    }

    fn ack_ok(&self, arguments: &[&str]) {
        let output = self.ack(arguments);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn read_lines(stdout: ChildStdout) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { return };
            if sender.send(line).is_err() {
                return;
            }
        }
    });
    receiver
}

/// Everything the listener wrote before it closed the connection.
fn answer_of(mut stream: UnixStream) -> String {
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

fn id_of(frame: &Value) -> String {
    frame["id"].as_str().expect("a string id").to_owned()
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn should_print_the_frame_with_an_id_and_answer_ok_when_the_ack_is_ok() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let viewer = listener.viewer("q1: SQLite");

    let frame = listener.printed();
    assert_eq!(
        frame,
        json!({"id": "1", "page": "/cache/claude-ab12.md", "message": "q1: SQLite"})
    );
    listener.ack_ok(&["1", "1"]);

    assert_eq!(viewer.join().unwrap(), FeedbackOutcome::Accepted);
}

#[test]
fn should_answer_exactly_ok_true_when_the_ack_is_ok() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let stream = listener.client(b"{\"page\":\"/p.md\",\"message\":\"hi\"}\n");
    listener.ack_ok(&[&id_of(&listener.printed()), "1"]);
    let answer = answer_of(stream);
    assert!(answer.ends_with('\n'), "{answer:?}");
    assert_eq!(
        serde_json::from_str::<Value>(&answer).unwrap(),
        json!({"ok": true})
    );
}

#[test]
fn should_answer_queued_when_the_ack_is_queued() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let stream = listener.client(b"{\"page\":\"/p.md\",\"message\":\"mid-turn\"}\n");
    listener.ack_ok(&[&id_of(&listener.printed()), "1", "queued"]);
    assert_eq!(
        serde_json::from_str::<Value>(&answer_of(stream)).unwrap(),
        json!({"ok": true, "queued": true})
    );

    // The viewer counts a queued prompt as accepted.
    let viewer = listener.viewer("again");
    listener.ack_ok(&[&id_of(&listener.printed()), "1", "queued"]);
    assert_eq!(viewer.join().unwrap(), FeedbackOutcome::Accepted);
}

#[test]
fn should_answer_not_ok_with_the_error_text_when_the_ack_refuses() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let viewer = listener.viewer("refused");
    listener.ack_ok(&[&id_of(&listener.printed()), "0"]);
    assert_eq!(
        viewer.join().unwrap(),
        FeedbackOutcome::Refused("the agent did not accept the prompt".into())
    );

    // A refusal wins over a queued flag sent with it.
    let stream = listener.client(b"{\"message\":\"refused and queued\"}\n");
    listener.ack_ok(&[&id_of(&listener.printed()), "0", "queued"]);
    assert_eq!(
        serde_json::from_str::<Value>(&answer_of(stream)).unwrap(),
        json!({"ok": false, "error": "the agent did not accept the prompt"})
    );
}

#[test]
fn should_close_without_an_answer_when_no_ack_arrives() {
    let listener = Listener::start(ACK_WAIT_SHORT_MS);
    let stream = listener.client(b"{\"message\":\"nobody acks\"}\n");
    let id = id_of(&listener.printed());
    assert_eq!(answer_of(stream), "");

    let viewer = listener.viewer("nobody acks this either");
    listener.printed();
    assert!(matches!(
        viewer.join().unwrap(),
        FeedbackOutcome::Uncertain(_)
    ));

    // An ack that comes after the wait ran out is ignored, and the listener
    // goes on serving.
    listener.ack_ok(&[&id, "1"]);
    let stream = listener.client(b"{\"message\":\"next\"}\n");
    let next = id_of(&listener.printed());
    assert_ne!(next, id);
    listener.ack_ok(&[&next, "1"]);
    assert_eq!(
        serde_json::from_str::<Value>(&answer_of(stream)).unwrap(),
        json!({"ok": true})
    );
}

#[test]
fn should_answer_malformed_frame_when_the_line_is_not_a_json_object() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let lines: [&[u8]; 9] = [
        b"not json\n",
        b"{\"message\": \n",
        b"[1, 2]\n",
        b"\"a string\"\n",
        b"42\n",
        b"null\n",
        b"\n",
        b"{\"message\":\"\xff\xfe\"}\n",
        b"{\"message\":\"two\"}{\"message\":\"objects\"}\n",
    ];
    for line in lines {
        let answer = answer_of(listener.client(line));
        assert_eq!(
            serde_json::from_str::<Value>(&answer).unwrap(),
            json!({"ok": false, "error": "malformed frame"}),
            "{:?}",
            String::from_utf8_lossy(line)
        );
    }
    assert!(listener.printed_nothing());
}

#[test]
fn should_ignore_the_ack_when_its_id_is_unknown() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    listener.ack_ok(&["999", "1"]);
    // An ack gets no answer of its own.
    assert_eq!(
        answer_of(listener.client(b"{\"ack\":\"7\",\"ok\":true}\n")),
        ""
    );

    let stream = listener.client(b"{\"message\":\"real\"}\n");
    let id = id_of(&listener.printed());
    assert_eq!(id, "1");
    // Ids are strings: a number that reads the same names no frame.
    assert_eq!(answer_of(listener.client(b"{\"ack\":1,\"ok\":true}\n")), "");
    listener.ack_ok(&["2", "1"]);
    listener.ack_ok(&[&id, "0"]);
    assert_eq!(
        serde_json::from_str::<Value>(&answer_of(stream)).unwrap(),
        json!({"ok": false, "error": "the agent did not accept the prompt"})
    );
    assert!(listener.printed_nothing());
}

#[test]
fn should_give_each_frame_its_own_id_and_answer_when_two_are_in_flight() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let first = listener.client(b"{\"message\":\"first\"}\n");
    let first_frame = listener.printed();
    let second = listener.client(b"{\"message\":\"second\"}\n");
    let second_frame = listener.printed();
    assert_eq!(first_frame["message"], "first");
    assert_eq!(second_frame["message"], "second");
    assert_ne!(id_of(&first_frame), id_of(&second_frame));

    // Acknowledged out of order, each with a different verdict.
    listener.ack_ok(&[&id_of(&second_frame), "0"]);
    listener.ack_ok(&[&id_of(&first_frame), "1", "queued"]);

    assert_eq!(
        serde_json::from_str::<Value>(&answer_of(first)).unwrap(),
        json!({"ok": true, "queued": true})
    );
    assert_eq!(
        serde_json::from_str::<Value>(&answer_of(second)).unwrap(),
        json!({"ok": false, "error": "the agent did not accept the prompt"})
    );
}

#[test]
fn should_serve_other_clients_when_one_connects_and_sends_nothing() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let silent = listener.client(b"");
    let half = listener.client(b"{\"message\":\"no newline yet");

    let started = Instant::now();
    let viewer = listener.viewer("not blocked");
    listener.ack_ok(&[&id_of(&listener.printed()), "1"]);
    assert_eq!(viewer.join().unwrap(), FeedbackOutcome::Accepted);
    // Well inside the 5 s the silent connections are given.
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    drop((silent, half));
}

#[test]
fn should_drop_the_connection_when_the_client_leaves_before_the_newline() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    drop(listener.client(b"{\"message\":\"cut off"));
    assert!(listener.printed_nothing());
}

#[test]
fn should_read_the_whole_frame_when_it_arrives_in_pieces() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let mut stream = listener.client(b"{\"mess");
    std::thread::sleep(Duration::from_millis(50));
    stream.write_all(b"age\":\"in pie").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    stream
        .write_all(b"ces\"}\nignored after the newline")
        .unwrap();
    let frame = listener.printed();
    assert_eq!(frame["message"], "in pieces");
    listener.ack_ok(&[&id_of(&frame), "1"]);
    assert_eq!(
        serde_json::from_str::<Value>(&answer_of(stream)).unwrap(),
        json!({"ok": true})
    );
}

#[test]
fn should_keep_the_frame_intact_when_it_is_larger_than_64_kib() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let message = "0123456789abcdef — é\n".repeat(20_000);
    assert!(message.len() > 256 << 10);
    let viewer = listener.viewer(&message);
    let frame = listener.printed();
    assert_eq!(frame["message"].as_str().unwrap(), message);
    listener.ack_ok(&[&id_of(&frame), "1"]);
    assert_eq!(viewer.join().unwrap(), FeedbackOutcome::Accepted);
}

#[test]
fn should_keep_the_text_intact_when_the_frame_has_multi_byte_utf8() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let message = "naïve café — 日本語 🦀 👩‍👩‍👧 \u{2028} \"quoted\" \\ tab\t newline\n é\u{301}";
    let viewer = listener.viewer(message);
    let frame = listener.printed();
    assert_eq!(frame["message"].as_str().unwrap(), message);
    listener.ack_ok(&[&id_of(&frame), "1"]);
    assert_eq!(viewer.join().unwrap(), FeedbackOutcome::Accepted);

    // Escaped in the frame, the same text out.
    let stream = listener.client(b"{\"message\":\"\\ud83e\\udd80 \\u00e9\"}\n");
    let frame = listener.printed();
    assert_eq!(frame["message"], "🦀 é");
    listener.ack_ok(&[&id_of(&frame), "1"]);
    answer_of(stream);
}

#[test]
fn should_replace_the_id_when_the_frame_brings_its_own() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let stream = listener.client(b"{\"id\":\"forged\",\"message\":\"hi\",\"extra\":[1]}\n");
    let frame = listener.printed();
    assert_eq!(frame, json!({"id": "1", "message": "hi", "extra": [1]}));
    listener.ack_ok(&["forged", "1"]);
    listener.ack_ok(&["1", "1"]);
    assert_eq!(
        serde_json::from_str::<Value>(&answer_of(stream)).unwrap(),
        json!({"ok": true})
    );
}

#[test]
fn should_replace_the_socket_file_when_a_stale_one_is_in_the_way() {
    // A socket a dead listener left behind.
    let root = scratch();
    let socket = root.join("run").join("s.sock");
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    drop(UnixListener::bind(&socket).unwrap());
    assert!(socket.exists());
    assert!(UnixStream::connect(&socket).is_err());
    let listener = Listener::start_at(root, socket, ACK_WAIT_LONG_MS);
    let viewer = listener.viewer("after a stale socket");
    listener.ack_ok(&[&id_of(&listener.printed()), "1"]);
    assert_eq!(viewer.join().unwrap(), FeedbackOutcome::Accepted);
}

#[test]
fn should_fail_and_leave_the_path_alone_when_it_holds_something_that_is_not_a_socket() {
    let root = scratch();
    let file = root.join("s.sock");
    fs::write(&file, "not a socket").unwrap();
    let directory = root.join("d.sock");
    fs::create_dir(&directory).unwrap();
    let link = root.join("l.sock");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    for path in [&file, &directory, &link] {
        let output = Command::new(BINARY)
            .arg("listen")
            .arg(path)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("is not a socket"), "{stderr}");
        assert!(stderr.contains(path.to_str().unwrap()), "{stderr}");
        assert!(output.stdout.is_empty());
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), "not a socket");
    assert!(directory.is_dir());
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_make_the_socket_0600_and_its_directory_0700_when_it_binds() {
    let root = scratch();
    let socket = root.join("a").join("b").join("s.sock");
    let listener = Listener::start_at(root.clone(), socket.clone(), ACK_WAIT_LONG_MS);
    assert_eq!(mode_of(&listener.socket), 0o600);
    assert_eq!(mode_of(&root.join("a").join("b")), 0o700);
    assert_eq!(mode_of(&root.join("a")), 0o700);
}

#[test]
fn should_leave_the_directory_mode_alone_when_it_already_exists() {
    let root = scratch();
    let directory = root.join("run");
    fs::create_dir_all(&directory).unwrap();
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o750)).unwrap();
    let listener = Listener::start_at(root, directory.join("s.sock"), ACK_WAIT_LONG_MS);
    assert_eq!(mode_of(&directory), 0o750);
    assert_eq!(mode_of(&listener.socket), 0o600);
}

#[test]
fn should_fail_with_a_clear_error_when_the_socket_path_is_too_long_for_sun_path() {
    let root = scratch();
    let socket = root.join("d".repeat(120)).join("s.sock");
    let output = Command::new(BINARY)
        .arg("listen")
        .arg(&socket)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("the socket path is too long"), "{stderr}");
    assert!(stderr.contains("s.sock"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert!(output.stdout.is_empty());
    // Nothing was created on the way to the refusal.
    assert!(!socket.parent().unwrap().exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_fail_with_the_path_when_the_directory_cannot_be_created() {
    let root = scratch();
    fs::write(root.join("file"), "").unwrap();
    let output = Command::new(BINARY)
        .arg("listen")
        .arg(root.join("file").join("s.sock"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.starts_with("limpid-core: "), "{stderr}");
    assert!(stderr.contains("file"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_exit_when_stdout_closes_and_no_frame_is_in_flight() {
    let root = scratch();
    let socket = root.join("s.sock");
    let mut child = spawn_listener(&socket, ACK_WAIT_LONG_MS);
    wait_until("the listener to accept connections", || {
        UnixStream::connect(&socket).is_ok()
    });
    assert!(child.try_wait().unwrap().is_none());

    // The parent's end of the pipe goes away, as when the parent dies.
    drop(child.stdout.take());

    wait_until("the listener to exit", || {
        child.try_wait().unwrap().is_some()
    });
    assert!(UnixStream::connect(&socket).is_err());
    assert!(
        fs::symlink_metadata(&socket).is_err(),
        "the socket file is removed on the way out"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_remove_its_socket_when_it_exits_because_a_frame_cannot_be_printed() {
    let root = scratch();
    let socket = root.join("s.sock");
    let mut child = spawn_listener(&socket, ACK_WAIT_LONG_MS);
    wait_until("the listener to accept connections", || {
        UnixStream::connect(&socket).is_ok()
    });
    drop(child.stdout.take());
    // The frame may arrive before the once-a-second look at standard output.
    if let Ok(mut stream) = UnixStream::connect(&socket) {
        let _ = stream.write_all(b"{\"message\":\"nobody reads this\"}\n");
    }
    wait_until("the listener to exit", || {
        child.try_wait().unwrap().is_some()
    });
    assert!(fs::symlink_metadata(&socket).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_leave_the_socket_file_when_another_listener_has_bound_the_path_since() {
    let root = scratch();
    let socket = root.join("s.sock");
    let mut child = spawn_listener(&socket, ACK_WAIT_LONG_MS);
    wait_until("the listener to accept connections", || {
        UnixStream::connect(&socket).is_ok()
    });
    // A newer listener takes the path over, as a restarted plugin's does. It
    // is bound beside the old file first, so it cannot be handed the inode
    // the old file had.
    let beside = root.join("n.sock");
    let newer = UnixListener::bind(&beside).unwrap();
    fs::rename(&beside, &socket).unwrap();

    drop(child.stdout.take());
    wait_until("the listener to exit", || {
        child.try_wait().unwrap().is_some()
    });
    assert!(
        fs::symlink_metadata(&socket).is_ok(),
        "the newer listener's socket file is still there"
    );
    drop(newer);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_fail_when_ack_finds_no_listener() {
    let root = scratch();
    let output = Command::new(BINARY)
        .arg("ack")
        .arg(root.join("missing.sock"))
        .args(["1", "1"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("missing.sock"), "{stderr}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn should_print_usage_when_ack_or_listen_arguments_are_wrong() {
    let cases: [&[&str]; 8] = [
        &["ack"],
        &["ack", "/s.sock", "1"],
        &["ack", "/s.sock", "1", "yes"],
        &["ack", "/s.sock", "1", "1", "later"],
        &["ack", "/s.sock", "1", "1", "queued", "extra"],
        &["listen"],
        &["listen", "/a.sock", "/b.sock"],
        &["listen", "/a.sock", "--ack-wait-ms", "soon"],
    ];
    for arguments in cases {
        let output = Command::new(BINARY)
            .args(arguments)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{arguments:?}: {stderr}");
        assert!(
            stderr.contains("usage: limpid-core") || stderr.contains("--ack-wait-ms"),
            "{arguments:?}: {stderr}"
        );
    }
}

#[test]
fn should_send_the_ack_frame_the_listener_reads_when_ack_runs() {
    let root = scratch();
    let socket = root.join("s.sock");
    let server = UnixListener::bind(&socket).unwrap();
    let read = std::thread::spawn(move || {
        let mut lines = Vec::new();
        for _ in 0..3 {
            let (stream, _) = server.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream).read_line(&mut line).unwrap();
            lines.push(line);
        }
        lines
    });
    for arguments in [
        &["12", "1"][..],
        &["13", "0"][..],
        &["a \"quoted\" id", "1", "queued"][..],
    ] {
        let output = Command::new(BINARY)
            .arg("ack")
            .arg(&socket)
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let frames: Vec<Value> = read
        .join()
        .unwrap()
        .iter()
        .map(|line| {
            assert!(line.ends_with('\n'), "{line:?}");
            serde_json::from_str(line).unwrap()
        })
        .collect();
    assert_eq!(
        frames,
        vec![
            json!({"ack": "12", "ok": true, "queued": false}),
            json!({"ack": "13", "ok": false, "queued": false}),
            json!({"ack": "a \"quoted\" id", "ok": true, "queued": true}),
        ]
    );
    fs::remove_dir_all(root).unwrap();
}
