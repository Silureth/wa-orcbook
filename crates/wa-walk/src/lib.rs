//! Walk maps (`WMAP`) and, to come, the FreeWalk walker.
//! See `docs/walking.md`.

mod wmap;

pub use wmap::{Portal, WalkMap};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("walk map truncated")]
    Truncated,
    #[error("walk map is malformed: {0}")]
    Malformed(&'static str),
}
