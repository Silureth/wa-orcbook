use std::fmt;
use std::ops::Range;
use std::path::Path;

use crate::bytes::{arr4, u16_at, u32_at};
use crate::{Error, Result, SymbolTable, Tag};

const MAGIC: [u8; 4] = *b"LBRC";
const FILE_HEADER_LEN: usize = 16;
const DIR_HEADER_LEN: usize = 16;
const TAG_RECORD_LEN: usize = 8;
const ENTRY_RECORD_LEN: usize = 20;
/// No real file nests deeper than 1; this only guards against garbage input.
const MAX_DEPTH: usize = 8;

/// The 16 bytes at the start of every `.rsc` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileHeader {
    /// Absolute offset where the index ends and payload data begins.
    pub index_size: u32,
    /// Number of plain payload bytes after the index. Nested directories
    /// are not counted: they are appended after `index_size + data_size`,
    /// which is therefore the file length only when there are none.
    pub data_size: u32,
    /// Always `0x201` in the known files.
    pub version: u32,
}

/// The 16-byte header that starts every directory (the root one at 0x10 and
/// each nested one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectoryHeader {
    pub tag_count: u32,
    /// Size of the directory's index. Relative to the directory start for a
    /// nested directory; for the root it is an absolute file offset (the
    /// same value as [`FileHeader::index_size`]).
    pub index_size: u32,
    /// Always 0 in the known files.
    pub reserved: u32,
    /// 0 for the root. Nested animation directories usually have 80 here;
    /// the meaning is unknown.
    pub param: u32,
}

/// One table of entries sharing a type tag.
#[derive(Debug, Clone)]
pub struct Section {
    pub tag: Tag,
    pub entries: Vec<Entry>,
    /// Absolute byte range of this section's records, including the
    /// terminating all-zero record.
    pub records: Range<usize>,
}

/// A directory: a header, a tag table, and one zero-terminated entry list per tag.
#[derive(Debug, Clone)]
pub struct Directory {
    /// Absolute offset of the directory header.
    pub start: usize,
    /// Absolute offset that this directory's entry offsets are relative to.
    pub base: usize,
    /// Absolute offset where the index ends and payloads begin.
    pub index_end: usize,
    pub header: DirectoryHeader,
    pub sections: Vec<Section>,
}

/// One 20-byte entry record: `offset u32, size u32, unknown u32, id u16, flags u16, unknown u32`.
#[derive(Debug, Clone)]
pub struct Entry {
    pub id: u16,
    pub flags: u16,
    /// The raw offset field as stored.
    pub raw_offset: u32,
    /// Record words 2 and 4. Word 2 is always 0; word 4 is sometimes 2 in
    /// nested `BMAP` entries (meaning unknown).
    pub unknown: [u32; 2],
    /// Absolute byte range of the payload. For a nested directory this
    /// covers its header, index and all of its children's payloads.
    pub range: Range<usize>,
    /// Present when the entry is a nested directory (see [`Entry::FLAG_NESTED`]).
    pub nested: Option<Box<Directory>>,
}

impl Entry {
    /// Set on top-level entries (flags = 3) that point at a nested directory
    /// rather than at raw data. Plain top-level entries have flags = 1;
    /// entries inside nested directories use other bits (0x20, 0x80) with
    /// unknown meaning.
    pub const FLAG_NESTED: u16 = 0x0002;

    pub fn len(&self) -> usize {
        self.range.len()
    }

    pub fn is_empty(&self) -> bool {
        self.range.is_empty()
    }
}

impl Directory {
    pub fn section(&self, tag: Tag) -> Option<&Section> {
        self.sections.iter().find(|s| s.tag == tag)
    }

    pub fn get(&self, tag: Tag, id: u16) -> Option<&Entry> {
        self.section(tag)?.entries.iter().find(|e| e.id == id)
    }

    fn parse(data: &[u8], start: usize, base: usize, root: bool, depth: usize) -> Result<Directory> {
        if depth > MAX_DEPTH {
            return Err(Error::TooDeep(MAX_DEPTH));
        }
        let header = DirectoryHeader {
            tag_count: u32_at(data, start)?,
            index_size: u32_at(data, start + 4)?,
            reserved: u32_at(data, start + 8)?,
            param: u32_at(data, start + 12)?,
        };
        let index_end = if root {
            header.index_size as usize
        } else {
            start + header.index_size as usize
        };

        let table = start + DIR_HEADER_LEN;
        let mut tags = Vec::with_capacity(header.tag_count.min(64) as usize);
        for i in 0..header.tag_count as usize {
            let at = table + i * TAG_RECORD_LEN;
            tags.push((Tag(arr4(data, at)?), table + u32_at(data, at + 4)? as usize));
        }

        let mut sections = Vec::with_capacity(tags.len());
        for (i, &(tag, list_start)) in tags.iter().enumerate() {
            let limit = tags.get(i + 1).map_or(index_end, |&(_, next)| next);
            let mut entries = Vec::new();
            let mut at = list_start;
            loop {
                if at + ENTRY_RECORD_LEN > limit {
                    return Err(Error::UnterminatedSection { at: start, tag, limit });
                }
                let rec = crate::bytes::slice(data, at, ENTRY_RECORD_LEN)?;
                at += ENTRY_RECORD_LEN;
                if rec.iter().all(|&b| b == 0) {
                    break;
                }
                entries.push(Entry::parse(data, at - ENTRY_RECORD_LEN, tag, base, depth)?);
            }
            sections.push(Section { tag, entries, records: list_start..at });
        }

        Ok(Directory { start, base, index_end, header, sections })
    }
}

impl Entry {
    fn parse(data: &[u8], at: usize, tag: Tag, base: usize, depth: usize) -> Result<Entry> {
        let raw_offset = u32_at(data, at)?;
        let size = u32_at(data, at + 4)? as usize;
        let unknown0 = u32_at(data, at + 8)?;
        let id = u16_at(data, at + 12)?;
        let flags = u16_at(data, at + 14)?;
        let unknown1 = u32_at(data, at + 16)?;

        let out_of_bounds = |start: usize| Error::EntryOutOfBounds {
            tag,
            id,
            start,
            end: start.saturating_add(size),
            len: data.len(),
        };

        // Plain entries: payload at base + offset. Nested directories: the
        // stored offset is 16 bytes past the directory start, i.e. it points
        // at the directory's tag table, as the root's would (0x10 + 0x10).
        let start = if flags & Entry::FLAG_NESTED != 0 {
            (base + raw_offset as usize)
                .checked_sub(DIR_HEADER_LEN)
                .ok_or_else(|| out_of_bounds(0))?
        } else {
            base + raw_offset as usize
        };
        let end = start.checked_add(size).filter(|&e| e <= data.len()).ok_or_else(|| out_of_bounds(start))?;

        let nested = if flags & Entry::FLAG_NESTED != 0 {
            Some(Box::new(Directory::parse(&data[..end], start, start, false, depth + 1)?))
        } else {
            None
        };

        Ok(Entry { id, flags, raw_offset, unknown: [unknown0, unknown1], range: start..end, nested })
    }
}

/// One step of an [`EntryPath`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PathPart {
    pub tag: Tag,
    pub id: u16,
    /// Position within its section. Needed because ids repeat inside nested
    /// directories (consecutive chunks of one sound share an id).
    pub index: usize,
}

/// The location of an entry: the chain of parts from the root down.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EntryPath(pub Vec<PathPart>);

impl EntryPath {
    pub fn depth(&self) -> usize {
        self.0.len().saturating_sub(1)
    }

    pub fn last(&self) -> PathPart {
        *self.0.last().expect("EntryPath is never empty")
    }
}

/// `anim:0x0bc0` at the top level (ids are unique there), and
/// `anim:0x0bc0/wave:0x0c95#2` below it, with the position in the section.
impl fmt::Display for EntryPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (depth, part) in self.0.iter().enumerate() {
            if depth > 0 {
                f.write_str("/")?;
            }
            write!(f, "{}:{:#06x}", part.tag.file_stem(), part.id)?;
            if depth > 0 {
                write!(f, "#{}", part.index)?;
            }
        }
        Ok(())
    }
}

/// A problem found by [`Archive::check`]. None of these occur in the known
/// game files; they exist to catch mistakes in our understanding of the format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// `index_size + data_size` should be where the plain payloads end.
    SizeMismatch { header_total: usize, plain_end: usize },
    /// Nested directories should all come after the plain payloads.
    NestedBeforePlainEnd { at: usize, plain_end: usize },
    IndexEndMismatch { dir: usize, declared: usize, parsed: usize },
    Gap { dir: usize, from: usize, to: usize },
    Overlap { dir: usize, at: usize, previous_end: usize },
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Issue::SizeMismatch { header_total, plain_end } => {
                write!(f, "header covers {header_total:#x} bytes but plain payloads end at {plain_end:#x}")
            }
            Issue::NestedBeforePlainEnd { at, plain_end } => {
                write!(f, "nested directory at {at:#x} precedes the end of plain payloads {plain_end:#x}")
            }
            Issue::IndexEndMismatch { dir, declared, parsed } => {
                write!(f, "directory @{dir:#x}: index declared to end at {declared:#x}, records end at {parsed:#x}")
            }
            Issue::Gap { dir, from, to } => write!(f, "directory @{dir:#x}: unreferenced bytes {from:#x}..{to:#x}"),
            Issue::Overlap { dir, at, previous_end } => {
                write!(f, "directory @{dir:#x}: entry at {at:#x} overlaps previous entry ending {previous_end:#x}")
            }
        }
    }
}

/// A parsed `.rsc` file. Owns the file bytes; entries borrow from it.
pub struct Archive {
    data: Vec<u8>,
    header: FileHeader,
    root: Directory,
    symbols: Option<SymbolTable>,
}

impl Archive {
    pub fn open(path: impl AsRef<Path>) -> Result<Archive> {
        Archive::from_bytes(std::fs::read(path)?)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Archive> {
        let magic = arr4(&data, 0)?;
        if magic != MAGIC {
            return Err(Error::BadMagic(magic));
        }
        let header = FileHeader {
            index_size: u32_at(&data, 4)?,
            data_size: u32_at(&data, 8)?,
            version: u32_at(&data, 12)?,
        };
        // Root entry offsets are relative to the root directory header at 0x10.
        let root = Directory::parse(&data, FILE_HEADER_LEN, FILE_HEADER_LEN, true, 0)?;
        let symbols = match root.section(Tag::SYMBOLS).and_then(|s| s.entries.first()) {
            Some(e) => Some(SymbolTable::parse(&data[e.range.clone()])?),
            None => None,
        };
        Ok(Archive { data, header, root, symbols })
    }

    pub fn header(&self) -> &FileHeader {
        &self.header
    }

    pub fn root(&self) -> &Directory {
        &self.root
    }

    pub fn symbols(&self) -> Option<&SymbolTable> {
        self.symbols.as_ref()
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// The whole file.
    pub fn raw(&self) -> &[u8] {
        &self.data
    }

    /// The payload bytes of an entry.
    pub fn bytes(&self, entry: &Entry) -> &[u8] {
        &self.data[entry.range.clone()]
    }

    /// A top-level entry by tag and id.
    pub fn get(&self, tag: Tag, id: u16) -> Option<&Entry> {
        self.root.get(tag, id)
    }

    /// The symbolic name of a resource, if the symbol table has one.
    pub fn name_of(&self, tag: Tag, id: u16) -> Option<&str> {
        self.symbols.as_ref()?.name_of(tag, id as u32)
    }

    /// Every entry, depth first, including nested directories themselves
    /// followed by their children.
    pub fn walk(&self) -> Vec<(EntryPath, &Entry)> {
        fn rec<'a>(dir: &'a Directory, prefix: &[PathPart], out: &mut Vec<(EntryPath, &'a Entry)>) {
            for section in &dir.sections {
                for (index, entry) in section.entries.iter().enumerate() {
                    let mut path = prefix.to_vec();
                    path.push(PathPart { tag: section.tag, id: entry.id, index });
                    out.push((EntryPath(path.clone()), entry));
                    if let Some(nested) = &entry.nested {
                        rec(nested, &path, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        rec(&self.root, &[], &mut out);
        out
    }

    /// Verify that the index exactly tiles the file: header sizes add up,
    /// each directory's records end where its header says, and the payloads
    /// cover the data area with no gaps or overlaps.
    pub fn check(&self) -> Vec<Issue> {
        let mut issues = Vec::new();
        let total = self.header.index_size as usize + self.header.data_size as usize;
        let root_entries = || self.root.sections.iter().flat_map(|s| &s.entries);
        let plain_end = root_entries()
            .filter(|e| e.nested.is_none())
            .map(|e| e.range.end)
            .max()
            .unwrap_or(self.root.index_end);
        if total != plain_end {
            issues.push(Issue::SizeMismatch { header_total: total, plain_end });
        }
        for e in root_entries().filter(|e| e.nested.is_some() && e.range.start < plain_end) {
            issues.push(Issue::NestedBeforePlainEnd { at: e.range.start, plain_end });
        }
        check_dir(&self.root, self.data.len(), &mut issues);
        issues
    }
}

fn check_dir(dir: &Directory, end: usize, issues: &mut Vec<Issue>) {
    let table_end = dir.start + DIR_HEADER_LEN + dir.sections.len() * TAG_RECORD_LEN;
    let parsed_index_end = dir.sections.iter().map(|s| s.records.end).max().unwrap_or(table_end);
    if parsed_index_end != dir.index_end {
        issues.push(Issue::IndexEndMismatch { dir: dir.start, declared: dir.index_end, parsed: parsed_index_end });
    }

    let mut ranges: Vec<_> = dir.sections.iter().flat_map(|s| &s.entries).map(|e| e.range.clone()).collect();
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut pos = dir.index_end;
    for r in ranges {
        if r.start > pos {
            issues.push(Issue::Gap { dir: dir.start, from: pos, to: r.start });
        } else if r.start < pos {
            issues.push(Issue::Overlap { dir: dir.start, at: r.start, previous_end: pos });
        }
        pos = pos.max(r.end);
    }
    if pos < end {
        issues.push(Issue::Gap { dir: dir.start, from: pos, to: end });
    }

    for entry in dir.sections.iter().flat_map(|s| &s.entries) {
        if let Some(nested) = &entry.nested {
            check_dir(nested, entry.range.end, issues);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(out: &mut Vec<u8>, offset: u32, size: u32, id: u16, flags: u16) {
        for w in [offset, size, 0] {
            out.extend(w.to_le_bytes());
        }
        out.extend(id.to_le_bytes());
        out.extend(flags.to_le_bytes());
        out.extend(0u32.to_le_bytes());
    }

    fn term(out: &mut Vec<u8>) {
        out.extend([0u8; ENTRY_RECORD_LEN]);
    }

    fn symbols_blob() -> Vec<u8> {
        let name = b"Hello";
        let mut sym = 1u32.to_le_bytes().to_vec();
        sym.push(name.len() as u8);
        sym.extend(name);
        let mut group = b"BMAP".to_vec();
        group.push(6);
        group.extend(b"Bitmap");
        group.extend(1u32.to_le_bytes());
        group.extend((sym.len() as u32 + 4).to_le_bytes());
        group.extend(sym);
        let mut out = ((group.len() + 12) as u32).to_le_bytes().to_vec();
        out.extend(1u32.to_le_bytes());
        out.extend((group.len() as u32 + 4).to_le_bytes());
        out.extend(group);
        out
    }

    /// A miniature container: one plain BMAP, a symbol table and one nested
    /// ANIM directory (holding an ANIM and a BMAP), laid out with the same
    /// conventions as the game files: plain payloads first, nested
    /// directories appended after the size the header declares.
    fn sample() -> Vec<u8> {
        let syms = symbols_blob();
        let index_end = 0x20 + 3 * TAG_RECORD_LEN + 3 * 2 * ENTRY_RECORD_LEN; // 0xB0
        let bmap_at = index_end;
        let syms_at = bmap_at + 5;
        let plain_end = syms_at + syms.len();
        let nested_at = plain_end;
        let nested_index = DIR_HEADER_LEN + 2 * TAG_RECORD_LEN + 2 * 2 * ENTRY_RECORD_LEN;
        let nested_len = nested_index + 2 + 3;
        let total = nested_at + nested_len;

        let mut f = Vec::new();
        f.extend(b"LBRC");
        for w in [index_end as u32, (plain_end - index_end) as u32, 0x201] {
            f.extend(w.to_le_bytes());
        }
        for w in [3u32, index_end as u32, 0, 0] {
            f.extend(w.to_le_bytes());
        }
        for (i, tag) in [Tag::BMAP, Tag::ANIM, Tag::SYMBOLS].iter().enumerate() {
            f.extend(tag.0);
            f.extend(((3 * TAG_RECORD_LEN + i * 2 * ENTRY_RECORD_LEN) as u32).to_le_bytes());
        }
        rec(&mut f, (bmap_at - 0x10) as u32, 5, 1, 1);
        term(&mut f);
        rec(&mut f, (nested_at - 0x10 + 0x10) as u32, nested_len as u32, 2, 3);
        term(&mut f);
        rec(&mut f, (syms_at - 0x10) as u32, syms.len() as u32, 0xffff, 1);
        term(&mut f);
        assert_eq!(f.len(), index_end);

        f.extend(b"hello");
        f.extend(syms);

        for w in [2u32, nested_index as u32, 0, 80] {
            f.extend(w.to_le_bytes());
        }
        f.extend(b"ANIM");
        f.extend((2 * TAG_RECORD_LEN as u32).to_le_bytes());
        f.extend(b"BMAP");
        f.extend(((2 * TAG_RECORD_LEN + 2 * ENTRY_RECORD_LEN) as u32).to_le_bytes());
        rec(&mut f, nested_index as u32, 2, 0x10, 0x20);
        term(&mut f);
        rec(&mut f, nested_index as u32 + 2, 3, 0x11, 0x80);
        term(&mut f);
        f.extend(b"AA");
        f.extend(b"BBB");
        assert_eq!(f.len(), total);
        f
    }

    #[test]
    fn parses_sample_container() {
        let a = Archive::from_bytes(sample()).unwrap();
        assert_eq!(a.header().version, 0x201);
        assert_eq!(a.check(), vec![]);

        let bmap = a.get(Tag::BMAP, 1).unwrap();
        assert_eq!(a.bytes(bmap), b"hello");
        assert_eq!(a.name_of(Tag::BMAP, 1), Some("Hello"));

        let anim = a.get(Tag::ANIM, 2).unwrap();
        let nested = anim.nested.as_ref().expect("nested directory");
        assert_eq!(nested.header.param, 80);
        assert_eq!(a.bytes(nested.get(Tag::ANIM, 0x10).unwrap()), b"AA");
        assert_eq!(a.bytes(nested.get(Tag::BMAP, 0x11).unwrap()), b"BBB");

        let paths: Vec<String> = a.walk().iter().map(|(p, _)| p.to_string()).collect();
        assert_eq!(paths, ["bmap:0x0001", "anim:0x0002", "anim:0x0002/anim:0x0010#0", "anim:0x0002/bmap:0x0011#0", "symbols:0xffff"]);
    }

    #[test]
    fn check_reports_gaps() {
        let mut data = sample();
        data.extend(b"junk");
        let a = Archive::from_bytes(data).unwrap();
        assert!(matches!(a.check().as_slice(), [Issue::Gap { .. }]));
    }

    #[test]
    fn check_reports_header_size_mismatch() {
        let mut data = sample();
        data[8] += 1; // data_size
        let a = Archive::from_bytes(data).unwrap();
        assert!(matches!(a.check().as_slice(), [Issue::SizeMismatch { .. }]));
    }

    #[test]
    fn rejects_bad_magic_and_truncation() {
        assert!(matches!(Archive::from_bytes(b"NOPE0000000000000000".to_vec()), Err(Error::BadMagic(_))));
        let mut data = sample();
        data.truncate(0xC0);
        assert!(Archive::from_bytes(data).is_err());
    }
}
