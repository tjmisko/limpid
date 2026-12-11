//! `limpid-core listen` and `limpid-core ack` over a Windows named pipe: the
//! real binary, a real pipe, and the viewer's own sender. The Unix socket
//! tests are in `listen.rs`.
#![cfg(windows)]

use limpid_core::transport::{FeedbackOutcome, FeedbackSignal, send_feedback_checked};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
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

/// A running listener whose printed frames the test reads.
struct Listener {
    child: Child,
    frames: mpsc::Receiver<String>,
    pipe: PathBuf,
}

impl Listener {
    fn start(ack_wait_ms: u64) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let pipe = PathBuf::from(format!(
            r"\\.\pipe\limpid-listen-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut child = Command::new(BINARY)
            .arg("listen")
            .arg(&pipe)
            .args(["--ack-wait-ms", &ack_wait_ms.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let frames = read_lines(child.stdout.take().unwrap());
        let deadline = Instant::now() + PATIENCE;
        while limpid_platform::ipc::connect(&pipe).is_err() {
            assert!(Instant::now() < deadline, "the listener never accepted");
            std::thread::sleep(Duration::from_millis(5));
        }
        Self {
            child,
            frames,
            pipe,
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

    /// Sends a frame the way the viewer does, on another thread.
    fn viewer(&self, message: &str) -> JoinHandle<FeedbackOutcome> {
        let pipe = self.pipe.clone();
        let signal = FeedbackSignal {
            page: PathBuf::from("/cache/claude-ab12.md"),
            message: message.to_owned(),
        };
        std::thread::spawn(move || {
            // Every instance of the pipe is busy for a moment after another
            // client connects, and the viewer's connect does not wait.
            let deadline = Instant::now() + PATIENCE;
            loop {
                let outcome = send_feedback_checked(&pipe, &signal, PATIENCE);
                let busy = matches!(outcome, FeedbackOutcome::NotDelivered(_));
                if !busy || Instant::now() >= deadline {
                    return outcome;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    }

    fn ack(&self, arguments: &[&str]) {
        let output = Command::new(BINARY)
            .arg("ack")
            .arg(&self.pipe)
            .args(arguments)
            .output()
            .unwrap();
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

fn id_of(frame: &Value) -> String {
    frame["id"].as_str().expect("a string id").to_owned()
}

#[test]
fn should_print_the_frame_with_an_id_and_answer_ok_when_the_ack_is_ok() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let viewer = listener.viewer("q1: SQLite — é 🦀");
    let frame = listener.printed();
    assert_eq!(
        frame,
        json!({"id": "1", "page": "/cache/claude-ab12.md", "message": "q1: SQLite — é 🦀"})
    );
    listener.ack(&["1", "1"]);
    assert_eq!(viewer.join().unwrap(), FeedbackOutcome::Accepted);
}

#[test]
fn should_answer_accepted_when_the_ack_is_queued() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let viewer = listener.viewer("mid-turn");
    listener.ack(&[&id_of(&listener.printed()), "1", "queued"]);
    assert_eq!(viewer.join().unwrap(), FeedbackOutcome::Accepted);
}

#[test]
fn should_answer_not_ok_with_the_error_text_when_the_ack_refuses() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let viewer = listener.viewer("refused");
    listener.ack(&[&id_of(&listener.printed()), "0"]);
    assert_eq!(
        viewer.join().unwrap(),
        FeedbackOutcome::Refused("the agent did not accept the prompt".into())
    );
}

#[test]
fn should_report_uncertain_and_go_on_serving_when_no_ack_arrives() {
    let listener = Listener::start(ACK_WAIT_SHORT_MS);
    let viewer = listener.viewer("nobody acks");
    let stale = id_of(&listener.printed());
    assert!(matches!(
        viewer.join().unwrap(),
        FeedbackOutcome::Uncertain(_)
    ));

    // An ack that comes after the wait ran out is ignored.
    listener.ack(&[&stale, "1"]);
    let viewer = listener.viewer("next");
    let frame = listener.printed();
    assert_eq!(frame["message"], "next");
    listener.ack(&[&id_of(&frame), "1"]);
    assert_eq!(viewer.join().unwrap(), FeedbackOutcome::Accepted);
}

#[test]
fn should_give_each_frame_its_own_answer_when_two_are_in_flight() {
    let listener = Listener::start(ACK_WAIT_LONG_MS);
    let first = listener.viewer("first");
    let first_frame = listener.printed();
    let second = listener.viewer("second");
    let second_frame = listener.printed();
    assert_ne!(id_of(&first_frame), id_of(&second_frame));

    // Acknowledged out of order, each with a different verdict.
    listener.ack(&[&id_of(&second_frame), "0"]);
    listener.ack(&[&id_of(&first_frame), "1"]);
    assert_eq!(first.join().unwrap(), FeedbackOutcome::Accepted);
    assert!(matches!(
        second.join().unwrap(),
        FeedbackOutcome::Refused(_)
    ));
}

#[test]
fn should_fail_when_ack_finds_no_listener() {
    let output = Command::new(BINARY)
        .args(["ack", r"\\.\pipe\limpid-listen-test-missing", "1", "1"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("limpid-listen-test-missing"), "{stderr}");
}
