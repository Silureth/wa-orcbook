//! Loaded pages ("libraries" in the engine's terms): the `.rsc`
//! containers listed in `[Libs]`, loaded and freed by scripts.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use wa_rsc::{Archive, Entry, Tag};
use wa_script::Script;

use crate::{Error, Result};

pub struct Library {
    pub id: u32,
    pub path: PathBuf,
    pub archive: Archive,
    /// EnableLibrary: disabled pages stay loaded but lookups skip them.
    pub enabled: bool,
}

impl Library {
    /// A resource in this page: the root directory first, then inside
    /// animation bundles (play44 0x1000DF90).
    pub fn find(&self, tag: Tag, id: u16) -> Option<&Entry> {
        let root = self.archive.root();
        root.get(tag, id).or_else(|| {
            root.sections.iter().flat_map(|s| &s.entries).find_map(|e| e.nested.as_ref()?.get(tag, id))
        })
    }
}

#[derive(Default)]
pub struct Libraries {
    /// In load order.
    loaded: Vec<Library>,
    scripts: HashMap<(u32, u16), Arc<Script>>,
}

impl Libraries {
    pub fn load(&mut self, id: u32, path: PathBuf) -> Result<&Library> {
        if let Some(i) = self.loaded.iter().position(|l| l.id == id) {
            return Ok(&self.loaded[i]);
        }
        let archive = Archive::open(&path).map_err(|e| Error::Archive(path.clone(), e))?;
        self.loaded.push(Library { id, path, archive, enabled: true });
        Ok(self.loaded.last().unwrap())
    }

    pub fn unload(&mut self, id: u32) -> Option<Library> {
        let i = self.loaded.iter().position(|l| l.id == id)?;
        self.scripts.retain(|(lib, _), _| *lib != id);
        Some(self.loaded.remove(i))
    }

    pub fn get(&self, id: u32) -> Option<&Library> {
        self.loaded.iter().find(|l| l.id == id)
    }

    /// Loaded and not disabled by EnableLibrary.
    pub fn is_enabled(&self, id: u32) -> bool {
        self.get(id).is_some_and(|l| l.enabled)
    }

    pub fn ids(&self) -> Vec<u32> {
        self.loaded.iter().map(|l| l.id).collect()
    }

    /// GetRes: enabled pages newest first; the first hit wins.
    pub fn find(&self, tag: Tag, id: u16) -> Option<(&Library, &Entry)> {
        self.loaded.iter().rev().filter(|l| l.enabled).find_map(|l| l.find(tag, id).map(|e| (l, e)))
    }

    /// EnableLibrary (`id` 0 = all pages).
    pub fn set_enabled(&mut self, id: u32, on: bool) {
        for l in self.loaded.iter_mut().filter(|l| id == 0 || l.id == id) {
            l.enabled = on;
        }
    }

    /// Like [`Libraries::find`], but inside an animation bundle return every
    /// entry with the id: the chunks of a streamed `WAVE` share one id.
    pub fn find_chunks(&self, tag: Tag, id: u16) -> Option<(&Library, Vec<&Entry>)> {
        self.loaded.iter().rev().filter(|l| l.enabled).find_map(|l| {
            let root = l.archive.root();
            if let Some(e) = root.get(tag, id) {
                return Some((l, vec![e]));
            }
            root.sections.iter().flat_map(|s| &s.entries).find_map(|e| {
                let chunks: Vec<&Entry> =
                    e.nested.as_ref()?.section(tag)?.entries.iter().filter(|c| c.id == id).collect();
                (!chunks.is_empty()).then_some((l, chunks))
            })
        })
    }

    pub fn bytes(&self, tag: Tag, id: u16) -> Option<&[u8]> {
        self.find(tag, id).map(|(l, e)| l.archive.bytes(e))
    }

    /// A parsed script, cached per page.
    pub fn script(&mut self, id: u32) -> Option<Arc<Script>> {
        let id16 = u16::try_from(id).ok()?;
        let (lib, entry) = self.find(Tag::SCRP, id16)?;
        let key = (lib.id, id16);
        if let Some(s) = self.scripts.get(&key) {
            return Some(s.clone());
        }
        let script = Arc::new(Script::parse(lib.archive.bytes(entry)).ok()?);
        self.scripts.insert(key, script.clone());
        Some(script)
    }

    /// A resource's name from the symbol tables of the loaded pages.
    pub fn name_of(&self, tag: Tag, id: u32) -> Option<&str> {
        self.loaded.iter().rev().find_map(|l| l.archive.symbols()?.name_of(tag, id))
    }
}
