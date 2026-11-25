use interprocess::local_socket::{
    ConnectOptions, GenericNamespaced, ListenerOptions, Name, ToNsName as _,
    traits::{Listener as _, Stream as _},
};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

pub const CONFIG_HOME: &str = "APPDATA";
pub const CACHE_HOME: &str = "LOCALAPPDATA";
pub const DATA_HOME: &str = "LOCALAPPDATA";
pub const STATE_HOME: &str = "LOCALAPPDATA";
pub const RUNTIME_DIR: &str = "TEMP";
pub const HOME: &str = "USERPROFILE";

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

pub fn config() -> Option<PathBuf> {
    resolve(CONFIG_HOME, "AppData/Roaming")
}

pub fn config_dir() -> Option<PathBuf> {
    config().map(|base| base.join("limpid"))
}

pub fn cache() -> Option<PathBuf> {
    resolve(CACHE_HOME, "AppData/Local")
}

pub fn math() -> Option<PathBuf> {
    Some(cache()?.join("limpid").join("math"))
}

pub fn data() -> Option<PathBuf> {
    resolve(DATA_HOME, "AppData/Local")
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
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    command
}

pub fn shell(script: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new("cmd");
    command.arg("/C").arg(script);
    command
}

pub fn create_private(path: impl AsRef<Path>) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

pub fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some(extension) = path.extension().and_then(OsStr::to_str) else {
        return false;
    };
    let extensions = env::var_os("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
    extensions.to_string_lossy().split(';').any(|candidate| {
        candidate
            .trim_start_matches('.')
            .eq_ignore_ascii_case(extension)
    })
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
        self.listener.accept()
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
    let mut name = String::from("limpid-");
    for byte in path.to_string_lossy().bytes() {
        use std::fmt::Write as _;
        let _ = write!(name, "{byte:02x}");
    }
    name.to_ns_name::<GenericNamespaced>()
}

pub fn connect(path: &Path) -> io::Result<Stream> {
    ConnectOptions::new().name(address(path)?).connect_sync()
}

pub fn bind(path: &Path) -> io::Result<Listener> {
    let listener = ListenerOptions::new().name(address(path)?).create_sync()?;
    Ok(Listener { listener })
}

pub fn set_read_timeout(stream: &Stream, timeout: Option<Duration>) -> io::Result<()> {
    stream.set_recv_timeout(timeout)
}

pub fn set_write_timeout(stream: &Stream, timeout: Option<Duration>) -> io::Result<()> {
    stream.set_send_timeout(timeout)
}

pub fn copy_to_clipboard(text: impl AsRef<str>) -> Result<(), String> {
    let mut child = Command::new("powershell")
        .args(["-NoProfile", "-Command", "$input | Set-Clipboard"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("powershell: {error}"))?;
    child
        .stdin
        .take()
        .ok_or_else(|| "powershell: no stdin".to_owned())?
        .write_all(text.as_ref().as_bytes())
        .map_err(|error| format!("powershell: {error}"))?;
    let output = child
        .wait_with_output()
        .map_err(|error| format!("powershell: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "powershell: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

pub const CLIPBOARD_TIMEOUT: Duration = Duration::from_millis(1500);

pub fn read_clipboard() -> Result<String, String> {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-Clipboard"])
        .output()
        .map_err(|error| format!("powershell: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "powershell: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if text.ends_with("\r\n") {
        text.truncate(text.len() - 2);
    }
    Ok(text)
}
