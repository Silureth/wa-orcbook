//! Palettes (`CTBL`) and bitmaps (`BMAP`) of Warcraft Adventures.
//!
//! Reverse-engineered from `Play44.dll` (bitmap loader at 0x10014C30,
//! decompressor at 0x100108F0) and verified by decoding all 125,189 bitmaps
//! in the game data. See `docs/graphics-format.md`.

mod bitmap;
mod font;
pub mod lzss;
mod palette;
mod shading;

pub use bitmap::{Bitmap, BitmapHeader, Method, SHOW_THROUGH, TRANSPARENT, is_drawn};
pub use font::{Font, Glyph};
pub use palette::Palette;
pub use shading::{ShadingTable, shading_slot};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("data truncated")]
    Truncated,
    #[error("compressed data ends unexpectedly")]
    LzssTruncated,
    #[error("compressed data refers back before the start of the output")]
    LzssBadDistance,
    #[error("compressed data expands past {0} bytes")]
    LzssTooLong(usize),
    #[error("compression method {0} is supported by the engine but unused by the game data, so not implemented")]
    UnsupportedMethod(u8),
    #[error("decoded size {got} does not match the expected {expected}")]
    SizeMismatch { expected: usize, got: usize },
    #[error("sprite data is malformed: {0}")]
    BadSprite(&'static str),
    #[error("palette is malformed")]
    BadPalette,
    #[error("font is malformed: {0}")]
    BadFont(&'static str),
    #[error("shading table is malformed")]
    BadShadingTable,
}
