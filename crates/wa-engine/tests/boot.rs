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

/// Service menu → page 2 → click on the floor: Thrall walks there and the
/// scripts get FWDone at the target (the whole click → script → FreeWalk →
/// animation → FWDone loop); also that hovering a hotspot shows its name
/// in the help line and that the page's sounds play.
#[test]
fn walk_on_page_2() {
    let Some(book) = book() else { return };
    let mut e = Engine::new(book);
    e.enable_service_menu();
    e.vm.budget = Some(10_000_000);
    assert_eq!(e.boot(None), 0);
    e.run_for(1000, 5);
    let click = |e: &mut Engine, x, y| {
        let Engine { vm, world } = e;
        world.mouse_move(vm, x, y);
        world.mouse_button(vm, x, y, false, true);
        world.mouse_button(vm, x, y, false, false);
    };
    click(&mut e, 88, 160); // Adventure Pages: 2
    e.run_for(14_000, 5);
    assert!(e.world.libraries.get(2).is_some(), "page 2 loaded");
    assert_eq!(e.world.walker.pos, (240, 384), "start point");

    // Hovering the platform writes its name ("Platform") into the help
    // line: a 480-wide text sprite at the bottom centre, text centred.
    {
        let Engine { vm, world } = &mut e;
        world.mouse_move(vm, 500, 300);
    }
    e.run_for(500, 5);
    let line = e.world.stage.sprites.iter().find(|s| (s.x, s.y, s.pixels.width) == (80, 450, 480)).expect("help line sprite");
    let px = &line.pixels;
    let cols: Vec<i32> = (0..px.width).filter(|&x| (0..px.height).any(|y| px.data[(y * px.width + x) as usize] != 0)).collect();
    let (left, right) = (cols[0], *cols.last().unwrap());
    assert!(right - left > 60, "text drawn: columns {left}..={right}");
    assert!((left + right - 480).abs() <= 4, "text centred: columns {left}..={right}");
    eprintln!("help line columns {left}..={right}");

    // The page started its ambience (channel 2) and music (channel 3).
    let played = |e: &Engine, what: &str| {
        e.world.trace.iter().any(|t| matches!(t, Trace::Log(m) if m.starts_with("sound ") && m.ends_with(what)))
    };
    assert!(played(&e, "on channel 2") && played(&e, "on channel 3"), "ambience and music started");

    click(&mut e, 470, 420);
    let mut capture = wa_engine::sound::Capture::new(22_050, e.world.now);
    e.run_for_capturing(8_000, 5, &mut capture);
    assert!(played(&e, "on channel 0"), "footsteps");
    let rms = (capture.samples.iter().map(|x| x * x).sum::<f32>() / capture.samples.len() as f32).sqrt();
    assert_eq!(capture.samples.len(), 2 * 22_050 * 8);
    assert!(rms > 0.01, "audible: rms {rms}");
    let done = e.world.trace.iter().rev().find_map(|t| match t {
        Trace::Event { event: 0x12, args, .. } => Some((args[0], args[1])),
        _ => None,
    });
    assert_eq!(done, Some((470, 420)), "FWDone at the clicked point");
    assert_eq!(e.world.walker.pos, (470, 420));
}

/// Service menu → page 5 (the courtyard) → the Mouth verb on the crossbow
/// guard. Thrall talks through a lip-sync animation that restarts itself
/// every few frames; his body sprite must stay on screen throughout (it
/// used to vanish for two frames after each restart).
#[test]
fn talking_keeps_thralls_body() {
    let Some(book) = book() else { return };
    let mut e = Engine::new(book);
    e.enable_service_menu();
    e.vm.budget = Some(10_000_000);
    assert_eq!(e.boot(None), 0);
    let press = |e: &mut Engine, (x, y): (i32, i32), down: bool| {
        let Engine { vm, world } = e;
        world.mouse_move(vm, x, y);
        world.mouse_button(vm, x, y, false, down);
    };
    // The screen point of a button: the hit point nearest its centroid.
    let find = |e: &Engine, pred: &dyn Fn(u16, &str) -> bool| {
        let w = &e.world;
        let pts: Vec<(i32, i32)> = (0..480)
            .step_by(4)
            .flat_map(|y| (0..640).step_by(4).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let (wx, wy) = (x + w.stage.scroll.0, y + w.stage.scroll.1);
                let b = w.buttons.hit(wx, wy, w.stage.object_at(wx, wy) as u32);
                b != 0 && pred(b, &w.name(Tag::BUTN, b as u32))
            })
            .collect();
        let n = pts.len().max(1) as i32;
        let c = pts.iter().fold((0, 0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
        pts.into_iter().min_by_key(|p| (p.0 - c.0).pow(2) + (p.1 - c.1).pow(2))
    };
    e.run_for(1000, 5);
    press(&mut e, (204, 160), true); // Adventure Pages: 5
    press(&mut e, (204, 160), false);
    e.run_for(15_000, 5);
    assert!(e.world.libraries.get(5).is_some(), "page 5 loaded");
    let guard = find(&e, &|b, _| b == 1001).expect("crossbow guard hotspot");
    press(&mut e, guard, true);
    e.run_for(800, 5);
    let mouth = find(&e, &|_, n| n.contains("Mouth")).expect("verb menu");
    press(&mut e, mouth, false);
    let names = |e: &Engine| -> Vec<String> {
        e.world.stage.sprites.iter().map(|s| e.world.name(Tag::BMAP, s.id as u32)).collect()
    };
    let (mut talking, mut missing) = (0, 0);
    for _ in 0..(3000 / 5) {
        let f = e.world.frames;
        e.run_for(5, 5);
        if e.world.frames == f {
            continue;
        }
        let n = names(&e);
        let mouths = n.iter().filter(|s| ["TA10010", "TA10011", "TA10012"].contains(&s.as_str())).count();
        if mouths > 0 {
            talking += 1;
            missing += (!n.iter().any(|s| s == "TA10009")) as usize;
            assert_eq!(mouths, 1, "one mouth frame at a time: {n:?}");
        }
    }
    assert!(talking >= 6, "Thrall talked ({talking} frames)");
    assert_eq!(missing, 0, "body missing in {missing} of {talking} talking frames");
}
