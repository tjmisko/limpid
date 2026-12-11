//! The feedback wake listener of the Claude Code plugin, and the command that
//! acknowledges a frame to it. A plugin has no sockets of its own, so it runs
//! `limpid-core listen SOCKET` as a child and reads the frames from its
//! standard output.
//!
//! The viewer connects, writes one JSON object on one line (`{page, message}`)
//! and waits for one line back. The listener prints the frame with an `id`
//! added, then waits for the plugin to acknowledge that id on a second
//! connection, `{"ack": id, "ok": bool, "queued": bool}`, and answers the
//! viewer `{"ok":true}`, `{"ok":true,"queued":true}` or
//! `{"ok":false,"error":...}`. A frame nobody acknowledges in time gets no
//! answer, so the viewer reports the result as uncertain instead of claiming a
//! prompt that may not exist.
//!
//! On Unix SOCKET is a socket file. On Windows it is a named pipe
//! (`\\.\pipe\NAME`), which has no file to create, protect or remove.

use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    convert::Infallible,
    io::{self, Read, Write},
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    time::Duration,
};
#[cfg(unix)]
use std::{
    fs,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::OnceLock,
};

/// How long a printed frame waits for its acknowledgment. It stays under the
/// viewer's 10 s send wait and over the plugin's 6 s queued deadline.
pub const ACK_WAIT: Duration = Duration::from_secs(9);
/// How long a connection may stay silent before it is dropped.
#[cfg(unix)]
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// How long `ack` waits to reach the listener and to write its frame.
const ACK_TIMEOUT: Duration = Duration::from_secs(2);
/// How often the listener looks whether its parent still reads its output.
#[cfg(unix)]
const STDOUT_CHECK_PERIOD: Duration = Duration::from_secs(1);
/// The longest line a connection may send. The viewer's frames are a page
/// path and the composed feedback, far below this.
const FRAME_BYTES_MAX: usize = 16 << 20;
/// The size of `sun_path`, which holds the path and its terminating NUL.
#[cfg(target_os = "linux")]
const SUN_PATH_BYTES: usize = 108;
#[cfg(all(unix, not(target_os = "linux")))]
const SUN_PATH_BYTES: usize = 104;

const REFUSED: &str = "the agent did not accept the prompt";
const MALFORMED: &str = "malformed frame";
const TOO_LARGE: &str = "frame too large";

/// What the plugin said about one frame.
struct Verdict {
    ok: bool,
    queued: bool,
}

/// The frames printed and not yet acknowledged, by id.
#[derive(Default)]
struct Pending {
    counter: u64,
    waiting: HashMap<String, mpsc::Sender<Verdict>>,
}

type Shared = Arc<Mutex<Pending>>;

fn lock(pending: &Shared) -> MutexGuard<'_, Pending> {
    pending.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_path(socket: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", socket.display()))
}

/// Binds the wake socket at `socket`, mode 0600, creating its directory 0700
/// and replacing the socket a dead listener left at the path. Anything else
/// at the path is not this program's to delete, so it is an error.
#[cfg(unix)]
pub fn bind(socket: &Path) -> io::Result<UnixListener> {
    let path_bytes = socket.as_os_str().as_encoded_bytes().len();
    if path_bytes >= SUN_PATH_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "the socket path is too long ({path_bytes} bytes, the limit is {}): {}",
                SUN_PATH_BYTES - 1,
                socket.display()
            ),
        ));
    }
    if let Some(directory) = socket.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(|error| with_path(directory, error))?;
    }
    match fs::symlink_metadata(socket) {
        Ok(found) if found.file_type().is_socket() => match fs::remove_file(socket) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(with_path(socket, error)),
        },
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "{} exists and is not a socket, so it was left alone",
                    socket.display()
                ),
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(with_path(socket, error)),
    }
    let listener = UnixListener::bind(socket).map_err(|error| with_path(socket, error))?;
    fs::set_permissions(socket, fs::Permissions::from_mode(0o600))
        .map_err(|error| with_path(socket, error))?;
    Ok(listener)
}

/// The socket file this process bound, to remove when it exits.
#[cfg(unix)]
struct Bound {
    path: PathBuf,
    device: u64,
    inode: u64,
}

#[cfg(unix)]
static BOUND: OnceLock<Bound> = OnceLock::new();

/// Ends the listener, taking its socket file with it. A listener started
/// since at the same path has a file of its own there, and that one stays.
fn exit() -> ! {
    #[cfg(unix)]
    if let Some(bound) = BOUND.get()
        && fs::symlink_metadata(&bound.path)
            .is_ok_and(|now| now.dev() == bound.device && now.ino() == bound.inode)
    {
        let _ = fs::remove_file(&bound.path);
    }
    std::process::exit(0);
}

/// `limpid-core listen SOCKET`: binds the socket and serves it until standard
/// output closes, which is how the listener learns its parent is gone. It
/// removes the socket file on its way out.
#[cfg(unix)]
pub fn listen(socket: &Path, ack_wait: Duration) -> io::Result<Infallible> {
    let listener = bind(socket)?;
    if let Ok(made) = fs::symlink_metadata(socket) {
        let _ = BOUND.set(Bound {
            path: socket.to_owned(),
            device: made.dev(),
            inode: made.ino(),
        });
    }
    std::thread::spawn(exit_when_stdout_closes);
    let pending = Shared::default();
    loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(_) => {
                // Out of descriptors, most likely: let connections finish.
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        let pending = Arc::clone(&pending);
        // A connection that gets no thread is dropped, and its client sees
        // the close.
        let _ = std::thread::Builder::new().spawn(move || {
            let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
            let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
            serve(stream, &pending, ack_wait);
        });
    }
}

/// `limpid-core listen PIPE`: serves the named pipe until a frame cannot be
/// printed, which is how the listener learns its parent is gone. A pipe that
/// another listener already serves is an error.
#[cfg(windows)]
pub fn listen(socket: &Path, ack_wait: Duration) -> io::Result<Infallible> {
    let listener = limpid_platform::ipc::bind(socket).map_err(|error| with_path(socket, error))?;
    let pending = Shared::default();
    loop {
        let stream = match listener.accept() {
            Ok(stream) => stream,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        let pending = Arc::clone(&pending);
        // A connection that gets no thread is dropped, and its client sees
        // the close.
        let _ = std::thread::Builder::new().spawn(move || serve(stream, &pending, ack_wait));
    }
}

enum Line {
    Complete(Vec<u8>),
    /// The client closed, stalled or failed before the newline.
    Unfinished,
    TooLarge,
}

/// The bytes before the connection's first newline. Each read may wait as
/// long as the connection's read timeout; anything after the newline is
/// ignored.
fn read_line(stream: &mut impl Read) -> Line {
    let mut line = Vec::new();
    let mut chunk = vec![0u8; 64 << 10];
    loop {
        let count = match stream.read(&mut chunk) {
            Ok(0) => return Line::Unfinished,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Line::Unfinished,
        };
        let read = &chunk[..count];
        if let Some(newline) = read.iter().position(|byte| *byte == b'\n') {
            line.extend_from_slice(&read[..newline]);
            if line.len() > FRAME_BYTES_MAX {
                return Line::TooLarge;
            }
            return Line::Complete(line);
        }
        line.extend_from_slice(read);
        if line.len() > FRAME_BYTES_MAX {
            return Line::TooLarge;
        }
    }
}

fn answer(stream: &mut impl Write, body: &Value) {
    let mut bytes = body.to_string().into_bytes();
    bytes.push(b'\n');
    // A client that left gets no answer; nothing is owed to anyone else.
    let _ = stream.write_all(&bytes);
}

fn refuse(stream: &mut impl Write, reason: &str) {
    answer(stream, &json!({"ok": false, "error": reason}));
}

fn serve(mut stream: impl Read + Write, pending: &Shared, ack_wait: Duration) {
    let stream = &mut stream;
    let line = match read_line(stream) {
        Line::Complete(line) => line,
        Line::Unfinished => return,
        Line::TooLarge => return refuse(stream, TOO_LARGE),
    };
    let Ok(Value::Object(frame)) = serde_json::from_slice::<Value>(&line) else {
        return refuse(stream, MALFORMED);
    };
    if let Some(id) = frame.get("ack") {
        acknowledge(pending, id, &frame);
        return;
    }
    let verdict = print_and_wait(frame, pending, ack_wait);
    match verdict {
        // Unacknowledged: closing without an answer says the result is unknown.
        None => {}
        Some(Verdict { ok: false, .. }) => refuse(stream, REFUSED),
        Some(Verdict { queued: true, .. }) => answer(stream, &json!({"ok": true, "queued": true})),
        Some(Verdict { .. }) => answer(stream, &json!({"ok": true})),
    }
}

/// Hands the verdict in an ack frame to the connection waiting on that id. An
/// id nobody waits on (unknown, answered, timed out, or not a string) is
/// ignored.
fn acknowledge(pending: &Shared, id: &Value, frame: &Map<String, Value>) {
    let Some(id) = id.as_str() else {
        return;
    };
    let Some(waiter) = lock(pending).waiting.get(id).cloned() else {
        return;
    };
    let is_true = |key: &str| frame.get(key).and_then(Value::as_bool) == Some(true);
    let _ = waiter.send(Verdict {
        ok: is_true("ok"),
        queued: is_true("queued"),
    });
}

/// Prints the frame under a new id and waits for its acknowledgment.
fn print_and_wait(
    mut frame: Map<String, Value>,
    pending: &Shared,
    ack_wait: Duration,
) -> Option<Verdict> {
    let (sender, receiver) = mpsc::channel();
    let id = {
        let mut pending = lock(pending);
        pending.counter += 1;
        let id = pending.counter.to_string();
        pending.waiting.insert(id.clone(), sender);
        id
    };
    frame.insert("id".into(), Value::String(id.clone()));
    if print_line(&Value::Object(frame)).is_err() {
        // Nobody reads the frames any more: the parent is gone.
        exit();
    }
    let verdict = receiver.recv_timeout(ack_wait).ok();
    lock(pending).waiting.remove(&id);
    verdict
}

/// One whole line in one write, flushed, so the reader never waits on a
/// buffered frame.
fn print_line(frame: &Value) -> io::Result<()> {
    let mut line = frame.to_string();
    line.push('\n');
    let mut stdout = io::stdout().lock();
    stdout.write_all(line.as_bytes())?;
    stdout.flush()
}

#[cfg(unix)]
#[repr(C)]
struct PollFd {
    fd: std::ffi::c_int,
    events: std::ffi::c_short,
    revents: std::ffi::c_short,
}

#[cfg(target_os = "linux")]
type PollCount = std::ffi::c_ulong;
#[cfg(all(unix, not(target_os = "linux")))]
type PollCount = std::ffi::c_uint;

// POLLOUT, POLLERR and POLLHUP have these values on Linux and on macOS.
#[cfg(unix)]
const POLL_WRITABLE: std::ffi::c_short = 0x04;
#[cfg(unix)]
const POLL_ERROR: std::ffi::c_short = 0x08;
#[cfg(unix)]
const POLL_HANGUP: std::ffi::c_short = 0x10;

#[cfg(unix)]
unsafe extern "C" {
    // poll(2), declared here because std has no way to ask whether the read
    // end of a pipe is still open without writing to it.
    fn poll(fds: *mut PollFd, count: PollCount, timeout_ms: std::ffi::c_int) -> std::ffi::c_int;
}

/// Exits once the reader of standard output is gone. A listener writes only
/// when a frame arrives, so without this one whose parent was killed would
/// hold the socket until the next frame, and that frame would be lost.
#[cfg(unix)]
fn exit_when_stdout_closes() {
    loop {
        // macOS reports a pipe whose reader left only to a caller that asks
        // whether it is writable, so this asks, and looks once a second
        // instead of blocking on a pipe that is writable all along.
        let mut stdout = PollFd {
            fd: 1,
            events: POLL_WRITABLE,
            revents: 0,
        };
        // SAFETY: `stdout` is one valid, exclusively borrowed pollfd, and the
        // count passed is 1.
        let ready = unsafe { poll(&mut stdout, 1, 0) };
        if ready > 0 && stdout.revents & (POLL_ERROR | POLL_HANGUP) != 0 {
            exit();
        }
        std::thread::sleep(STDOUT_CHECK_PERIOD);
    }
}

/// The line `ack` writes to the listener.
fn ack_frame(id: &str, ok: bool, queued: bool) -> Vec<u8> {
    let mut frame = json!({"ack": id, "ok": ok, "queued": queued})
        .to_string()
        .into_bytes();
    frame.push(b'\n');
    frame
}

/// `limpid-core ack SOCKET ID 0|1 [queued]`: tells the listener at `socket`
/// what became of the prompt in frame `id`.
#[cfg(unix)]
pub fn ack(socket: &Path, id: &str, ok: bool, queued: bool) -> io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let path = socket.to_owned();
    // std has no connect timeout for unix sockets, and a listener whose
    // backlog is full would hold a plain connect.
    std::thread::spawn(move || {
        let _ = sender.send(UnixStream::connect(&path));
    });
    let stream = receiver
        .recv_timeout(ACK_TIMEOUT)
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "timed out connecting"))
        .and_then(|connected| connected)
        .map_err(|error| with_path(socket, error))?;
    stream.set_write_timeout(Some(ACK_TIMEOUT))?;
    (&stream)
        .write_all(&ack_frame(id, ok, queued))
        .map_err(|error| with_path(socket, error))
}

/// `limpid-core ack PIPE ID 0|1 [queued]`: tells the listener at `socket`
/// what became of the prompt in frame `id`.
#[cfg(windows)]
pub fn ack(socket: &Path, id: &str, ok: bool, queued: bool) -> io::Result<()> {
    // Every instance of the pipe is busy for a moment while the listener
    // hands a connection to its thread, so a refused connect is tried again.
    let deadline = std::time::Instant::now() + ACK_TIMEOUT;
    let mut stream = loop {
        match limpid_platform::ipc::connect(socket) {
            Ok(stream) => break stream,
            Err(error) if std::time::Instant::now() >= deadline => {
                return Err(with_path(socket, error));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    stream
        .write_all(&ack_frame(id, ok, queued))
        .map_err(|error| with_path(socket, error))
}
