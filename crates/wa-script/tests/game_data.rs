//! Parses every script and event binding in the real game data when
//! available (`WA_DATA` or `../W4` next to the engine checkout).

use std::path::PathBuf;

use wa_rsc::{Archive, Tag};
use wa_script::{EventBinding, Script};

fn data_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("WA_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4"));
    dir.is_dir().then_some(dir)
}

#[test]
fn every_script_and_event_parses() {
    let Some(dir) = data_dir() else {
        eprintln!("game data not found; skipping");
        return;
    };
    let (mut scripts, mut events, mut lines) = (0, 0, 0);
    for sub in std::fs::read_dir(&dir).unwrap().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let path = f.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                continue;
            }
            let a = Archive::open(&path).unwrap();
            for (p, e) in a.walk() {
                match p.last().tag {
                    Tag::SCRP => {
                        let s = Script::parse(a.bytes(e)).unwrap_or_else(|err| panic!("{} {p}: {err}", path.display()));
                        lines += s.source.lines().count();
                        scripts += 1;
                    }
                    Tag::EVNT => {
                        EventBinding::parse(a.bytes(e)).unwrap_or_else(|err| panic!("{} {p}: {err}", path.display()));
                        events += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    eprintln!("{scripts} scripts ({lines} source lines), {events} event bindings");
    assert_eq!(scripts, 5_695);
    assert_eq!(events, 3_260);
}
