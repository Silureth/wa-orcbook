//! `UFI1` bitmap fonts ("AMIF1.0").
//!
//! ```text
//! "AMIF1.0\0"
//! u16 count
//! u8  line height
//! i8  depth          −3 in every game font (palette glyphs; see below)
//! u8  0xFF
//! count × {
//!     u16 code       8-bit character code (1..=255 in the game fonts)
//!     u8  w, h       glyph bitmap size
//!     i8  a          left bearing: the bitmap starts a pixels after the pen
//!     i8  b          right bearing: the pen advances by w + a + b
//!     i8  c          the bitmap's bottom edge sits c pixels below the
//!                    line's top + line height (a baseline offset)
//!     u8  pad
//!     u32 size
//!     size bytes     method-4 sprite tokens (uncompressed), rows top-down
//! }
//! ~2 KB of editor metadata (ignored)
//! ```
//!
//! The glyph sprites use a 3-entry local palette `[0, fill, outline]`; the
//! engine can override entries 1 and 2 per font slot, but the game never
//! does. Index 0 is transparent; every other index, 255 included, is drawn.
//! Play44 also reads "KARF1.0" fonts (bit masks or alpha) that the game
//! does not ship. See `docs/sprite-engine.md`.

use std::collections::HashMap;

use crate::{Error, Result, bitmap::decode_sprite};

const MAGIC: &[u8; 8] = b"AMIF1.0\0";

#[derive(Debug, Clone)]
pub struct Glyph {
    pub code: u16,
    pub width: u8,
    pub height: u8,
    pub a: i8,
    pub b: i8,
    pub c: i8,
    /// Global palette indices, top-down, `width × height`; 0 = transparent.
    pub pixels: Vec<u8>,
}

impl Glyph {
    /// How far the pen moves after this glyph.
    pub fn advance(&self) -> i32 {
        self.width as i32 + self.a as i32 + self.b as i32
    }
}

#[derive(Debug, Clone)]
pub struct Font {
    pub line_height: u8,
    pub depth: i8,
    glyphs: HashMap<u16, Glyph>,
}

impl Font {
    pub fn parse(bytes: &[u8]) -> Result<Font> {
        if bytes.get(..8) != Some(MAGIC) {
            return Err(Error::BadFont("not an AMIF1.0 font"));
        }
        let head = bytes.get(8..13).ok_or(Error::Truncated)?;
        let count = u16::from_le_bytes([head[0], head[1]]) as usize;
        let (line_height, depth) = (head[2], head[3] as i8);
        let mut p = 13;
        let mut glyphs = HashMap::with_capacity(count);
        for _ in 0..count {
            let g = bytes.get(p..p + 12).ok_or(Error::Truncated)?;
            let size = u32::from_le_bytes([g[8], g[9], g[10], g[11]]) as usize;
            let (w, h) = (g[2], g[3]);
            p += 12;
            let data = bytes.get(p..p + size).ok_or(Error::Truncated)?;
            p += size;
            let pixels = if w == 0 || h == 0 { Vec::new() } else { decode_sprite(data, w as usize, h as usize)? };
            let code = u16::from_le_bytes([g[0], g[1]]);
            glyphs.insert(code, Glyph { code, width: w, height: h, a: g[4] as i8, b: g[5] as i8, c: g[6] as i8, pixels });
        }
        Ok(Font { line_height, depth, glyphs })
    }

    pub fn glyph(&self, code: u16) -> Option<&Glyph> {
        self.glyphs.get(&code)
    }

    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (code, w, h, [a, b, c], sprite data)
    type GlyphSpec<'a> = (u16, u8, u8, [i8; 3], &'a [u8]);

    fn font(glyphs: &[GlyphSpec]) -> Vec<u8> {
        let mut v = MAGIC.to_vec();
        v.extend((glyphs.len() as u16).to_le_bytes());
        v.extend([10, (-3i8) as u8, 0xFF]);
        for &(code, w, h, [a, b, c], data) in glyphs {
            v.extend(code.to_le_bytes());
            v.extend([w, h, a as u8, b as u8, c as u8, 0]);
            v.extend((data.len() as u32).to_le_bytes());
            v.extend(data);
        }
        v
    }

    #[test]
    fn parses_glyphs_and_metrics() {
        // 2×2 glyph: local palette [0, 7, 9]; rows "1 2" and "fill 0 with 0".
        let sprite = [3, 0, 7, 9, 2, 0, 2, 0, 1, 2, 0x80, 0];
        let bytes = font(&[(b'A' as u16, 2, 2, [1, -1, 3], &sprite), (b' ' as u16, 0, 0, [0, 4, 0], &[])]);
        let f = Font::parse(&bytes).unwrap();
        assert_eq!((f.line_height, f.depth, f.len()), (10, -3, 2));
        let a = f.glyph(b'A' as u16).unwrap();
        assert_eq!(a.pixels, [7, 9, 0, 0]);
        assert_eq!((a.advance(), a.c), (2, 3));
        assert_eq!(f.glyph(b' ' as u16).unwrap().advance(), 4);
        assert!(f.glyph(b'B' as u16).is_none());
    }

    #[test]
    fn rejects_other_formats() {
        assert!(matches!(Font::parse(b"KARF1.0\0\0\0\0\0\0"), Err(Error::BadFont(_))));
        assert_eq!(Font::parse(&font(&[])[..10]).unwrap_err(), Error::Truncated);
    }
}
