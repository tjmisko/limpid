pub mod clipboard;
mod unix;

pub use clipboard::{copy as copy_to_clipboard, paste as read_clipboard};
pub use unix::{create_private, detached, shell};

pub mod dirs {
    pub use super::unix::*;
}

pub mod launch {
    pub use super::unix::{detached, shell};
}

pub mod files {
    pub use super::unix::{create_private, find_executable, is_executable};
}

pub mod ipc {
    pub use super::unix::{
        Incoming, Listener, Stream, address, bind, connect, set_read_timeout, set_write_timeout,
    };
}
