#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::{copy_to_clipboard, create_private, detached, read_clipboard, shell};
#[cfg(windows)]
pub use windows::{copy_to_clipboard, create_private, detached, read_clipboard, shell};

#[cfg(unix)]
pub mod dirs {
    pub use super::unix::*;
}

#[cfg(windows)]
pub mod dirs {
    pub use super::windows::*;
}

#[cfg(unix)]
pub mod launch {
    pub use super::unix::{detached, shell};
}

#[cfg(windows)]
pub mod launch {
    pub use super::windows::{detached, shell};
}

#[cfg(unix)]
pub mod clipboard {
    pub use super::unix::{CLIPBOARD_TIMEOUT, copy_to_clipboard, read_clipboard};
}

#[cfg(windows)]
pub mod clipboard {
    pub use super::windows::{CLIPBOARD_TIMEOUT, copy_to_clipboard, read_clipboard};
}

#[cfg(unix)]
pub mod files {
    pub use super::unix::{create_private, find_executable, is_executable};
}

#[cfg(windows)]
pub mod files {
    pub use super::windows::{create_private, find_executable, is_executable};
}

#[cfg(unix)]
pub mod ipc {
    pub use super::unix::{
        Incoming, Listener, Stream, address, bind, connect, set_read_timeout, set_write_timeout,
    };
}

#[cfg(windows)]
pub mod ipc {
    pub use super::windows::{
        Incoming, Listener, Stream, address, bind, connect, set_read_timeout, set_write_timeout,
    };
}
