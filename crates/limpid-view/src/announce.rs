//! Tells switchboard which page this viewer shows, with one datagram per
//! change. Sending never blocks the window and every error is ignored.

use limpid_core::settings::Switchboard;
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    os::unix::net::UnixDatagram,
    path::{Path, PathBuf},
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread::JoinHandle,
    time::Duration,
};

pub const HEARTBEAT: Duration = Duration::from_secs(60);

const SOCKET_ENV: &str = "SWITCHBOARD_PROVIDERS_SOCKET";

pub fn socket_path(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |name: &str| env(name).filter(|value| !value.is_empty());
    if let Some(path) = set(SOCKET_ENV) {
        return Some(PathBuf::from(path));
    }
    let runtime = set("XDG_RUNTIME_DIR")?;
    Some(
        PathBuf::from(runtime)
            .join("switchboard")
            .join("providers.sock"),
    )
}

/// The agent and session a page was written by, from its `.meta.json`.
pub fn page_identity(page: &Path) -> (Option<String>, Option<String>) {
    let Ok(bytes) = std::fs::read(page.with_extension("meta.json")) else {
        return (None, None);
    };
    let Ok(meta) = serde_json::from_slice::<Value>(&bytes) else {
        return (None, None);
    };
    let text = |key: &str| {
        meta[key]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    (text("agent"), text("session_id"))
}

pub fn show_message(page: Option<&Path>) -> String {
    let (agent, session) = page.map(page_identity).unwrap_or((None, None));
    json!({
        "v": 1,
        "kind": "reader",
        "reader": "limpid",
        "event": "show",
        "agent": agent,
        "session": session,
    })
    .to_string()
}

pub fn close_message() -> String {
    json!({"v": 1, "kind": "reader", "reader": "limpid", "event": "close"}).to_string()
}

enum Command {
    Show(Option<PathBuf>),
    Close,
}

pub struct Announcer {
    commands: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl Announcer {
    pub fn from_settings(
        settings: &Switchboard,
        env: impl Fn(&str) -> Option<OsString>,
    ) -> Option<Self> {
        if !settings.announce {
            return None;
        }
        Some(Self::start(socket_path(env)?, HEARTBEAT))
    }

    pub fn start(socket: PathBuf, heartbeat: Duration) -> Self {
        let (commands, inbox) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let sender = UnixDatagram::unbound().ok();
            let send = |text: &str| {
                let Some(sender) = &sender else { return };
                let _ = sender.set_nonblocking(true);
                let _ = sender.send_to(text.as_bytes(), &socket);
            };
            let mut shown: Option<Option<PathBuf>> = None;
            loop {
                match inbox.recv_timeout(heartbeat) {
                    Ok(Command::Show(page)) => {
                        send(&show_message(page.as_deref()));
                        shown = Some(page);
                    }
                    Ok(Command::Close) | Err(RecvTimeoutError::Disconnected) => {
                        send(&close_message());
                        return;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if let Some(page) = &shown {
                            send(&show_message(page.as_deref()));
                        }
                    }
                }
            }
        });
        Self {
            commands,
            worker: Some(worker),
        }
    }

    pub fn show(&self, page: Option<PathBuf>) {
        let _ = self.commands.send(Command::Show(page));
    }
}

impl Drop for Announcer {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("limpid-ann-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn receiver(dir: &Scratch) -> (UnixDatagram, PathBuf) {
        let path = dir.0.join("p.sock");
        let socket = UnixDatagram::bind(&path).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        (socket, path)
    }

    fn receive(socket: &UnixDatagram) -> Value {
        let mut buffer = [0u8; 2048];
        let length = socket.recv(&mut buffer).unwrap();
        serde_json::from_slice(&buffer[..length]).unwrap()
    }

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn should_name_agent_and_session_when_the_page_has_meta() {
        let dir = Scratch::new("meta");
        let page = dir.0.join("claude-1.html");
        fs::write(
            dir.0.join("claude-1.meta.json"),
            r#"{"agent":"claude","session_id":"abc-123","title":"T"}"#,
        )
        .unwrap();
        let message: Value = serde_json::from_str(&show_message(Some(&page))).unwrap();
        assert_eq!(
            message,
            json!({"v": 1, "kind": "reader", "reader": "limpid", "event": "show",
                   "agent": "claude", "session": "abc-123"})
        );
    }

    #[test]
    fn should_send_null_agent_and_session_when_the_page_has_no_meta() {
        let dir = Scratch::new("nometa");
        let page = dir.0.join("notes.md");
        let message: Value = serde_json::from_str(&show_message(Some(&page))).unwrap();
        assert!(message["agent"].is_null());
        assert!(message["session"].is_null());
        assert_eq!(message["event"], "show");
    }

    #[test]
    fn should_send_null_agent_and_session_when_the_meta_is_malformed() {
        let dir = Scratch::new("badmeta");
        let page = dir.0.join("x.md");
        fs::write(dir.0.join("x.meta.json"), "{nope").unwrap();
        let message: Value = serde_json::from_str(&show_message(Some(&page))).unwrap();
        assert!(message["agent"].is_null());
        assert!(message["session"].is_null());
    }

    #[test]
    fn should_send_null_agent_and_session_when_there_is_no_page() {
        let message: Value = serde_json::from_str(&show_message(None)).unwrap();
        assert!(message["agent"].is_null());
        assert!(message["session"].is_null());
    }

    #[test]
    fn should_send_close_when_the_announcer_is_dropped() {
        let dir = Scratch::new("close");
        let (socket, path) = receiver(&dir);
        drop(Announcer::start(path, HEARTBEAT));
        assert_eq!(
            receive(&socket),
            json!({"v": 1, "kind": "reader", "reader": "limpid", "event": "close"})
        );
    }

    #[test]
    fn should_deliver_show_when_a_page_is_announced() {
        let dir = Scratch::new("show");
        let (socket, path) = receiver(&dir);
        let page = dir.0.join("claude-1.html");
        fs::write(
            dir.0.join("claude-1.meta.json"),
            r#"{"agent":"claude","session_id":"s-1"}"#,
        )
        .unwrap();
        let announcer = Announcer::start(path, HEARTBEAT);
        announcer.show(Some(page));
        let message = receive(&socket);
        assert_eq!(message["event"], "show");
        assert_eq!(message["session"], "s-1");
    }

    #[test]
    fn should_repeat_the_last_show_when_the_heartbeat_elapses() {
        let dir = Scratch::new("beat");
        let (socket, path) = receiver(&dir);
        let announcer = Announcer::start(path, Duration::from_millis(50));
        announcer.show(None);
        assert_eq!(receive(&socket)["event"], "show");
        assert_eq!(receive(&socket)["event"], "show");
    }

    #[test]
    fn should_stay_silent_when_the_socket_is_missing() {
        let dir = Scratch::new("missing");
        let announcer = Announcer::start(dir.0.join("none.sock"), Duration::from_millis(20));
        announcer.show(None);
        std::thread::sleep(Duration::from_millis(80));
        drop(announcer);
    }

    #[test]
    fn should_stay_silent_when_the_socket_path_is_a_directory() {
        let dir = Scratch::new("isdir");
        let announcer = Announcer::start(dir.0.clone(), HEARTBEAT);
        announcer.show(None);
        drop(announcer);
    }

    #[test]
    fn should_use_the_env_socket_when_it_is_set() {
        let env = env_of(&[
            (SOCKET_ENV, "/run/custom.sock"),
            ("XDG_RUNTIME_DIR", "/run/user/1"),
        ]);
        assert_eq!(socket_path(env), Some(PathBuf::from("/run/custom.sock")));
    }

    #[test]
    fn should_use_the_runtime_dir_when_the_env_socket_is_unset_or_empty() {
        let env = env_of(&[(SOCKET_ENV, ""), ("XDG_RUNTIME_DIR", "/run/user/1")]);
        assert_eq!(
            socket_path(env),
            Some(PathBuf::from("/run/user/1/switchboard/providers.sock"))
        );
    }

    #[test]
    fn should_have_no_socket_when_neither_env_is_set() {
        assert_eq!(socket_path(env_of(&[])), None);
    }

    #[test]
    fn should_send_to_the_env_socket_when_the_announcer_is_built_from_settings() {
        let dir = Scratch::new("fromenv");
        let (socket, path) = receiver(&dir);
        let env = env_of(&[(SOCKET_ENV, path.to_str().unwrap())]);
        let announcer = Announcer::from_settings(&Switchboard::default(), env).unwrap();
        announcer.show(None);
        assert_eq!(receive(&socket)["event"], "show");
    }

    #[test]
    fn should_send_nothing_when_announce_is_false() {
        let dir = Scratch::new("off");
        let (socket, path) = receiver(&dir);
        let env = env_of(&[(SOCKET_ENV, path.to_str().unwrap())]);
        let settings = Switchboard { announce: false };
        assert!(Announcer::from_settings(&settings, env).is_none());
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let mut buffer = [0u8; 16];
        assert!(socket.recv(&mut buffer).is_err());
    }
}
