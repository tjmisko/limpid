use interprocess::{
    ConnectWaitMode,
    local_socket::{GenericFilePath, GenericNamespaced, Name, ToFsName as _, ToNsName as _},
    os::windows::{
        named_pipe::{PipeListener, PipeListenerOptions, pipe_mode},
        security_descriptor::{
            AsSecurityDescriptorExt as _, BorrowedSecurityDescriptor, SecurityDescriptor,
        },
    },
};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::File,
    io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    },
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
            OpenClipboard, SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
};

pub const CONFIG_HOME: &str = "APPDATA";
pub const CACHE_HOME: &str = "LOCALAPPDATA";
pub const DATA_HOME: &str = "LOCALAPPDATA";
pub const STATE_HOME: &str = "LOCALAPPDATA";
pub const RUNTIME_DIR: &str = "TEMP";
pub const HOME: &str = "USERPROFILE";

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CF_UNICODETEXT: u32 = 13;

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

/// Where sockets live: the runtime directory, which Windows always sets.
pub fn runtime_dir() -> Result<PathBuf, String> {
    runtime().ok_or_else(|| format!("{RUNTIME_DIR} is required"))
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
    path.is_file() && has_executable_extension(path)
}

pub fn find_executable(path: &Path) -> Option<PathBuf> {
    if is_executable(path) {
        return Some(path.to_path_buf());
    }
    if path.extension().is_some() {
        return None;
    }
    pathext().split(';').find_map(|extension| {
        let candidate = path.with_extension(extension.trim_start_matches('.'));
        is_executable(&candidate).then_some(candidate)
    })
}

fn has_executable_extension(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(OsStr::to_str) else {
        return false;
    };
    pathext().split(';').any(|candidate| {
        candidate
            .trim_start_matches('.')
            .eq_ignore_ascii_case(extension)
    })
}

fn pathext() -> String {
    nonempty(env::var_os("PATHEXT"))
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into())
}

pub type Stream = interprocess::os::windows::named_pipe::DuplexPipeStream<pipe_mode::Bytes>;

pub struct Listener {
    listener: PipeListener<pipe_mode::Bytes, pipe_mode::Bytes>,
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
    if is_pipe(path) {
        return path.to_path_buf().to_fs_name::<GenericFilePath>();
    }
    let mut name = String::from("limpid-");
    for byte in path.to_string_lossy().bytes() {
        use std::fmt::Write as _;
        let _ = write!(name, "{byte:02x}");
    }
    name.to_ns_name::<GenericNamespaced>()
}

fn is_pipe(path: &Path) -> bool {
    path.to_string_lossy().starts_with(r"\\.\pipe\")
}

fn pipe_path(path: &Path) -> String {
    if is_pipe(path) {
        return path.to_string_lossy().into_owned();
    }
    let mut name = String::from(r"\\.\pipe\limpid-");
    for byte in path.to_string_lossy().bytes() {
        use std::fmt::Write as _;
        let _ = write!(name, "{byte:02x}");
    }
    name
}

pub fn connect(path: &Path) -> io::Result<Stream> {
    let name = pipe_path(path);
    Stream::connect_by_path_with_wait_mode(
        Path::new(&name),
        ConnectWaitMode::Timeout(Duration::ZERO),
    )
}

pub fn bind(path: &Path) -> io::Result<Listener> {
    if connect(path).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("already running at {}", path.display()),
        ));
    }
    let name = pipe_path(path);
    let listener = PipeListenerOptions::new()
        .path(Path::new(&name))
        .security_descriptor(Some(owner_only()?))
        .create_duplex::<pipe_mode::Bytes>()?;
    Ok(Listener { listener })
}

fn owner_only() -> io::Result<SecurityDescriptor> {
    let descriptor: Vec<u16> = "D:P(A;;GA;;;OW)(A;;GA;;;SY)(A;;GA;;;BA)\0"
        .encode_utf16()
        .collect();
    let mut raw = std::ptr::null_mut();
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            descriptor.as_ptr(),
            SDDL_REVISION_1,
            &mut raw,
            std::ptr::null_mut(),
        )
    };
    if converted == 0 {
        return Err(io::Error::last_os_error());
    }
    let owned = unsafe { BorrowedSecurityDescriptor::from_ptr(raw).to_owned_sd() };
    unsafe { LocalFree(raw) };
    owned
}

pub fn set_read_timeout(_stream: &Stream, _timeout: Option<Duration>) -> io::Result<()> {
    Ok(())
}

pub fn set_write_timeout(_stream: &Stream, _timeout: Option<Duration>) -> io::Result<()> {
    Ok(())
}

pub(crate) fn native_copy(text: &str) -> Result<(), String> {
    let mut text: Vec<u16> = text.encode_utf16().collect();
    text.push(0);
    let bytes = text.len() * size_of::<u16>();
    let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
    if handle.is_null() {
        return Err(format!("GlobalAlloc: {}", io::Error::last_os_error()));
    }
    let pointer = unsafe { GlobalLock(handle) };
    if pointer.is_null() {
        let error = io::Error::last_os_error();
        unsafe { windows_sys::Win32::Foundation::GlobalFree(handle) };
        return Err(format!("GlobalLock: {error}"));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), pointer.cast::<u16>(), text.len());
        GlobalUnlock(handle);
    }
    let _clipboard = Clipboard::open()?;
    if unsafe { EmptyClipboard() } == 0 {
        let error = io::Error::last_os_error();
        unsafe { windows_sys::Win32::Foundation::GlobalFree(handle) };
        return Err(format!("EmptyClipboard: {error}"));
    }
    if unsafe { SetClipboardData(CF_UNICODETEXT, handle) }.is_null() {
        let error = io::Error::last_os_error();
        unsafe { windows_sys::Win32::Foundation::GlobalFree(handle) };
        return Err(format!("SetClipboardData: {error}"));
    }
    Ok(())
}

/// Run a configured clipboard command with `text` on stdin.
pub(crate) fn pipe_into(mut command: Command, text: &str) -> Result<(), String> {
    use std::io::Write;
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    let written = child
        .stdin
        .take()
        .ok_or_else(|| format!("{program}: no stdin"))?
        .write_all(text.as_bytes());
    // A command that exits without reading closes the pipe; its exit status
    // and stderr explain why better than the broken pipe does.
    if let Err(error) = written
        && error.kind() != std::io::ErrorKind::BrokenPipe
    {
        return Err(format!("{program}: {error}"));
    }
    let status = child
        .wait()
        .map_err(|error| format!("{program}: {error}"))?;
    if !status.success() {
        return Err(format!("{program}: {status}"));
    }
    Ok(())
}

pub(crate) fn native_read() -> Result<String, String> {
    let _clipboard = Clipboard::open()?;
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } == 0 {
        return Ok(String::new());
    }
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
    if handle.is_null() {
        return Err(format!("GetClipboardData: {}", io::Error::last_os_error()));
    }
    let pointer = unsafe { GlobalLock(handle) };
    if pointer.is_null() {
        return Err(format!("GlobalLock: {}", io::Error::last_os_error()));
    }
    let mut length = 0;
    unsafe {
        while *pointer.cast::<u16>().add(length) != 0 {
            length += 1;
        }
    }
    let text = unsafe { std::slice::from_raw_parts(pointer.cast::<u16>(), length) };
    let text = String::from_utf16_lossy(text);
    unsafe { GlobalUnlock(handle) };
    Ok(text)
}

struct Clipboard;

impl Clipboard {
    fn open() -> Result<Self, String> {
        let started = Instant::now();
        loop {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Ok(Self);
            }
            let error = io::Error::last_os_error();
            if started.elapsed() >= crate::clipboard::CLIPBOARD_TIMEOUT {
                return Err(format!("OpenClipboard: {error}"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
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
        fn new(names: &[&'static str]) -> Self {
            let saved = names
                .iter()
                .map(|name| (*name, env::var_os(name)))
                .collect();
            for name in names {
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
    fn should_prefer_the_windows_known_folders() {
        let _guard = serial();
        let env = Env::new(&NAMES);
        env.set(HOME, r"C:\Users\test");
        env.set(CONFIG_HOME, r"C:\Users\test\AppData\Roaming");
        env.set(CACHE_HOME, r"C:\Users\test\AppData\Local");
        env.set(DATA_HOME, r"C:\Users\test\AppData\Local");
        env.set(RUNTIME_DIR, r"C:\Temp");
        assert_eq!(
            config(),
            Some(PathBuf::from(r"C:\Users\test\AppData\Roaming"))
        );
        assert_eq!(cache(), Some(PathBuf::from(r"C:\Users\test\AppData\Local")));
        assert_eq!(data(), Some(PathBuf::from(r"C:\Users\test\AppData\Local")));
        assert_eq!(runtime(), Some(PathBuf::from(r"C:\Temp")));
    }

    #[test]
    fn should_fall_back_to_the_profile_when_a_known_folder_is_unset() {
        let _guard = serial();
        let env = Env::new(&NAMES);
        env.set(HOME, r"C:\Users\test");
        assert_eq!(
            config(),
            Some(PathBuf::from(r"C:\Users\test\AppData\Roaming"))
        );
        assert_eq!(cache(), Some(PathBuf::from(r"C:\Users\test\AppData\Local")));
        assert_eq!(data(), Some(PathBuf::from(r"C:\Users\test\AppData\Local")));
    }

    #[test]
    fn should_keep_a_pipe_name_and_encode_a_path() {
        assert_eq!(
            pipe_path(Path::new(r"\\.\pipe\limpid-agent")),
            r"\\.\pipe\limpid-agent"
        );
        assert!(pipe_path(Path::new(r"C:\Temp\limpid.sock")).starts_with(r"\\.\pipe\limpid-"));
    }

    #[test]
    fn should_try_pathext_when_finding_a_binary() {
        let _guard = serial();
        let env = Env::new(&["PATHEXT"]);
        env.set("PATHEXT", ".COM;.EXE");
        let dir = env::temp_dir().join(format!("limpid-pathext-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let binary = dir.join("tool.EXE");
        std::fs::write(&binary, b"").unwrap();
        assert_eq!(find_executable(&dir.join("tool")), Some(binary));
        assert_eq!(
            find_executable(&dir.join("tool.EXE")),
            Some(dir.join("tool.EXE"))
        );
        assert_eq!(find_executable(&dir.join("missing")), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
