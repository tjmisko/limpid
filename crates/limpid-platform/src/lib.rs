#[cfg(unix)]
mod unix;

#[cfg(unix)]
pub mod dirs {
    pub use super::unix::*;
}
