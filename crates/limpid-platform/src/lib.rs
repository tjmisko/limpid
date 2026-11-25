#[cfg(unix)]
mod unix;

#[cfg(unix)]
pub use unix::{copy_to_clipboard, create_private, detached, read_clipboard, shell};

#[cfg(unix)]
pub mod dirs {
    pub use super::unix::*;
}

#[cfg(unix)]
pub mod launch {
    pub use super::unix::{detached, shell};
}

#[cfg(unix)]
pub mod clipboard {
    pub use super::unix::{CLIPBOARD_TIMEOUT, copy_to_clipboard, read_clipboard};
}

#[cfg(unix)]
pub mod files {
    pub use super::unix::create_private;
}

#[cfg(unix)]
pub mod ipc {
    pub use super::unix::{
        Incoming, Listener, Stream, address, bind, connect, set_read_timeout, set_write_timeout,
    };
}
