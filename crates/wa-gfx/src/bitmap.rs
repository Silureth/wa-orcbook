//! `BMAP` bitmaps.
//!
//! ```text
//! u8  method    0 raw, 4 sprite (LZSS + RLE), 5 LZSS
//! u8  flags     0x00, or 0x20..=0x2F (meaning not yet known)
//! u16 height
//! u16 width
//! u32 size      of the data that follows
//! data
//! ```
//!
//! All three methods store rows **bottom-up**, like Windows DIBs. This
//! module returns top-down images.
//!
//! Two palette indices are key colours that the engine's blitters never
//! draw: [`TRANSPARENT`] (0) leaves the destination untouched and
//! [`SHOW_THROUGH`] (255) copies the pixel from a second buffer (the
//! scene underneath). The palettes hold a light-grey placeholder in both
//! slots, which is why drawing them literally shows "white spots".
//!
//! Method 4 (sprites) decompresses (LZSS, after a u32 unpacked size) to:
//!
//! ```text
//! u8  n                 local palette size
//! n × u8                local palette: global palette indices
//! u16 table_bytes       = (height − 1) × 2
//! (height − 1) × u16    byte length of each row except the last
//! rows                  tokens, per row (sprite blitter at Play44.dll 0x1000E720):
//!     b < 0x80          one pixel of colour local[b]
//!     0x80|k n          n pixels of colour local[k]; n = 0 fills the rest of the row
//!     0xFF n bytes…     n raw global indices (handled by the engine, unused in the data)
//! ```
//!
//! Transparency comes from the colours, not the tokens: local[0] is 0 in
//! 98% of sprites, so `0x80 n` is effectively "skip n" and `0x80 0` "end
//! of row".

use crate::{Error, Palette, Result, lzss};

const HEADER_LEN: usize = 10;

/// Palette index the blitters skip.
pub const TRANSPARENT: u8 = 0;
/// Palette index the blitters replace with the pixel underneath.
pub const SHOW_THROUGH: u8 = 255;

/// Whether the engine draws this palette index at all.
pub fn is_drawn(index: u8) -> bool {
    index != TRANSPARENT && index != SHOW_THROUGH
}

/// Compression method (header byte 0). The engine also has handlers for
/// 1, 2, 3 and 6, but no bitmap in the game data uses them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Raw,
    Sprite,
    Lzss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitmapHeader {
    pub method: Method,
    pub flags: u8,
    pub width: u16,
    pub height: u16,
    pub data_size: u32,
}

impl BitmapHeader {
    pub fn parse(bytes: &[u8]) -> Result<BitmapHeader> {
        let h = bytes.get(..HEADER_LEN).ok_or(Error::Truncated)?;
        let method = match h[0] {
            0 => Method::Raw,
            4 => Method::Sprite,
            5 => Method::Lzss,
            m => return Err(Error::UnsupportedMethod(m)),
        };
        Ok(BitmapHeader {
            method,
            flags: h[1],
            height: u16::from_le_bytes([h[2], h[3]]),
            width: u16::from_le_bytes([h[4], h[5]]),
            data_size: u32::from_le_bytes([h[6], h[7], h[8], h[9]]),
        })
    }
}

/// A decoded 8-bit indexed image, top-down. Transparency is carried by the
/// key colours [`TRANSPARENT`] and [`SHOW_THROUGH`], as in the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    pub header: BitmapHeader,
    pub width: usize,
    pub height: usize,
    /// Global palette index per pixel.
    pub pixels: Vec<u8>,
}

impl Bitmap {
    pub fn decode(bytes: &[u8]) -> Result<Bitmap> {
        let header = BitmapHeader::parse(bytes)?;
        let (w, h) = (header.width as usize, header.height as usize);
        let data = bytes.get(HEADER_LEN..).ok_or(Error::Truncated)?;
        let area = w * h;

        let bottom_up = match header.method {
            Method::Raw => data.get(..area).ok_or(Error::Truncated)?.to_vec(),
            Method::Lzss => {
                let (out, _) = lzss::decompress(data, area)?;
                if out.len() != area {
                    return Err(Error::SizeMismatch { expected: area, got: out.len() });
                }
                out
            }
            Method::Sprite => {
                let unpacked = u32::from_le_bytes(data.get(..4).ok_or(Error::Truncated)?.try_into().unwrap()) as usize;
                let (out, _) = lzss::decompress(&data[4..], unpacked)?;
                if out.len() != unpacked {
                    return Err(Error::SizeMismatch { expected: unpacked, got: out.len() });
                }
                decode_sprite(&out, w, h)?
            }
        };

        Ok(Bitmap { header, width: w, height: h, pixels: flip_rows(&bottom_up, w) })
    }

    /// RGBA8, top-down; the key colours get alpha 0.
    pub fn to_rgba(&self, palette: &Palette) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        for &p in &self.pixels {
            let [r, g, b] = palette.rgb(p);
            out.extend([r, g, b, if is_drawn(p) { 255 } else { 0 }]);
        }
        out
    }
}

fn flip_rows<T: Clone>(data: &[T], width: usize) -> Vec<T> {
    if width == 0 {
        return Vec::new();
    }
    data.chunks_exact(width).rev().flatten().cloned().collect()
}

/// Expand the sprite row format into bottom-up pixels.
pub(crate) fn decode_sprite(data: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
    let bad = Error::BadSprite;
    let mut pixels = vec![TRANSPARENT; w * h];
    if h == 0 {
        return Ok(pixels);
    }

    let n = *data.first().ok_or(bad("empty"))? as usize;
    let local = data.get(1..1 + n).ok_or(bad("local palette truncated"))?;
    let mut p = 1 + n;
    let table_bytes = data.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or(bad("no row table"))?;
    if table_bytes != (h - 1) * 2 {
        return Err(bad("row table size does not match height"));
    }
    p += 2;
    let table = data.get(p..p + table_bytes).ok_or(bad("row table truncated"))?;
    p += table_bytes;

    let mut lengths: Vec<usize> = table.as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c) as usize).collect();
    let rest = data.len().checked_sub(p + lengths.iter().sum::<usize>()).ok_or(bad("rows overrun the data"))?;
    lengths.push(rest);

    let color = |k: usize| local.get(k).copied().ok_or(bad("colour outside local palette"));
    for (y, len) in lengths.into_iter().enumerate() {
        let row = &data[p..p + len];
        p += len;
        let line = &mut pixels[y * w..(y + 1) * w];
        let mut x = 0;
        let mut i = 0;
        while i < row.len() {
            let token = row[i];
            if token < 0x80 {
                *line.get_mut(x).ok_or(bad("row wider than image"))? = color(token as usize)?;
                x += 1;
                i += 1;
                continue;
            }
            let count = *row.get(i + 1).ok_or(bad("run token truncated"))? as usize;
            i += 2;
            if token == 0xFF {
                let raw = row.get(i..i + count).ok_or(bad("raw run truncated"))?;
                line.get_mut(x..x + count).ok_or(bad("row wider than image"))?.copy_from_slice(raw);
                i += count;
                x += count;
            } else {
                let count = if count == 0 { w - x.min(w) } else { count };
                line.get_mut(x..x + count).ok_or(bad("row wider than image"))?.fill(color((token & 0x7F) as usize)?);
                x += count;
            }
        }
        if x != w {
            return Err(bad("row does not cover the image width"));
        }
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lzss::tests::Enc;

    fn header(method: u8, flags: u8, h: u16, w: u16, size: usize) -> Vec<u8> {
        let mut v = vec![method, flags];
        v.extend(h.to_le_bytes());
        v.extend(w.to_le_bytes());
        v.extend((size as u32).to_le_bytes());
        v
    }

    fn literals(data: &[u8]) -> Vec<u8> {
        let mut e = Enc::new();
        for &b in data {
            e.literal(b);
        }
        e.finish()
    }

    #[test]
    fn raw_is_flipped_to_top_down() {
        let mut b = header(0, 0, 2, 3, 6);
        b.extend([1, 2, 3, 4, 5, 6]); // bottom row first
        let bm = Bitmap::decode(&b).unwrap();
        assert_eq!((bm.width, bm.height), (3, 2));
        assert_eq!(bm.pixels, [4, 5, 6, 1, 2, 3]);
    }

    #[test]
    fn lzss_method_decompresses_whole_image() {
        let packed = literals(&[1, 2, 3, 4]);
        let mut b = header(5, 0, 2, 2, packed.len());
        b.extend(&packed);
        assert_eq!(Bitmap::decode(&b).unwrap().pixels, [3, 4, 1, 2]);
    }

    #[test]
    fn sprite_tokens_match_the_engine_blitter() {
        // 5 wide, 3 high. Local palette [0, 20, 30, 255].
        // Stored bottom-up:
        //   bottom: literal 1, run of colour 2 ×2, then "0x80 0": rest gets local[0] = 0
        //   middle: run local[0] ×1 (a skip), literal 2, then "0x81 0": rest filled with 20
        //   top:    0xFF raw run of 2 bytes, literal 3 (show-through), literal 0, literal 1
        let bottom = [0x01, 0x82, 0x02, 0x80, 0x00];
        let middle = [0x80, 0x01, 0x02, 0x81, 0x00];
        let top = [0xFF, 0x02, 7, 8, 0x03, 0x00, 0x01];
        let mut unpacked = vec![4, 0, 20, 30, 255];
        unpacked.extend(4u16.to_le_bytes()); // (3-1)*2
        unpacked.extend((bottom.len() as u16).to_le_bytes());
        unpacked.extend((middle.len() as u16).to_le_bytes());
        unpacked.extend(bottom);
        unpacked.extend(middle);
        unpacked.extend(top);

        let packed = literals(&unpacked);
        let mut b = header(4, 0x20, 3, 5, 4 + packed.len());
        b.extend((unpacked.len() as u32).to_le_bytes());
        b.extend(&packed);

        let bm = Bitmap::decode(&b).unwrap();
        assert_eq!(bm.header.flags, 0x20);
        #[rustfmt::skip]
        assert_eq!(bm.pixels, [
            7, 8, 255, 0, 20,
            0, 30, 20, 20, 20,
            20, 30, 30, 0, 0,
        ]);

        let pal = Palette { colors: (0..=255u8).map(|i| [i, 0, 0]).collect() };
        let rgba = bm.to_rgba(&pal);
        assert_eq!(&rgba[0..4], &[7, 0, 0, 255]);
        assert_eq!(rgba[2 * 4 + 3], 0, "255 is a key colour");
        assert_eq!(rgba[3 * 4 + 3], 0, "0 is a key colour");
    }

    #[test]
    fn sprite_rows_must_cover_the_width() {
        let row = [0x81, 0x02]; // 2 of 3 pixels, no fill
        let mut unpacked = vec![2, 0, 9];
        unpacked.extend(0u16.to_le_bytes());
        unpacked.extend(row);
        let packed = literals(&unpacked);
        let mut b = header(4, 0, 1, 3, 4 + packed.len());
        b.extend((unpacked.len() as u32).to_le_bytes());
        b.extend(&packed);
        assert!(matches!(Bitmap::decode(&b), Err(Error::BadSprite(_))));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(Bitmap::decode(&header(1, 0, 1, 1, 0)), Err(Error::UnsupportedMethod(1)));
        let packed = literals(&[1, 2, 3]);
        let mut b = header(5, 0, 2, 2, packed.len());
        b.extend(&packed);
        assert_eq!(Bitmap::decode(&b), Err(Error::SizeMismatch { expected: 4, got: 3 }));
        assert_eq!(Bitmap::decode(&[0, 0]), Err(Error::Truncated));
    }
}
