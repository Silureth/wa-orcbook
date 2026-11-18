//! Boot the start page of the real game (when `../BOOK.INI` is present)
//! and fire its library-load event, recording what the scripts ask for.

use std::path::PathBuf;

use wa_engine::{Book, Engine, Trace};
use wa_rsc::Tag;

fn book() -> Option<Book> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../BOOK.INI");
    p.exists().then(|| Book::open(p).unwrap())
}

#[test]
fn start_page_loads_and_runs_its_load_handler() {
    let Some(book) = book() else {
        eprintln!("game data not found; skipping");
        return;
    };
    let mut e = Engine::new(book);
    e.vm.budget = Some(1_000_000);
    assert_eq!(e.boot(None), 0);
    assert!(!e.world.events.is_empty());

    let w = &e.world;
    let events: Vec<String> = w
        .trace
        .iter()
        .filter_map(|t| match t {
            Trace::Event { event, script, .. } => {
                Some(format!("{} -> {}", w.name(Tag::EVNT, *event), w.name(Tag::SCRP, *script)))
            }
            _ => None,
        })
        .collect();
    eprintln!("events: {events:#?}");
    let unhandled: Vec<String> =
        w.unhandled.iter().map(|(id, n)| format!("{} x{n}", w.name(Tag::EVNT, *id))).collect();
    eprintln!("unhandled services: {unhandled:?}");
    let warnings: Vec<&Trace> = w.trace.iter().filter(|t| matches!(t, Trace::Warning(_))).collect();
    eprintln!("warnings: {warnings:?}");
    assert!(events.iter().any(|e| e.starts_with("xLibraryLoad")));
    assert!(!w.unhandled.contains_key(&wa_engine::msg::KA_GET_INI_STRING), "KAGetIniString is implemented");
}

#[test]
fn service_menu_switch_takes_the_menu_path() {
    let Some(book) = book() else { return };
    let mut e = Engine::new(book);
    e.enable_service_menu();
    e.vm.budget = Some(1_000_000);
    assert_eq!(e.boot(None), 0);
    // The menu path activates its menu buttons (Button:AdvPages …).
    let active = ["AdvPages", "CutScenes", "GameStart", "ServicePages"];
    for name in active {
        let id = (1..0xFFFFu16).find(|&i| e.world.libraries.name_of(Tag::BUTN, i as u32) == Some(name)).unwrap();
        assert_ne!(e.world.buttons.hit_id_active(id), None, "{name} active");
    }
    assert!(e.world.stage.background.is_some(), "background set");
}

/// Every BUTN in the game parses, and its declared word count fits exactly.
#[test]
fn every_button_parses() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4");
    if !dir.is_dir() {
        return;
    }
    let mut kinds = std::collections::BTreeMap::new();
    let mut n = 0;
    for sub in std::fs::read_dir(&dir).unwrap().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let path = f.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                continue;
            }
            let a = wa_rsc::Archive::open(&path).unwrap();
            for (p, e) in a.walk() {
                if p.last().tag != Tag::BUTN {
                    continue;
                }
                let bytes = a.bytes(e);
                let b = wa_engine::buttons::Button::parse(e.id, bytes)
                    .unwrap_or_else(|| panic!("{} {p}: unparsable", path.display()));
                let count = u16::from_le_bytes([bytes[14], bytes[15]]) as usize;
                assert_eq!(bytes.len(), 16 + 2 * count, "{} {p}: size", path.display());
                let kind = match b.shape {
                    wa_engine::buttons::Shape::Rect { .. } => "rect",
                    wa_engine::buttons::Shape::Ellipse { .. } => "ellipse",
                    wa_engine::buttons::Shape::Polygon(_) => "polygon",
                    wa_engine::buttons::Shape::Objects(_) => "objects",
                    wa_engine::buttons::Shape::None(_) => "none",
                };
                *kinds.entry(kind).or_insert(0) += 1;
                n += 1;
            }
        }
    }
    eprintln!("{n} buttons: {kinds:?}");
    assert_eq!(n, 1188);
}

/// Every DTAB parses, with its TTAB block, to the exact end of the resource.
#[test]
fn every_table_parses() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4");
    if !dir.is_dir() {
        return;
    }
    let mut n = 0;
    for sub in std::fs::read_dir(&dir).unwrap().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let path = f.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                continue;
            }
            let a = wa_rsc::Archive::open(&path).unwrap();
            for (p, e) in a.walk() {
                if p.last().tag != Tag::DTAB {
                    continue;
                }
                let bytes = a.bytes(e);
                let t = wa_engine::tables::Table::parse(bytes).unwrap_or_else(|| panic!("{} {p}", path.display()));
                let cells = (t.cols * t.rows) as usize;
                assert_eq!(t.types.len(), cells, "{} {p}: TTAB", path.display());
                assert_eq!(bytes.len(), 32 + 8 * cells, "{} {p}: size", path.display());
                n += 1;
            }
        }
    }
    eprintln!("{n} tables");
    assert_eq!(n, 851);
}
