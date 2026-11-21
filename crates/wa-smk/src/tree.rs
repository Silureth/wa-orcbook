//! Smacker's Huffman trees.
//!
//! A "big tree" maps codes to 16-bit values. Its leaves are coded with two
//! 8-bit trees (low byte, high byte). Three escape values mark leaves that
//! stand for recently decoded values (a 3-entry cache reset every frame).

use crate::bits::BitReader;
use crate::{Error, Result};

/// Node: index of the 1-branch (the 0-branch follows immediately).
#[derive(Debug, Clone, Copy)]
enum Node {
    Branch(u32),
    Leaf(u16),
}

/// An 8-bit tree. Node bit 1 = branch (0-child then 1-child), 0 = leaf
/// followed by an 8-bit value.
#[derive(Debug, Clone, Default)]
struct ByteTree {
    nodes: Vec<Node>,
}

impl ByteTree {
    fn read(br: &mut BitReader) -> Result<ByteTree> {
        let mut t = ByteTree::default();
        if br.bit()? {
            t.read_node(br, 0)?;
            br.bit()?; // terminator
        }
        Ok(t)
    }

    fn read_node(&mut self, br: &mut BitReader, depth: u32) -> Result<()> {
        if depth > 32 || self.nodes.len() > 1024 {
            return Err(Error::Corrupt("byte tree too deep"));
        }
        if br.bit()? {
            let me = self.nodes.len();
            self.nodes.push(Node::Branch(0));
            self.read_node(br, depth + 1)?;
            let one = self.nodes.len() as u32;
            self.nodes[me] = Node::Branch(one);
            self.read_node(br, depth + 1)?;
        } else {
            self.nodes.push(Node::Leaf(br.bits(8)? as u16));
        }
        Ok(())
    }

    fn decode(&self, br: &mut BitReader) -> Result<u16> {
        if self.nodes.is_empty() {
            return Ok(0);
        }
        let mut i = 0;
        loop {
            match self.nodes[i] {
                Node::Leaf(v) => return Ok(v),
                Node::Branch(one) => i = if br.bit()? { one as usize } else { i + 1 },
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct BigTree {
    nodes: Vec<Node>,
    /// Leaf indices that are escape (cache) slots.
    escape: [Option<usize>; 3],
    /// Current values of the escape slots (the cache).
    cache: [u16; 3],
    /// Escape leaves store their slot here instead of a value.
    slot_of: Vec<Option<u8>>,
}

impl BigTree {
    pub fn read(br: &mut BitReader) -> Result<BigTree> {
        let mut t = BigTree::default();
        if !br.bit()? {
            return Ok(t); // absent: always 0
        }
        let low = ByteTree::read(br)?;
        let high = ByteTree::read(br)?;
        let escapes = [br.bits(16)? as u16, br.bits(16)? as u16, br.bits(16)? as u16];
        t.read_node(br, &low, &high, &escapes, 0)?;
        br.bit()?; // terminator
        Ok(t)
    }

    fn read_node(&mut self, br: &mut BitReader, low: &ByteTree, high: &ByteTree, escapes: &[u16; 3], depth: u32) -> Result<()> {
        if depth > 64 || self.nodes.len() > 1 << 20 {
            return Err(Error::Corrupt("big tree too deep"));
        }
        if br.bit()? {
            let me = self.nodes.len();
            self.nodes.push(Node::Branch(0));
            self.slot_of.push(None);
            self.read_node(br, low, high, escapes, depth + 1)?;
            let one = self.nodes.len() as u32;
            self.nodes[me] = Node::Branch(one);
            self.read_node(br, low, high, escapes, depth + 1)?;
        } else {
            let value = low.decode(br)? | (high.decode(br)? << 8);
            let me = self.nodes.len();
            let mut slot = None;
            // The first matching escape claims the leaf (if-else chain).
            for (k, e) in escapes.iter().enumerate() {
                if value == *e {
                    self.escape[k] = Some(me);
                    slot = Some(k as u8);
                    break;
                }
            }
            self.nodes.push(Node::Leaf(if slot.is_some() { 0 } else { value }));
            self.slot_of.push(slot);
        }
        Ok(())
    }

    /// Reset the escape cache (at the start of every frame).
    pub fn reset_cache(&mut self) {
        self.cache = [0; 3];
    }

    pub fn decode(&mut self, br: &mut BitReader) -> Result<u16> {
        if self.nodes.is_empty() {
            return Ok(0);
        }
        let mut i = 0;
        let v = loop {
            match self.nodes[i] {
                Node::Leaf(v) => break self.slot_of[i].map_or(v, |s| self.cache[s as usize]),
                Node::Branch(one) => i = if br.bit()? { one as usize } else { i + 1 },
            }
        };
        if v != self.cache[0] {
            self.cache = [v, self.cache[0], self.cache[1]];
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bits written LSB-first into bytes.
    fn pack(bits: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; bits.len().div_ceil(8)];
        for (i, &b) in bits.iter().enumerate() {
            out[i / 8] |= b << (i % 8);
        }
        out
    }

    fn byte(v: u8) -> Vec<u8> {
        (0..8).map(|i| (v >> i) & 1).collect()
    }

    #[test]
    fn big_tree_with_escape_cache() {
        // present; low tree: branch(leaf 0x11, leaf 0x22); high tree absent.
        let mut b = vec![1];
        b.extend([1, 1, 0]);
        b.extend(byte(0x11));
        b.push(0);
        b.extend(byte(0x22));
        b.push(0); // low terminator
        b.push(0); // high absent
        // escapes: 0x22, 0xFFFF, 0xFFFE
        for e in [0x22u16, 0xFFFF, 0xFFFE] {
            b.extend(byte(e as u8));
            b.extend(byte((e >> 8) as u8));
        }
        // big tree: branch(leaf[low code 0] = 0x11, leaf[low code 1] = 0x22 = escape 0)
        b.extend([1, 0, 0, 0, 1]);
        b.push(0); // terminator
        // data: decode code 0 (→ 0x11), then code 1 (escape 0 → cache[0] = 0x11)
        b.extend([0, 1]);
        let bytes = pack(&b);
        let mut br = BitReader::new(&bytes);
        let mut t = BigTree::read(&mut br).unwrap();
        assert_eq!(t.decode(&mut br).unwrap(), 0x11);
        assert_eq!(t.decode(&mut br).unwrap(), 0x11, "escape leaf returns the cached value");
    }
}
