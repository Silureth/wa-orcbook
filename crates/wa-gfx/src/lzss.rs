//! The LZSS variant used for bitmaps (`Play44.dll` 0x100108F0).
//!
//! Control bits come from 16-bit little-endian words, least significant bit
//! first, refilled whenever all 16 have been used:
//!
//! ```text
//! 1            literal: copy one byte
//! 0 0 a b      short match: length = (ab) + 2 (2..=5), distance = next byte + 1 (1..=256)
//! 0 1          long match: two bytes b0 b1
//!              distance = ((b1 & 0xF8) << 5 | b0) + 1 (1..=8192)
//!              length   = (b1 & 7) + 2 (3..=9), or if (b1 & 7) == 0 the next
//!                         byte: 0 ends the stream, otherwise it is the length
//! ```
//!
//! Matches copy forward byte by byte, so they may overlap their own output
//! (run-length behaviour).

use crate::{Error, Result};

/// Decompress a stream. Returns the output and the number of input bytes
/// consumed (including the end marker). `limit` caps the output size to
/// guard against corrupt data; the original has no such check.
pub fn decompress(src: &[u8], limit: usize) -> Result<(Vec<u8>, usize)> {
    let mut out = Vec::with_capacity(limit.min(1 << 20));
    let mut pos = 0;
    let mut bits = Bits { word: 0, left: 0 };

    let byte = |pos: &mut usize| -> Result<u8> {
        let b = *src.get(*pos).ok_or(Error::LzssTruncated)?;
        *pos += 1;
        Ok(b)
    };

    loop {
        if bits.next(src, &mut pos)? {
            out.push(byte(&mut pos)?);
        } else {
            let (length, distance) = if !bits.next(src, &mut pos)? {
                let hi = bits.next(src, &mut pos)? as usize;
                let lo = bits.next(src, &mut pos)? as usize;
                ((hi << 1 | lo) + 2, byte(&mut pos)? as usize + 1)
            } else {
                let b0 = byte(&mut pos)? as usize;
                let b1 = byte(&mut pos)? as usize;
                let distance = ((b1 & 0xF8) << 5 | b0) + 1;
                let length = match b1 & 7 {
                    0 => match byte(&mut pos)? {
                        0 => return Ok((out, pos)),
                        n => n as usize,
                    },
                    n => n + 2,
                };
                (length, distance)
            };
            let start = out.len().checked_sub(distance).ok_or(Error::LzssBadDistance)?;
            for i in 0..length {
                out.push(out[start + i]);
            }
        }
        if out.len() > limit {
            return Err(Error::LzssTooLong(limit));
        }
    }
}

struct Bits {
    word: u16,
    left: u8,
}

impl Bits {
    fn next(&mut self, src: &[u8], pos: &mut usize) -> Result<bool> {
        if self.left == 0 {
            let b = src.get(*pos..*pos + 2).ok_or(Error::LzssTruncated)?;
            self.word = u16::from_le_bytes([b[0], b[1]]);
            self.left = 16;
            *pos += 2;
        }
        self.left -= 1;
        let bit = self.word & 1 != 0;
        self.word >>= 1;
        Ok(bit)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tiny encoder producing literals, short and long matches, so the
    /// tests exercise every code path. Not used by the engine.
    pub(crate) struct Enc {
        out: Vec<u8>,
        flag_pos: usize,
        nbits: u8,
    }

    impl Enc {
        pub(crate) fn new() -> Enc {
            Enc { out: vec![0, 0], flag_pos: 0, nbits: 0 }
        }
        fn bit(&mut self, b: bool) {
            if self.nbits == 16 {
                self.flag_pos = self.out.len();
                self.out.extend([0, 0]);
                self.nbits = 0;
            }
            if b {
                let w = u16::from_le_bytes([self.out[self.flag_pos], self.out[self.flag_pos + 1]]) | 1 << self.nbits;
                self.out[self.flag_pos..self.flag_pos + 2].copy_from_slice(&w.to_le_bytes());
            }
            self.nbits += 1;
        }
        pub(crate) fn literal(&mut self, b: u8) -> &mut Self {
            self.bit(true);
            self.out.push(b);
            self
        }
        pub(crate) fn short(&mut self, length: usize, distance: usize) -> &mut Self {
            let l = length - 2;
            self.bit(false);
            self.bit(false);
            self.bit(l & 2 != 0);
            self.bit(l & 1 != 0);
            self.out.push((distance - 1) as u8);
            self
        }
        pub(crate) fn long(&mut self, length: usize, distance: usize) -> &mut Self {
            let d = distance - 1;
            self.bit(false);
            self.bit(true);
            self.out.push(d as u8);
            if (3..=9).contains(&length) {
                self.out.push(((d >> 5) & 0xF8) as u8 | (length - 2) as u8);
            } else {
                self.out.push(((d >> 5) & 0xF8) as u8);
                self.out.push(length as u8);
            }
            self
        }
        pub(crate) fn finish(&mut self) -> Vec<u8> {
            self.bit(false);
            self.bit(true);
            self.out.extend([0, 0, 0]);
            std::mem::take(&mut self.out)
        }
    }

    #[test]
    fn literals_short_and_long_matches() {
        let data = Enc::new()
            .literal(b'a')
            .literal(b'b')
            .short(4, 2) // abab
            .long(9, 3) // overlapping: (bab)ab... → "bababab" + "ab"
            .long(20, 1) // long form with explicit length byte, run of last byte
            .finish();
        let (out, used) = decompress(&data, 1000).unwrap();
        let mut expect = b"ababab".to_vec();
        for _ in 0..9 {
            expect.push(expect[expect.len() - 3]);
        }
        expect.extend(std::iter::repeat_n(*expect.last().unwrap(), 20));
        assert_eq!(out, expect);
        assert_eq!(used, data.len());
    }

    #[test]
    fn flag_words_refill_after_16_bits() {
        let mut e = Enc::new();
        for i in 0..40u8 {
            e.literal(i);
        }
        let data = e.finish();
        assert_eq!(decompress(&data, 100).unwrap().0, (0..40).collect::<Vec<u8>>());
    }

    #[test]
    fn rejects_corrupt_input() {
        // Match before any output.
        let data = Enc::new().short(2, 1).finish();
        assert!(matches!(decompress(&data, 100), Err(Error::LzssBadDistance)));
        // Missing end marker.
        let mut data = Enc::new().literal(1).finish();
        data.truncate(data.len() - 3);
        assert!(matches!(decompress(&data, 100), Err(Error::LzssTruncated)));
        // Output limit.
        let data = Enc::new().literal(1).long(200, 1).finish();
        assert!(matches!(decompress(&data, 50), Err(Error::LzssTooLong(50))));
    }
}
