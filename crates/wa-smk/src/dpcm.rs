//! Smacker's own audio codec ("Smacker DPCM"), used by the original 1998
//! cutscenes. Each audio chunk is self-contained:
//!
//! 1. u32 decoded size in bytes;
//! 2. bits (least-significant first): 1 = data present, then the stereo
//!    and 16-bit flags;
//! 3. one Huffman tree per channel for 8-bit sound, two (low and high
//!    byte) per channel for 16-bit. Each is preceded by a presence bit (an
//!    absent tree always decodes 0) and followed by one padding bit. A tree
//!    is read depth-first: bit 1 = node (0-branch first, then 1-branch),
//!    bit 0 = leaf followed by its 8-bit value;
//! 4. each channel's first sample, last channel first: 16 bits with the
//!    bytes swapped (16-bit), or 8 bits (8-bit, unsigned);
//! 5. the remaining samples as deltas decoded from the trees, channels
//!    interleaved, added to the previous sample with 16- or 8-bit
//!    wrap-around.
//!
//! See docs/smacker.md.

use crate::bits::BitReader;
use crate::{Error, Result};

/// A Huffman tree: leaves hold byte values.
enum Tree {
    Leaf(u8),
    Node(Box<Tree>, Box<Tree>),
}

impl Tree {
    fn read(br: &mut BitReader, depth: u32, leaves: &mut usize) -> Result<Tree> {
        if depth > 32 || *leaves > 256 {
            return Err(Error::Corrupt("audio tree"));
        }
        if br.bit()? {
            let zero = Tree::read(br, depth + 1, leaves)?;
            let one = Tree::read(br, depth + 1, leaves)?;
            Ok(Tree::Node(Box::new(zero), Box::new(one)))
        } else {
            *leaves += 1;
            Ok(Tree::Leaf(br.bits(8)? as u8))
        }
    }

    fn decode(&self, br: &mut BitReader) -> Result<u8> {
        let mut t = self;
        loop {
            match t {
                Tree::Leaf(v) => return Ok(*v),
                Tree::Node(zero, one) => t = if br.bit()? { one } else { zero },
            }
        }
    }
}

/// Decode one audio chunk to interleaved 16-bit samples. A chunk without
/// data gives none.
pub fn decode_chunk(chunk: &[u8]) -> Result<Vec<i16>> {
    let Some(size) = chunk.get(0..4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize) else {
        return Ok(Vec::new());
    };
    let mut br = BitReader::new(&chunk[4..]);
    if !br.bit()? {
        return Ok(Vec::new());
    }
    let stereo = br.bit()?;
    let sixteen = br.bit()?;
    let channels = if stereo { 2 } else { 1 };
    let mut trees = Vec::new();
    for _ in 0..channels * if sixteen { 2 } else { 1 } {
        if br.bit()? {
            let mut leaves = 0;
            trees.push(Tree::read(&mut br, 0, &mut leaves)?);
            br.bit()?;
        } else {
            trees.push(Tree::Leaf(0));
        }
    }
    let mut out = Vec::with_capacity(if sixteen { size / 2 } else { size });
    if sixteen {
        let mut pred = [0i16; 2];
        for c in (0..channels).rev() {
            pred[c] = (br.bits(16)? as u16).swap_bytes() as i16;
        }
        out.extend_from_slice(&pred[..channels]);
        for i in channels..size / 2 {
            let c = i % channels;
            let lo = trees[2 * c].decode(&mut br)? as u16;
            let hi = trees[2 * c + 1].decode(&mut br)? as u16;
            pred[c] = pred[c].wrapping_add((lo | hi << 8) as i16);
            out.push(pred[c]);
        }
    } else {
        let mut pred = [0u8; 2];
        for c in (0..channels).rev() {
            pred[c] = br.bits(8)? as u8;
        }
        let to16 = |v: u8| ((v as i16) - 128) << 8;
        out.extend(pred[..channels].iter().map(|&v| to16(v)));
        for i in channels..size {
            let c = i % channels;
            pred[c] = pred[c].wrapping_add(trees[c].decode(&mut br)?);
            out.push(to16(pred[c]));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Least-significant-bit-first bit writer, for building test chunks.
    #[derive(Default)]
    struct Bits {
        bytes: Vec<u8>,
        n: usize,
    }

    impl Bits {
        fn put(&mut self, value: u32, count: u32) {
            for i in 0..count {
                if self.n.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                if value >> i & 1 != 0 {
                    *self.bytes.last_mut().unwrap() |= 1 << (self.n % 8);
                }
                self.n += 1;
            }
        }
    }

    fn chunk(size: u32, bits: Bits) -> Vec<u8> {
        let mut c = size.to_le_bytes().to_vec();
        c.extend(bits.bytes);
        c
    }

    #[test]
    fn eight_bit_mono() {
        // Tree: node → leaf +1 (code 0), leaf −1 (code 1).
        let mut b = Bits::default();
        b.put(1, 1); // data
        b.put(0, 1); // mono
        b.put(0, 1); // 8-bit
        b.put(1, 1); // tree present
        b.put(1, 1); // node
        b.put(0, 1);
        b.put(1, 8); // leaf 1
        b.put(0, 1);
        b.put(0xFF, 8); // leaf −1
        b.put(0, 1); // padding bit
        b.put(130, 8); // first sample
        for code in [0, 0, 1] {
            b.put(code, 1);
        }
        let s = decode_chunk(&chunk(4, b)).unwrap();
        assert_eq!(s, vec![2 << 8, 3 << 8, 4 << 8, 3 << 8]);
    }

    #[test]
    fn sixteen_bit_mono_with_a_single_leaf_tree() {
        // Low byte: one-leaf tree (no bits per sample) of 0x10; high byte:
        // absent (always 0). Each delta is +16.
        let mut b = Bits::default();
        b.put(1, 1);
        b.put(0, 1);
        b.put(1, 1); // 16-bit
        b.put(1, 1); // low tree present
        b.put(0, 1); // a leaf
        b.put(0x10, 8);
        b.put(0, 1); // padding
        b.put(0, 1); // high tree absent
        b.put(0x0102u16.swap_bytes() as u32, 16); // first sample 0x0102
        let s = decode_chunk(&chunk(6, b)).unwrap();
        assert_eq!(s, vec![0x0102, 0x0112, 0x0122]);
    }

    #[test]
    fn no_data() {
        let mut b = Bits::default();
        b.put(0, 1);
        assert!(decode_chunk(&chunk(100, b)).unwrap().is_empty());
    }
}
