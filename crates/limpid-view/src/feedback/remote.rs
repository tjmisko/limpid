#[cfg(unix)]
pub use limpid_bridge::bridge_push::{PUSH_WAIT, PushReply, PushRequest, request_push};

#[cfg(not(unix))]
mod unsupported {
    use std::path::Path;
    use std::time::Duration;

    pub const PUSH_WAIT: Duration = Duration::from_secs(30);

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PushRequest {
        pub instance: String,
        pub page_id: String,
        pub submit: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PushReply {
        pub submission: Option<Submission>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Submission;

    impl PushReply {
        pub fn submitted(&self) -> bool {
            false
        }

        pub fn describe(&self) -> String {
            "Saved locally only, not on the remote: the bridge is not available on this platform"
                .into()
        }
    }

    pub fn request_push(_socket: &Path, _request: &PushRequest, _wait: Duration) -> PushReply {
        PushReply { submission: None }
    }
}

#[cfg(not(unix))]
pub use unsupported::{PUSH_WAIT, PushReply, PushRequest, request_push};
