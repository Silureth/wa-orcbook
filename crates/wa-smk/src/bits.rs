//! Least-significant-bit-first bit reader (Smacker's bit order).

use crate::{Error, Result};

pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize, // in bits
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> BitReader<'a> {
        BitReader { data, pos: 0 }
    }

    pub fn bit(&mut self) -> Result<bool> {
        let byte = *self.data.get(self.pos / 8).ok_or(Error::Truncated)?;
        let b = (byte >> (self.pos % 8)) & 1 != 0;
        self.pos += 1;
        Ok(b)
    }

    pub fn bits(&mut self, n: u32) -> Result<u32> {
        let mut v = 0;
        for i in 0..n {
            v |= (self.bit()? as u32) << i;
        }
        Ok(v)
    }

    pub fn position(&self) -> usize {
        self.pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsb_first() {
        let mut r = BitReader::new(&[0b1010_0101, 0xFF]);
        assert!(r.bit().unwrap());
        assert!(!r.bit().unwrap());
        assert_eq!(r.bits(6).unwrap(), 0b101001);
        assert_eq!(r.bits(8).unwrap(), 0xFF);
        assert_eq!(r.bit(), Err(Error::Truncated));
    }
}
