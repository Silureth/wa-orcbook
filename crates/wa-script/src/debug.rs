//! The `DBG2` block: source line table and local variable names.
//!
//! ```text
//! u32 nlines
//! nlines × { u32 code_offset, u32 source_end, u16 line, u16 unknown }
//! u32 nlocals
//! nlocals × { u16 len, name[len], i32 frame_offset, u32 type, u32 unknown }
//! ```
//!
//! A line record covers the code from its offset to the next record's
//! offset, compiled from the source text that ends at `source_end` (and
//! starts where the previous record's text ended). `line` is 1-based.
//! Locals and arguments have negative frame offsets (Arg1 = −4).

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRecord {
    pub code_offset: u32,
    pub source_end: u32,
    pub line: u16,
    pub unknown: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    pub name: String,
    pub offset: i32,
    /// Variable type, using the instruction type numbering (2 = int, 8 = string…).
    pub ty: u32,
    pub unknown: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebugInfo {
    pub lines: Vec<LineRecord>,
    pub locals: Vec<Local>,
}

impl DebugInfo {
    pub fn parse(bytes: &[u8]) -> Result<DebugInfo> {
        let mut at = 0;
        let mut take = |n: usize| -> Result<&[u8]> {
            let s = bytes.get(at..at + n).ok_or(Error::BadDebugInfo)?;
            at += n;
            Ok(s)
        };
        let u32_of = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
        let u16_of = |b: &[u8]| u16::from_le_bytes(b.try_into().unwrap());

        let nlines = u32_of(take(4)?) as usize;
        let mut lines = Vec::with_capacity(nlines.min(4096));
        for _ in 0..nlines {
            let r = take(12)?;
            lines.push(LineRecord {
                code_offset: u32_of(&r[0..4]),
                source_end: u32_of(&r[4..8]),
                line: u16_of(&r[8..10]),
                unknown: u16_of(&r[10..12]),
            });
        }
        let nlocals = u32_of(take(4)?) as usize;
        let mut locals = Vec::with_capacity(nlocals.min(4096));
        for _ in 0..nlocals {
            let len = u16_of(take(2)?) as usize;
            let name = crate::decode_cp1251(take(len)?);
            let r = take(12)?;
            locals.push(Local { name, offset: u32_of(&r[0..4]) as i32, ty: u32_of(&r[4..8]), unknown: u32_of(&r[8..12]) });
        }
        if at != bytes.len() {
            return Err(Error::BadDebugInfo);
        }
        Ok(DebugInfo { lines, locals })
    }

    pub fn local_at(&self, offset: i32) -> Option<&Local> {
        self.locals.iter().find(|l| l.offset == offset)
    }

    /// The line record whose code range contains `code_offset`.
    pub fn line_for(&self, code_offset: u32) -> Option<&LineRecord> {
        self.lines.iter().rev().find(|r| r.code_offset <= code_offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines_and_locals() {
        // From Warcr125 onxAnimationStart (shortened to two records).
        let mut b = 2u32.to_le_bytes().to_vec();
        for (c, s, l) in [(0u32, 0x20u32, 3u16), (0x21, 0x40, 5)] {
            b.extend(c.to_le_bytes());
            b.extend(s.to_le_bytes());
            b.extend(l.to_le_bytes());
            b.extend(0u16.to_le_bytes());
        }
        b.extend(1u32.to_le_bytes());
        b.extend(4u16.to_le_bytes());
        b.extend(b"anim");
        b.extend((-4i32).to_le_bytes());
        b.extend(2u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        let d = DebugInfo::parse(&b).unwrap();
        assert_eq!(d.lines[1].line, 5);
        assert_eq!(d.local_at(-4).unwrap().name, "anim");
        assert_eq!(d.line_for(0x30).unwrap().line, 5);
        assert_eq!(d.line_for(0x10).unwrap().line, 3);
        b.push(0);
        assert_eq!(DebugInfo::parse(&b), Err(Error::BadDebugInfo));
    }
}
