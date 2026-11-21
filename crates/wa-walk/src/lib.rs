//! Walk maps (`WMAP`) and the FreeWalk walker.
//! See `docs/walking.md`.

mod walker;
mod wmap;

pub use walker::{Command, Walker};
pub use wmap::{Portal, WalkMap};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("walk map truncated")]
    Truncated,
    #[error("walk map is malformed: {0}")]
    Malformed(&'static str),
}
