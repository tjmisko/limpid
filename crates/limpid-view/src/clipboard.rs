use std::path::PathBuf;

/// Where yanked text goes.
pub trait Clipboard {
    fn copy(&mut self, text: &str) -> Result<(), String>;
}

/// Pipes the text into `reply.command`, as a reply is delivered.
pub struct ReplyCommand {
    pub command: String,
    pub source: Option<PathBuf>,
}

impl Clipboard for ReplyCommand {
    fn copy(&mut self, text: &str) -> Result<(), String> {
        limpid_core::replies::deliver_reply(
            &self.command,
            text,
            "file",
            None,
            self.source.as_deref(),
            None,
        )
        .map_err(|error| error.to_string())
    }
}

/// The desktop clipboard, independent of the configured feedback command.
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn copy(&mut self, text: &str) -> Result<(), String> {
        limpid_platform::copy_to_clipboard(text)
    }
}

/// Where pasted text comes from.
pub trait Paste {
    fn paste(&mut self) -> Result<String, String>;
}

pub trait ReadWrite: Clipboard + Paste {}

impl<T: Clipboard + Paste> ReadWrite for T {}

impl Paste for SystemClipboard {
    fn paste(&mut self) -> Result<String, String> {
        limpid_platform::read_clipboard()
    }
}

/// A clipboard that is not there. Pages built without one fail loudly rather
/// than run a command nobody configured.
pub struct NoClipboard;

impl Clipboard for NoClipboard {
    fn copy(&mut self, _text: &str) -> Result<(), String> {
        Err("no clipboard command configured".into())
    }
}

impl Paste for NoClipboard {
    fn paste(&mut self) -> Result<String, String> {
        Err("no clipboard to paste from".into())
    }
}
