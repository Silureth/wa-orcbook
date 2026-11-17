use crate::Tag;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("not an LBRC container (magic was {0:02x?})")]
    BadMagic([u8; 4]),

    #[error("unexpected end of data: needed {need} bytes at offset {at:#x}, file is {len:#x} bytes")]
    Truncated { at: usize, need: usize, len: usize },

    #[error("{tag} entry {id:#06x}: payload {start:#x}..{end:#x} lies outside the file ({len:#x} bytes)")]
    EntryOutOfBounds { tag: Tag, id: u16, start: usize, end: usize, len: usize },

    #[error("directory at {at:#x}: section {tag} has no terminating zero record before {limit:#x}")]
    UnterminatedSection { at: usize, tag: Tag, limit: usize },

    #[error("directories nested deeper than {0} levels")]
    TooDeep(usize),

    #[error("symbol table: {0}")]
    BadSymbolTable(String),
}
