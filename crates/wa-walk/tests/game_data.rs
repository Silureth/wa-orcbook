//! Parses every walk map in the real game data when available.

use std::path::PathBuf;

use wa_rsc::{Archive, Tag};
use wa_walk::WalkMap;

fn data_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("WA_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4"));
    dir.is_dir().then_some(dir)
}

#[test]
fn every_walk_map_parses() {
    let Some(dir) = data_dir() else {
        eprintln!("game data not found; skipping");
        return;
    };
    let (mut maps, mut empty, mut portals, mut versions) = (0, Vec::new(), 0, std::collections::BTreeMap::new());
    for sub in std::fs::read_dir(&dir).unwrap().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let path = f.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                continue;
            }
            let a = Archive::open(&path).unwrap();
            for (p, e) in a.walk() {
                if p.last().tag != Tag::WMAP {
                    continue;
                }
                if e.is_empty() {
                    empty.push(format!("{} {p}", path.display()));
                    continue;
                }
                let m = WalkMap::parse(a.bytes(e)).unwrap_or_else(|err| panic!("{} {p}: {err}", path.display()));
                assert!(m.depth.windows(2).all(|w| w[0].0 > w[1].0), "{} {p}: depth not descending", path.display());
                assert_eq!(m.header, [90, 15, 10, 5]);
                assert!(m.cells.iter().any(|&c| c != 0), "{} {p}: no walkable cell", path.display());
                *versions.entry(m.version).or_insert(0) += 1;
                portals += m.portals.len();
                maps += 1;
            }
        }
    }
    eprintln!("{maps} walk maps ({versions:?}), {portals} portals; empty entries: {empty:?}");
    assert_eq!(maps + empty.len(), 115);
}
