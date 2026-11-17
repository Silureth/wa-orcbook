//! Reader for the `LBRC` resource containers (`W4/WarcrNNN/*.rsc`) used by the
//! Animation Magic engine behind *Warcraft Adventures: Lord of the Clans*.
//!
//! Everything here was reverse-engineered from the data files and checked
//! against all 114 containers in the leaked build. See `docs/rsc-format.md`
//! in the workspace root for the byte-level description.

mod archive;
mod bytes;
mod error;
mod symbols;
mod tag;
pub mod text;

pub use archive::{Archive, Directory, DirectoryHeader, Entry, EntryPath, FileHeader, Issue, PathPart, Section};
pub use error::{Error, Result};
pub use symbols::{Symbol, SymbolGroup, SymbolTable};
pub use tag::Tag;
