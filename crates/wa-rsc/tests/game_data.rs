//! Runs against the real game files when available. Set `WA_DATA` to the
//! game's `W4` folder, or keep the engine checkout next to it (`../W4`).
//! Skips (passes) when the data is not present, so CI works without assets.

use std::path::PathBuf;

use wa_rsc::{Archive, Tag};

fn data_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("WA_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4"));
    dir.is_dir().then_some(dir)
}

fn containers(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for sub in std::fs::read_dir(dir).unwrap().flatten() {
        if !sub.path().is_dir() {
            continue;
        }
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let p = f.path();
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn every_container_parses_and_tiles_exactly() {
    let Some(dir) = data_dir() else {
        eprintln!("game data not found; skipping");
        return;
    };
    let files = containers(&dir);
    assert!(!files.is_empty(), "no .rsc files under {}", dir.display());

    let mut entries = 0;
    for path in &files {
        let a = Archive::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let issues = a.check();
        assert!(issues.is_empty(), "{}: {}", path.display(), issues.iter().map(|i| i.to_string()).collect::<Vec<_>>().join("; "));
        assert!(a.symbols().is_some(), "{}: no symbol table", path.display());
        entries += a.walk().len();
    }
    eprintln!("{} containers, {entries} entries", files.len());
}

#[test]
fn known_string_in_scene_125() {
    let Some(dir) = data_dir() else { return };
    let a = Archive::open(dir.join("Warcr125/warcr125.rsc")).unwrap();
    let bg = a.root().section(Tag::BMAP).unwrap().entries[0].id;
    assert_eq!(a.name_of(Tag::BMAP, bg), Some("Background"));
    let s = &a.root().section(Tag::STR).unwrap().entries[0];
    let text = wa_rsc::text::decode_cp1252(&a.bytes(s)[2..]);
    assert!(text.starts_with("Cheap Land Being Sold by the Acre!"));
}
