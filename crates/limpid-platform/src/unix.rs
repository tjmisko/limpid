use interprocess::local_socket::{
    ConnectOptions, GenericFilePath, ListenerOptions, Name, ToFsName as _,
    traits::{Listener as _, Stream as _, StreamCommon as _},
};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

pub const CONFIG_HOME: &str = "XDG_CONFIG_HOME";
pub const CACHE_HOME: &str = "XDG_CACHE_HOME";
pub const DATA_HOME: &str = "XDG_DATA_HOME";
pub const STATE_HOME: &str = "XDG_STATE_HOME";
pub const RUNTIME_DIR: &str = "XDG_RUNTIME_DIR";
pub const HOME: &str = "HOME";

pub fn config() -> Option<PathBuf> {
    resolve(CONFIG_HOME, ".config")
}

/// The directory holding `config.toml`, or `None` when no config root is set.
pub fn config_dir() -> Option<PathBuf> {
    config().map(|base| base.join("limpid"))
}

pub fn cache() -> Option<PathBuf> {
    resolve(CACHE_HOME, ".cache")
}

/// `$XDG_CACHE_HOME/limpid/math`, else `~/.cache/limpid/math`.
pub fn math() -> Option<PathBuf> {
    Some(cache()?.join("limpid").join("math"))
}

pub fn data() -> Option<PathBuf> {
    resolve(DATA_HOME, ".local/share")
}

pub fn runtime() -> Option<PathBuf> {
    nonempty(env::var_os(RUNTIME_DIR)).map(PathBuf::from)
}

pub fn home() -> Option<PathBuf> {
    nonempty(env::var_os(HOME)).map(PathBuf::from)
}

fn resolve(variable: &str, fallback: &str) -> Option<PathBuf> {
    nonempty(env::var_os(variable))
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(fallback)))
}

fn nonempty(value: Option<OsString>) -> Option<OsString> {
    value.filter(|value| !value.is_empty())
}

pub fn detached(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.process_group(0);
    command
}

pub fn shell(script: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(script);
    command
}

pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

pub fn find_executable(path: &Path) -> Option<PathBuf> {
    is_executable(path).then(|| path.to_path_buf())
}

pub fn create_private(path: impl AsRef<Path>) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

pub type Stream = interprocess::local_socket::Stream;

pub struct Listener {
    listener: interprocess::local_socket::Listener,
}

pub struct Incoming<'a> {
    listener: &'a Listener,
}

impl std::fmt::Debug for Listener {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.listener.fmt(formatter)
    }
}

impl Listener {
    pub fn accept(&self) -> io::Result<Stream> {
        loop {
            let stream = self.listener.accept()?;
            if same_user(&stream) {
                return Ok(stream);
            }
        }
    }

    pub fn incoming(&self) -> Incoming<'_> {
        Incoming { listener: self }
    }
}

impl Iterator for Incoming<'_> {
    type Item = io::Result<Stream>;

    fn next(&mut self) -> Option<Self::Item> {
        Some(self.listener.accept())
    }
}

pub fn address(path: &Path) -> io::Result<Name<'static>> {
    path.to_path_buf().to_fs_name::<GenericFilePath>()
}

pub fn connect(path: &Path) -> io::Result<Stream> {
    ConnectOptions::new().name(address(path)?).connect_sync()
}

pub fn bind(path: &Path) -> io::Result<Listener> {
    if path.exists() {
        if connect(path).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                format!("already running at {}", path.display()),
            ));
        }
        fs::remove_file(path)?;
    }
    let listener = ListenerOptions::new()
        .name(address(path)?)
        .reclaim_name(false)
        .create_sync()?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(Listener { listener })
}

pub fn set_read_timeout(stream: &Stream, timeout: Option<Duration>) -> io::Result<()> {
    stream.set_recv_timeout(timeout)
}

pub fn set_write_timeout(stream: &Stream, timeout: Option<Duration>) -> io::Result<()> {
    stream.set_send_timeout(timeout)
}

fn same_user(stream: &Stream) -> bool {
    stream
        .peer_creds()
        .map(|credentials| credentials.euid() == Some(unsafe { libc::geteuid() }))
        .unwrap_or(false)
}

pub fn copy_to_clipboard(text: impl AsRef<str>) -> Result<(), String> {
    let mut command = copy_command();
    let program = command.get_program().to_string_lossy().into_owned();
    let errors = PrivateTemp::new("limpid-clipboard")?;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::from(
            errors
                .file
                .try_clone()
                .map_err(|error| format!("{program}: {error}"))?,
        ))
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    child
        .stdin
        .take()
        .ok_or_else(|| format!("{program}: no stdin"))?
        .write_all(text.as_ref().as_bytes())
        .map_err(|error| format!("{program}: {error}"))?;
    let status = child
        .wait()
        .map_err(|error| format!("{program}: {error}"))?;
    if !status.success() {
        let stderr = fs::read_to_string(&errors.path).unwrap_or_default();
        let reason = stderr.trim();
        return Err(if reason.is_empty() {
            format!("{program}: {status}")
        } else {
            format!("{program}: {reason}")
        });
    }
    Ok(())
}

/// How long a paste waits for the clipboard owner before giving up, so a
/// stuck `wl-paste` cannot freeze the window.
pub const CLIPBOARD_TIMEOUT: Duration = Duration::from_millis(1500);

/// Run `program` and return its stdout, killing it after `timeout`.
pub fn read_clipboard() -> Result<String, String> {
    let mut command = read_command();
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() > CLIPBOARD_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{program}: timed out"));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let bytes = reader
        .join()
        .map_err(|_| format!("{program}: reader panicked"))?
        .map_err(|error| format!("{program}: {error}"))?;
    if !status.success() {
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_string(&mut stderr);
        }
        let reason = stderr.trim();
        return Err(if reason.is_empty() {
            format!("{program}: {status}")
        } else {
            format!("{program}: {reason}")
        });
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn copy_command() -> Command {
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        Command::new("wl-copy")
    } else {
        let mut command = Command::new("xclip");
        command.args(["-selection", "clipboard"]);
        command
    }
}

fn read_command() -> Command {
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        let mut command = Command::new("wl-paste");
        command.arg("--no-newline");
        command
    } else {
        let mut command = Command::new("xclip");
        command.args(["-selection", "clipboard", "-o"]);
        command
    }
}

struct PrivateTemp {
    path: PathBuf,
    file: File,
}

impl PrivateTemp {
    fn new(prefix: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..100 {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                env::temp_dir().join(format!("{prefix}-{}-{serial}.stderr", std::process::id()));
            match create_private(&path) {
                Ok(file) => return Ok(Self { path, file }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("{}: {error}", path.display())),
            }
        }
        Err("could not reserve clipboard stderr file".into())
    }
}

impl Drop for PrivateTemp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    static SERIAL: Mutex<()> = Mutex::new(());
    const NAMES: [&str; 6] = [
        CONFIG_HOME,
        CACHE_HOME,
        DATA_HOME,
        STATE_HOME,
        RUNTIME_DIR,
        HOME,
    ];

    fn serial() -> MutexGuard<'static, ()> {
        SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    struct Env {
        saved: Vec<(&'static str, Option<OsString>)>,
    }

    impl Env {
        fn new() -> Self {
            let saved = NAMES
                .into_iter()
                .map(|name| (name, env::var_os(name)))
                .collect();
            for name in NAMES {
                unsafe { env::remove_var(name) };
            }
            Self { saved }
        }

        fn set(&self, name: &str, value: &str) {
            unsafe { env::set_var(name, value) };
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            for (name, value) in &self.saved {
                match value {
                    Some(value) => unsafe { env::set_var(name, value) },
                    None => unsafe { env::remove_var(name) },
                }
            }
        }
    }

    #[test]
    fn should_prefer_the_xdg_variable_when_it_is_set() {
        let _guard = serial();
        let env = Env::new();
        env.set(HOME, "/tmp/home");
        env.set(CONFIG_HOME, "/tmp/config");
        env.set(CACHE_HOME, "/tmp/cache");
        env.set(DATA_HOME, "/tmp/data");
        env.set(RUNTIME_DIR, "/tmp/runtime");
        assert_eq!(config(), Some(PathBuf::from("/tmp/config")));
        assert_eq!(cache(), Some(PathBuf::from("/tmp/cache")));
        assert_eq!(data(), Some(PathBuf::from("/tmp/data")));
        assert_eq!(runtime(), Some(PathBuf::from("/tmp/runtime")));
    }

    #[test]
    fn should_fall_back_to_home_when_the_xdg_variable_is_unset_or_empty() {
        let _guard = serial();
        let env = Env::new();
        env.set(HOME, "/tmp/home");
        assert_eq!(config(), Some(PathBuf::from("/tmp/home/.config")));
        assert_eq!(cache(), Some(PathBuf::from("/tmp/home/.cache")));
        assert_eq!(data(), Some(PathBuf::from("/tmp/home/.local/share")));
        env.set(CONFIG_HOME, "");
        env.set(CACHE_HOME, "");
        env.set(DATA_HOME, "");
        assert_eq!(config(), Some(PathBuf::from("/tmp/home/.config")));
        assert_eq!(cache(), Some(PathBuf::from("/tmp/home/.cache")));
        assert_eq!(data(), Some(PathBuf::from("/tmp/home/.local/share")));
    }

    #[test]
    fn should_return_none_when_neither_variable_is_set() {
        let _guard = serial();
        let _env = Env::new();
        assert_eq!(config(), None);
        assert_eq!(cache(), None);
        assert_eq!(data(), None);
        assert_eq!(runtime(), None);
        assert_eq!(home(), None);
    }

    fn process_group_of(pid: u32) -> u32 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let after_name = stat.rsplit_once(')').unwrap().1;
        after_name
            .split_whitespace()
            .nth(2)
            .unwrap()
            .parse()
            .unwrap()
    }

    #[test]
    fn should_lead_its_own_process_group_when_detached() {
        let mut child = detached("sleep").arg("5").spawn().unwrap();
        let child_group = process_group_of(child.id());
        let own_group = process_group_of(std::process::id());
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(child_group, child.id());
        assert_ne!(child_group, own_group);
    }

    #[test]
    fn should_run_the_script_through_sh() {
        let output = shell("printf 'hello'").output().unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), "hello");
    }

    #[test]
    fn should_create_a_private_file() {
        let dir = std::env::temp_dir().join(format!("limpid-private-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("private");
        let _file = create_private(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(create_private(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    struct ClipboardEnv {
        saved: Vec<(&'static str, Option<OsString>)>,
    }

    impl ClipboardEnv {
        fn new() -> Self {
            let names = ["PATH", "WAYLAND_DISPLAY", "LIMPID_TEST_CLIPBOARD"];
            let saved = names
                .into_iter()
                .map(|name| (name, env::var_os(name)))
                .collect();
            Self { saved }
        }

        fn set(&self, name: &str, value: &str) {
            unsafe { env::set_var(name, value) };
        }
    }

    impl Drop for ClipboardEnv {
        fn drop(&mut self) {
            for (name, value) in &self.saved {
                match value {
                    Some(value) => unsafe { env::set_var(name, value) },
                    None => unsafe { env::remove_var(name) },
                }
            }
        }
    }

    #[test]
    fn should_copy_and_read_through_the_wayland_clipboard() {
        let _guard = serial();
        let _env = ClipboardEnv::new();
        let dir = std::env::temp_dir().join(format!("limpid-clipboard-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clipboard = dir.join("clipboard");
        for (name, body) in [
            ("wl-copy", "cat > \"$LIMPID_TEST_CLIPBOARD\""),
            ("wl-paste", "cat \"$LIMPID_TEST_CLIPBOARD\""),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let path = env::var("PATH").unwrap_or_default();
        _env.set("PATH", &format!("{}:{path}", dir.display()));
        _env.set("WAYLAND_DISPLAY", "limpid-test");
        _env.set("LIMPID_TEST_CLIPBOARD", &clipboard.to_string_lossy());
        copy_to_clipboard("hello\nworld\n").unwrap();
        assert_eq!(read_clipboard().unwrap(), "hello\nworld\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
