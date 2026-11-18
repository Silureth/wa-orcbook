//! `BOOK.INI`: engine settings and the page ("library") table.
//!
//! ```ini
//! [Common]   StartUp=99  FPS=8  ScriptMem=65536  ScriptStack=4000 …
//! [DLLs]     plug-ins to load (we implement them natively)
//! [Smacks]   id=w4\Cut_Scenes\file.smk
//! [Libs]     id=w4\warcr001\warcr001.rsc
//! ```
//!
//! Paths are Windows-style and case-insensitive; [`Book::resolve`] finds
//! the real file on case-sensitive file systems.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::{Error, Result};

/// One `[Section]` as ordered key/value pairs. Keys keep their case but
/// lookups ignore it. For duplicate keys the first one wins, as with
/// Windows' `GetPrivateProfileString` (BOOK.INI lists 98 and 99 twice).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Section {
    pub entries: Vec<(String, String)>,
}

impl Section {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
    }

    pub fn get_int(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(|v| v.trim().parse().ok())
    }
}

#[derive(Debug, Clone)]
pub struct Book {
    /// The game's root folder (where BOOK.INI lives).
    pub root: PathBuf,
    pub sections: Vec<(String, Section)>,
}

impl Book {
    pub fn open(path: impl AsRef<Path>) -> Result<Book> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|e| Error::Io(path.to_path_buf(), e))?;
        let text: String = bytes.iter().map(|&b| b as char).collect();
        let root = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        Ok(Book::parse(&text, root))
    }

    pub fn parse(text: &str, root: PathBuf) -> Book {
        let mut sections: Vec<(String, Section)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                sections.push((name.trim().to_string(), Section::default()));
            } else if let Some((k, v)) = line.split_once('=')
                && let Some((_, s)) = sections.last_mut() {
                    let key = k.trim().to_string();
                    if s.get(&key).is_none() {
                        s.entries.push((key, v.trim().to_string()));
                    }
                }
        }
        Book { root, sections }
    }

    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, s)| s)
    }

    pub fn common(&self, key: &str) -> Option<i64> {
        self.section("Common")?.get_int(key)
    }

    /// The first page to load.
    pub fn startup_page(&self) -> Option<u32> {
        self.common("StartUp").map(|v| v as u32)
    }

    /// Script memory size: `ScriptMem` + `ScriptStack` (engine defaults 6000 + 2000).
    pub fn script_memory(&self) -> (usize, usize) {
        let mem = self.common("ScriptMem").unwrap_or(6000).max(0) as usize;
        let stack = self.common("ScriptStack").unwrap_or(2000).max(0) as usize;
        (mem, stack)
    }

    pub fn fps(&self) -> u32 {
        self.common("FPS").unwrap_or(8).clamp(1, 1000) as u32
    }

    fn numbered(&self, section: &str) -> BTreeMap<u32, String> {
        self.section(section)
            .map(|s| s.entries.iter().filter_map(|(k, v)| Some((k.trim().parse().ok()?, v.clone()))).collect())
            .unwrap_or_default()
    }

    /// Page id → container path as written in the ini.
    pub fn libraries(&self) -> BTreeMap<u32, String> {
        self.numbered("Libs")
    }

    /// Smacker id → video path as written in the ini.
    pub fn smacks(&self) -> BTreeMap<u32, String> {
        self.numbered("Smacks")
    }

    /// Find a file given a Windows-style relative path, matching each
    /// component case-insensitively.
    pub fn resolve(&self, windows_path: &str) -> Option<PathBuf> {
        let mut at = self.root.clone();
        for part in windows_path.split(['\\', '/']).filter(|p| !p.is_empty()) {
            let exact = at.join(part);
            if exact.exists() {
                at = exact;
                continue;
            }
            let found = std::fs::read_dir(&at)
                .ok()?
                .flatten()
                .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?;
            at = found.path();
        }
        Some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "[Common]\r\nStartUp=99\r\nFPS=8\r\nScriptMem=65536\r\nScriptStack=4000\r\n\r\n[DLLs]\r\n0=w4\\Play44.dll\r\n;6=w4\\ckauser.dll\r\n\r\n[Libs]\r\n99=w4\\warcr099\\warcr099.rsc\r\n1=w4\\warcr001\\warcr001.rsc\r\n99=w4\\other.rsc\r\n";

    #[test]
    fn parses_sections_case_insensitively() {
        let b = Book::parse(SAMPLE, PathBuf::from("/game"));
        assert_eq!(b.startup_page(), Some(99));
        assert_eq!(b.fps(), 8);
        assert_eq!(b.script_memory(), (65536, 4000));
        assert_eq!(b.section("common").unwrap().get("startup"), Some("99"));
        let libs = b.libraries();
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[&99], "w4\\warcr099\\warcr099.rsc", "first duplicate wins");
        assert_eq!(b.section("DLLs").unwrap().entries.len(), 1, "comments skipped");
    }
}
