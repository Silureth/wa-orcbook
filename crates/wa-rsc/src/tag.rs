use std::fmt;

/// A four-byte resource type tag as stored in the file (e.g. `BMAP`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tag(pub [u8; 4]);

impl Tag {
    /// Bitmap (compressed, format not yet decoded).
    pub const BMAP: Tag = Tag(*b"BMAP");
    /// Colour table / palette: u16 count, then RGB triplets.
    pub const CTBL: Tag = Tag(*b"CTBL");
    /// Animation. Top-level entries flagged nested are sub-directories
    /// holding their own `ANIM`/`BMAP`/`WAVE` sections.
    pub const ANIM: Tag = Tag(*b"ANIM");
    pub const EVNT: Tag = Tag(*b"EVNT");
    /// Compiled script bytecode.
    pub const SCRP: Tag = Tag(*b"SCRP");
    pub const DTAB: Tag = Tag(*b"DTAB");
    pub const BUTN: Tag = Tag(*b"BUTN");
    /// Sound, payload starts with `ADP1` (an IMA-ADPCM variant).
    pub const WAVE: Tag = Tag(*b"WAVE");
    pub const VARI: Tag = Tag(*b"VARI");
    /// Text string: u16 length, then Windows-1252 text.
    pub const STR: Tag = Tag(*b"STR ");
    pub const STBL: Tag = Tag(*b"STBL");
    /// Walk map (presumably walkable areas for FreeWalk.dll).
    pub const WMAP: Tag = Tag(*b"WMAP");
    pub const FONT: Tag = Tag(*b"FONT");
    pub const UFI1: Tag = Tag(*b"UFI1");
    /// The per-file symbol table naming resources and engine functions.
    /// Its tag is not ASCII; it appears exactly once in every container.
    pub const SYMBOLS: Tag = Tag([0x87, 0x59, 0x2e, 0x54]);

    pub fn is_printable(&self) -> bool {
        self.0.iter().all(|b| b.is_ascii_graphic() || *b == b' ')
    }

    /// A lowercase, filesystem-friendly name (`"str"`, `"bmap"`, `"symbols"`).
    pub fn file_stem(&self) -> String {
        if *self == Tag::SYMBOLS {
            "symbols".into()
        } else if self.is_printable() {
            String::from_utf8_lossy(&self.0).trim().to_ascii_lowercase()
        } else {
            hex(&self.0)
        }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if *self == Tag::SYMBOLS {
            f.pad("<SYMBOLS>")
        } else if self.is_printable() {
            f.pad(&String::from_utf8_lossy(&self.0))
        } else {
            f.pad(&hex(&self.0))
        }
    }
}

impl fmt::Debug for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Tag({self})")
    }
}
