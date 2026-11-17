//! `STBL` shading tables and shading sprites.
//!
//! A bitmap whose flags byte has `(flags & 0x70) == 0x20` is a *shading
//! sprite*: its pixels are not colours but shading levels, applied to what
//! is already on screen through the table installed in slot `flags & 0xF`
//! (by the script function `SetShadingTable(slot, STBL id)`). Shadows are
//! drawn this way. Engine code: `Play44.dll` 0x10014E30 (install),
//! 0x1000EA30 (sprite-format blit), 0x10005A20 (raw blit).
//!
//! ```text
//! "TBL1"
//! u32 size        bytes after this field (4 + rows × 256)
//! u32 shift       rows = 1 << shift (5 → 32 rows in 180 of 197 tables; 2..=5 seen)
//! rows × 256      remap tables: row[screen index] = new screen index
//! ```
//!
//! For a shading pixel `p` (0 = not drawn), the row is `(p << shift) >> 8`.

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadingTable {
    pub shift: u32,
    rows: Vec<[u8; 256]>,
}

impl ShadingTable {
    pub fn parse(bytes: &[u8]) -> Result<ShadingTable> {
        if bytes.get(..4) != Some(b"TBL1") {
            return Err(Error::BadShadingTable);
        }
        let u32_at = |at: usize| {
            bytes.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or(Error::BadShadingTable)
        };
        let shift = u32_at(8)?;
        if shift > 8 {
            return Err(Error::BadShadingTable);
        }
        let n = 1usize << shift;
        let data = bytes.get(12..12 + n * 256).ok_or(Error::BadShadingTable)?;
        Ok(ShadingTable { shift, rows: data.as_chunks::<256>().0.to_vec() })
    }

    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// The new screen index for screen index `under` shaded at `level`.
    /// Level 0 means "not drawn"; callers skip it.
    pub fn apply(&self, level: u8, under: u8) -> u8 {
        let row = ((level as usize) << self.shift) >> 8;
        self.rows[row.min(self.rows.len() - 1)][under as usize]
    }
}

/// The shading-table slot of a shading sprite, from the bitmap flags byte.
pub fn shading_slot(flags: u8) -> Option<u8> {
    (flags & 0x70 == 0x20).then_some(flags & 0x0F)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(shift: u32) -> Vec<u8> {
        let rows = 1usize << shift;
        let mut v = b"TBL1".to_vec();
        v.extend(((4 + rows * 256) as u32).to_le_bytes());
        v.extend(shift.to_le_bytes());
        for r in 0..rows {
            // Row r maps every colour to r (easy to check).
            v.extend(std::iter::repeat_n(r as u8, 256));
        }
        v
    }

    #[test]
    fn level_selects_row_by_shift() {
        let t = ShadingTable::parse(&table(5)).unwrap();
        assert_eq!(t.rows(), 32);
        assert_eq!(t.apply(127, 9), 15);
        assert_eq!(t.apply(191, 9), 23);
        assert_eq!(t.apply(254, 9), 31);
        assert_eq!(t.apply(255, 9), 31);
        assert_eq!(t.apply(7, 9), 0);
    }

    #[test]
    fn flags_and_errors() {
        assert_eq!(shading_slot(0x20), Some(0));
        assert_eq!(shading_slot(0x2F), Some(15));
        assert_eq!(shading_slot(0x00), None);
        assert_eq!(ShadingTable::parse(b"TBL0"), Err(Error::BadShadingTable));
        let mut t = table(5);
        t.truncate(100);
        assert_eq!(ShadingTable::parse(&t), Err(Error::BadShadingTable));
    }
}
