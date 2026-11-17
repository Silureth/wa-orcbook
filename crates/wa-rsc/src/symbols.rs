//! The per-container symbol table (tag `87 59 2E 54`).
//!
//! Layout (all sizes include their own length field):
//!
//! ```text
//! u32 total_size
//! u32 group_count
//! group_count × {
//!     u32  group_size
//!     [u8;4] tag              // e.g. "BMAP", "EVNT"
//!     u8 len, [u8;len]        // type name, e.g. "Bitmap", "Event"
//!     u32  symbol_count
//!     symbol_count × {
//!         u32 symbol_size
//!         u32 id
//!         u8 len, [u8;len]    // symbol name, e.g. "Background", "StartAnimation"
//!     }
//! }
//! ```
//!
//! Most groups name the resources in the container. The `EVNT` group instead
//! lists engine built-ins (`StartAnimation`, `SetCursor`, ...) with ids in
//! the 0x88xx range, which scripts presumably call by id.

use crate::bytes::{arr4, slice, u8_at, u32_at};
use crate::text::decode_cp1252;
use crate::{Error, Result, Tag};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolGroup {
    pub tag: Tag,
    pub type_name: String,
    pub symbols: Vec<Symbol>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SymbolTable {
    pub groups: Vec<SymbolGroup>,
}

impl SymbolTable {
    pub fn parse(data: &[u8]) -> Result<SymbolTable> {
        let bad = |msg: String| Error::BadSymbolTable(msg);
        let total = u32_at(data, 0)? as usize;
        if total != data.len() {
            return Err(bad(format!("declares {total:#x} bytes but payload is {:#x}", data.len())));
        }
        let group_count = u32_at(data, 4)?;
        let mut groups = Vec::new();
        let mut at = 8;
        for _ in 0..group_count {
            let group_size = u32_at(data, at)? as usize;
            let group_end = at + group_size;
            if group_size < 13 || group_end > data.len() {
                return Err(bad(format!("group at {at:#x} has bad size {group_size:#x}")));
            }
            let group = &data[..group_end];
            let tag = Tag(arr4(group, at + 4)?);
            let (type_name, mut p) = pstr(group, at + 8)?;
            let count = u32_at(group, p)?;
            p += 4;
            let mut symbols = Vec::new();
            for _ in 0..count {
                let size = u32_at(group, p)? as usize;
                if size < 9 || p + size > group_end {
                    return Err(bad(format!("{tag} symbol at {p:#x} has bad size {size:#x}")));
                }
                let id = u32_at(group, p + 4)?;
                let (name, name_end) = pstr(&group[..p + size], p + 8)?;
                if name_end != p + size {
                    return Err(bad(format!("{tag} symbol {name:?} has {} trailing bytes", p + size - name_end)));
                }
                symbols.push(Symbol { id, name });
                p += size;
            }
            if p != group_end {
                return Err(bad(format!("{tag} group: symbols end at {p:#x}, group ends at {group_end:#x}")));
            }
            groups.push(SymbolGroup { tag, type_name, symbols });
            at = group_end;
        }
        if at != data.len() {
            return Err(bad(format!("groups end at {at:#x}, table is {:#x} bytes", data.len())));
        }
        Ok(SymbolTable { groups })
    }

    pub fn group(&self, tag: Tag) -> Option<&SymbolGroup> {
        self.groups.iter().find(|g| g.tag == tag)
    }

    pub fn name_of(&self, tag: Tag, id: u32) -> Option<&str> {
        let group = self.group(tag)?;
        group.symbols.iter().find(|s| s.id == id).map(|s| s.name.as_str())
    }
}

/// A length-prefixed (u8) Windows-1252 string. Returns the string and the
/// offset just past it.
fn pstr(data: &[u8], at: usize) -> Result<(String, usize)> {
    let len = u8_at(data, at)? as usize;
    Ok((decode_cp1252(slice(data, at + 1, len)?), at + 1 + len))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pstr_bytes(s: &str) -> Vec<u8> {
        let mut v = vec![s.len() as u8];
        v.extend_from_slice(s.as_bytes());
        v
    }

    /// (tag, type name, [(id, symbol name)])
    type GroupSpec<'a> = (&'a [u8; 4], &'a str, &'a [(u32, &'a str)]);

    fn build(groups: &[GroupSpec]) -> Vec<u8> {
        let mut body = Vec::new();
        for (tag, type_name, syms) in groups {
            let mut g = Vec::new();
            g.extend_from_slice(*tag);
            g.extend(pstr_bytes(type_name));
            g.extend((syms.len() as u32).to_le_bytes());
            for (id, name) in *syms {
                let mut s = id.to_le_bytes().to_vec();
                s.extend(pstr_bytes(name));
                g.extend((s.len() as u32 + 4).to_le_bytes());
                g.extend(s);
            }
            body.extend((g.len() as u32 + 4).to_le_bytes());
            body.extend(g);
        }
        let mut out = ((body.len() + 8) as u32).to_le_bytes().to_vec();
        out.extend((groups.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn parses_groups_and_looks_up_names() {
        let data = build(&[
            (b"BMAP", "Bitmap", &[(0x6d9a, "Background")]),
            (b"EVNT", "Event", &[(0x88d8, "StartAnimation"), (0x88ba, "StopAnimation")]),
        ]);
        let t = SymbolTable::parse(&data).unwrap();
        assert_eq!(t.groups.len(), 2);
        assert_eq!(t.name_of(Tag::BMAP, 0x6d9a), Some("Background"));
        assert_eq!(t.name_of(Tag::EVNT, 0x88ba), Some("StopAnimation"));
        assert_eq!(t.group(Tag::EVNT).unwrap().type_name, "Event");
        assert_eq!(t.name_of(Tag::WAVE, 1), None);
    }

    #[test]
    fn rejects_wrong_total_size() {
        let mut data = build(&[(b"BMAP", "Bitmap", &[(1, "x")])]);
        data.push(0);
        assert!(SymbolTable::parse(&data).is_err());
    }
}
