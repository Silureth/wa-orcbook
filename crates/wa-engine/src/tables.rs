//! `DTAB` data tables read by scripts (GetTableDimensions 0x9089,
//! GetTableElement 0x908A; play44 0x100046E0).
//!
//! ```text
//! "DTAB" u32 2  u32 cols  u32 rows  i32 data[rows][cols]
//! "TTAB" u32 2  u32 cols  u32 rows  u32 type[rows][cols]   (informational)
//! ```

/// What the engine returns for an out-of-range element: "DEAD".
pub const OUT_OF_RANGE: i32 = 0x4445_4144;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub cols: u32,
    pub rows: u32,
    pub data: Vec<i32>,
    /// Cell types from the TTAB block: 2 = int, 0 = empty, or a resource
    /// tag such as `ANIM`. The engine ignores them.
    pub types: Vec<u32>,
}

impl Table {
    pub fn parse(bytes: &[u8]) -> Option<Table> {
        let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        if bytes.get(..4)? != b"DTAB" || u32_at(4)? != 2 {
            return None;
        }
        let (cols, rows) = (u32_at(8)?, u32_at(12)?);
        let n = (cols as usize).checked_mul(rows as usize)?;
        let data = (0..n).map(|i| u32_at(16 + 4 * i).map(|v| v as i32)).collect::<Option<Vec<_>>>()?;
        let t = 16 + 4 * n;
        let types = if bytes.get(t..t + 4) == Some(b"TTAB") {
            (0..n).map(|i| u32_at(t + 16 + 4 * i)).collect::<Option<Vec<_>>>()?
        } else {
            Vec::new()
        };
        Some(Table { cols, rows, data, types })
    }

    /// GetTableElement: `data[row·cols + col]`, or "DEAD" out of range.
    pub fn get(&self, col: i32, row: i32) -> i32 {
        if col < 0 || row < 0 || col as u32 >= self.cols || row as u32 >= self.rows {
            return OUT_OF_RANGE;
        }
        self.data[row as usize * self.cols as usize + col as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_indexes() {
        let mut b = b"DTAB".to_vec();
        for w in [2u32, 2, 2, 10, 11, 20, 21] {
            b.extend(w.to_le_bytes());
        }
        b.extend(b"TTAB");
        for w in [2u32, 2, 2, 2, 2, 0x4D494E41, 2] {
            b.extend(w.to_le_bytes());
        }
        let t = Table::parse(&b).unwrap();
        assert_eq!((t.cols, t.rows), (2, 2));
        assert_eq!(t.get(1, 0), 11);
        assert_eq!(t.get(0, 1), 20);
        assert_eq!(t.get(2, 0), OUT_OF_RANGE);
        assert_eq!(t.types[2], u32::from_le_bytes(*b"ANIM"));
    }
}
