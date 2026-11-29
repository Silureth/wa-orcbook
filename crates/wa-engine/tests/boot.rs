//! Boot the start page of the real game (when `../BOOK.INI` is present)
//! and fire its library-load event, recording what the scripts ask for.

use std::path::PathBuf;

use wa_engine::{Book, Engine, Trace, msg};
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

fn press(e: &mut Engine, (x, y): (i32, i32), down: bool) {
    let Engine { vm, world } = e;
    world.mouse_move(vm, x, y);
    world.mouse_button(vm, x, y, false, down);
}

/// The screen point of a button: the hit point nearest its centroid.
fn find(e: &Engine, pred: &dyn Fn(u16, &str) -> bool) -> Option<(i32, i32)> {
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
}

/// The service menu's Adventure Pages button for `page` (at `at`), then wait
/// for the page to load.
fn open_page(page: u32, at: (i32, i32)) -> Option<Engine> {
    let mut e = Engine::new(book()?);
    e.enable_service_menu();
    e.vm.budget = Some(10_000_000);
    assert_eq!(e.boot(None), 0);
    e.run_for(1000, 5);
    press(&mut e, at, true);
    press(&mut e, at, false);
    e.run_for(7000, 5);
    assert!(e.world.libraries.get(page).is_some(), "page {page} loaded");
    Some(e)
}

/// Page 3: Eye on the bulletin board opens close-up page 102. Leaving
/// page 3 runs wFreePrevPage, which stops every animation and loops until
/// GetAnimList reports none left; stopped animations must drop out of the
/// list at once, or the script spins and the game freezes (user report;
/// the rat hole on page 1 → page 130 froze the same way).
#[test]
fn bulletin_board_opens_page_102() {
    let Some(mut e) = open_page(3, (125, 160)) else { return };
    e.run_for(8000, 5);
    e.world.trace.clear();
    let board = find(&e, &|b, _| b == 1005).expect("bulletin board hotspot");
    press(&mut e, board, true);
    e.run_for(800, 5);
    let eye = find(&e, &|_, n| n.contains("Eye")).expect("verb menu");
    press(&mut e, eye, false);
    e.run_for(6000, 5);
    let w = &e.world;
    let spun: Vec<_> = w.trace.iter().map(|t| w.describe(t)).filter(|s| s.contains("Budget")).collect();
    assert!(spun.is_empty(), "a script spun: {spun:?}");
    assert!(w.libraries.get(102).is_some(), "page 102 loaded");
    assert!(w.cursor.shown, "the cursor came back");
}

/// Page 1: Esc skips Thrall's opening monologue. The Esc handler skips
/// `_AnimID` only once it has advanced, comparing GetAnimInfo's
/// remaining-frame count with the one taken at its start; that count
/// used to be a constant, so Esc did nothing (user report).
#[test]
fn escape_skips_the_page_1_monologue() {
    let Some(mut e) = open_page(1, (48, 160)) else { return };
    let monologue = |e: &Engine| {
        e.world.anims.list.iter().any(|i| i.live() && e.world.name(Tag::ANIM, i.handle & 0xFFFF) == "A01AB_From_101")
    };
    assert!(monologue(&e), "the monologue plays");
    assert!(e.world.cursor.hidden, "the cursor is hidden during it");
    let Engine { vm, world } = &mut e;
    for m in [msg::KEY_DOWN, msg::KEY_CHAR, msg::KEY_UP] {
        world.key(vm, m, 27, 1, 0);
    }
    e.run_for(500, 5);
    assert!(!monologue(&e), "Esc stopped the monologue");
    assert!(!e.world.cursor.hidden, "the cursor is back");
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

/// Sound menu, "Display text": after clicking ON/OFF, exactly one ON and
/// one OFF button are on screen, in the row the menu opened with. The
/// game data draws the toggled state 41 px too high (PlayWin shows the
/// stray pair over the music slider too); `fixes.rs` corrects it.
#[test]
fn text_toggle_stays_in_its_row() {
    let Some(mut e) = open_page(2, (88, 160)) else { return };
    e.run_for(8000, 5);
    // Inventory bar, the book (games menu), Sound.
    for at in [(14, 20), (62, 45), (316, 250)] {
        press(&mut e, at, true);
        press(&mut e, at, false);
        e.run_for(2000, 5);
    }
    // The ON/OFF bitmaps MENU35–38 that are on screen, as (id, y).
    let buttons = |e: &Engine| -> Vec<(u16, i32)> {
        let mut v: Vec<_> =
            e.world.stage.sprites.iter().filter(|s| (0x76C4..=0x76C7).contains(&s.id) && s.y < 480).map(|s| (s.id, s.y)).collect();
        v.sort();
        v
    };
    let opened = buttons(&e);
    assert_eq!(opened.len(), 2, "the sound menu shows ON and OFF: {opened:?}");
    for at in [(474, 334), (400, 334)] {
        press(&mut e, at, true);
        press(&mut e, at, false);
        e.run_for(2000, 5);
        let now = buttons(&e);
        assert_eq!(now.len(), 2, "one ON/OFF pair after clicking {at:?}: {now:?}");
        assert!(now.iter().all(|&(_, y)| (319..=321).contains(&y)), "in the menu's row: {now:?}");
    }
    assert_eq!(buttons(&e), opened, "toggling twice restores the menu as opened");
}

/// Games menu → Save shows a 64×48 thumbnail of the game screen at
/// (410, 50). It's made with RenderSprite2Sprite, whose scale argument is
/// a float; before that service existed the thumbnail stayed empty.
#[test]
fn save_menu_shows_a_thumbnail() {
    let Some(mut e) = open_page(2, (88, 160)) else { return };
    e.run_for(8000, 5);
    // Inventory bar, the book (games menu), Save.
    for at in [(14, 20), (62, 45), (316, 195)] {
        press(&mut e, at, true);
        press(&mut e, at, false);
        e.run_for(2000, 5);
    }
    let thumb = e.world.stage.sprites.iter().find(|s| (s.x, s.y, s.w, s.h) == (410, 50, 64, 48)).expect("thumbnail sprite");
    let drawn = thumb.pixels.data.iter().filter(|&&p| p != 0).count();
    assert!(drawn > 64 * 48 * 9 / 10, "the thumbnail shows the screen ({drawn} pixels drawn)");
}

/// Page 34 swaps Thrall's sprite set: it disables page 211 and enables
/// 213, whose own wFWInit handler (0x8A0A) must answer although 211 was
/// loaded later. Its binding used to win and point at a script in the
/// disabled page, so the walk setup never ran.
#[test]
fn page_34_uses_the_enabled_thrall_set() {
    let Some(mut e) = open_page(34, (164, 219)) else { return };
    e.run_for(3000, 5);
    let w = &e.world;
    assert!(!w.libraries.is_enabled(211) && w.libraries.is_enabled(213), "page 34 swapped the sets");
    let missing: Vec<_> = w.trace.iter().map(|t| w.describe(t)).filter(|s| s.contains("MissingScript")).collect();
    assert!(missing.is_empty(), "{missing:?}");
    assert!(
        w.trace.iter().any(|t| matches!(t, Trace::Event { script: 0x8A0A, .. })),
        "Warcr213's onwFWInit ran"
    );
}

/// F12 saves a screenshot: the scripts render the screen into a sprite,
/// ask for a name, and on Enter write it with SaveSprite plus a BMP
/// header and palette of their own. The result must be a valid 640×480
/// 8-bit BMP of the game screen, in its colours.
#[test]
fn f12_saves_a_bmp_screenshot() {
    let Some(mut e) = open_page(2, (88, 160)) else { return };
    let dir = std::env::temp_dir().join(format!("orcbook-f12-{}", std::process::id()));
    e.set_ini("Common", "SaveDir", dir.to_str().unwrap());
    e.run_for(8000, 5);
    for code in [123, 13] {
        let Engine { vm, world } = &mut e;
        for m in [msg::KEY_DOWN, msg::KEY_CHAR, msg::KEY_UP] {
            world.key(vm, m, code, 1, 0);
        }
        e.run_for(1000, 5);
    }
    let files: Vec<_> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|f| f.path()).collect()).unwrap_or_default();
    let bmp = files.iter().find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bmp")));
    let bytes = std::fs::read(bmp.unwrap_or_else(|| panic!("a .bmp in {files:?}"))).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(&bytes[..2], b"BM");
    assert_eq!(bytes.len(), 1078 + 640 * 480);
    let colours: std::collections::HashSet<u8> = bytes[1078..].iter().copied().collect();
    assert!(colours.len() > 50, "a real picture ({} colours)", colours.len());
    // The palette comes from GetPaletteFragment, which used to hand the
    // scripts all zeros (black; also cutscene palettes after a pause).
    let lit = bytes[54..1078].chunks(4).filter(|c| c[..3] != [0, 0, 0]).count();
    assert!(lit > 200, "the palette has colours ({lit} of 256 non-black)");
}

/// Pausing a cutscene (Space) saves its palette with GetPaletteFragment
/// and resuming restores it. GetPaletteFragment used to return zeros, so
/// the video stayed black after a pause until its next palette change.
#[test]
fn cutscene_keeps_its_colours_after_a_pause() {
    let Some(mut e) = open_page(101, (47, 298)) else { return };
    e.run_for(20_000, 5);
    assert!(!e.world.videos.is_empty(), "the intro plays");
    for _ in 0..2 {
        let Engine { vm, world } = &mut e;
        for m in [msg::KEY_DOWN, msg::KEY_CHAR, msg::KEY_UP] {
            world.key(vm, m, 32, 1, 0);
        }
        e.run_for(500, 5);
    }
    let lit = e.world.palette.output().iter().filter(|c| **c != [0, 0, 0]).count();
    assert!(lit > 200, "the video's palette is back ({lit} of 256 colours lit)");
}

/// An override pack replaces page 2's background (an indexed PNG, used as
/// palette indices) and its ambience (a WAV), found by container and name.
#[test]
fn override_pack_replaces_a_background_and_a_sound() {
    let Some(book) = book() else { return };
    let dir = std::env::temp_dir().join(format!("orcbook-pack-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Warcr002/bmap")).unwrap();
    std::fs::create_dir_all(dir.join("warcr002/WAVE")).unwrap();
    let mut enc = png::Encoder::new(std::fs::File::create(dir.join("Warcr002/bmap/Background.png")).unwrap(), 1280, 480);
    enc.set_color(png::ColorType::Indexed);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_palette(vec![0; 768]);
    enc.write_header().unwrap().write_image_data(&vec![7; 1280 * 480]).unwrap();
    let pcm = wa_audio::Pcm { sample_rate: 22050, channels: 1, samples: vec![1000; 22050] };
    wa_audio::write_wav(std::fs::File::create(dir.join("warcr002/WAVE/p02amb.wav")).unwrap(), &pcm).unwrap();

    let mut e = Engine::new(book);
    assert_eq!(e.load_overrides(&dir).unwrap(), 2);
    e.enable_service_menu();
    e.vm.budget = Some(10_000_000);
    assert_eq!(e.boot(None), 0);
    e.run_for(1000, 5);
    press(&mut e, (88, 160), true); // Adventure Pages: 2
    press(&mut e, (88, 160), false);
    e.run_for(8000, 5);
    std::fs::remove_dir_all(&dir).ok();

    let bg = e.world.stage.background.as_ref().expect("a background");
    assert!(bg.data.iter().all(|&p| p == 7), "the background is the override");
    let amb = e.world.libraries.find(Tag::WAVE, 0x07FB).map(|(l, _)| l.id);
    assert_eq!(amb, Some(2), "P02Amb comes from page 2");
    let clip = e.world.wave_clip(0x07FB).expect("P02Amb");
    assert_eq!((clip.rate, clip.channels, clip.samples.len()), (22050, 1, 22050), "the sound is the override");
    assert!(e.world.overrides.as_ref().unwrap().problems.lock().unwrap().is_empty());
}

/// Page 8: Thrall's replies in Gazlowe's samophlange menu are temporary
/// text-to-speech recordings. With the data fixes on they play silent
/// (same length; a08_01c keeps its first 1.5 s of handling sounds); with
/// them off they are the original recordings.
#[test]
fn samophlange_menu_tts_lines_are_silenced() {
    let Some(mut e) = open_page(8, (320, 159)) else { return };
    let lib = e.world.libraries.get(8).expect("page 8");
    let id = |name: &str| {
        let s = lib.archive.symbols().unwrap().group(Tag::WAVE).unwrap();
        s.symbols.iter().find(|x| x.name == name).map(|x| x.id as u16).unwrap_or_else(|| panic!("{name}"))
    };
    let ids: Vec<(&str, u16)> = ["s01", "s02", "s03", "s04", "a08_01c"].iter().map(|n| (*n, id(n))).collect();
    let loud = |samples: &[i16]| samples.iter().filter(|s| s.unsigned_abs() > 100).count();
    for &(name, wave) in &ids {
        let fixed = e.world.wave_clip(wave).unwrap();
        e.world.fix_data = false;
        let original = e.world.wave_clip(wave).unwrap();
        e.world.fix_data = true;
        assert_eq!(fixed.samples.len(), original.samples.len(), "{name} keeps its length");
        assert!(loud(&original.samples) > 1000, "{name}: the original has a voice");
        let keep = if name == "a08_01c" { (1.5 * fixed.rate as f64) as usize } else { 0 };
        assert_eq!(loud(&fixed.samples[keep..]), 0, "{name}: the voice is silenced");
        assert_eq!(&fixed.samples[..keep], &original.samples[..keep], "{name}: the lead-in stays");
    }
    // Another page 8 voice line is untouched.
    let other = id("A08_01");
    assert!(loud(&e.world.wave_clip(other).unwrap().samples) > 1000);
}

/// Save a game in slot 1 through the menus, then open the Load menu: it
/// shows the slot's thumbnail at (410, 50). The developers disabled this
/// (Menu_ShootLoad compiles to `return 0;`); the engine does its job from
/// the surviving source. Moving to an empty slot removes the thumbnail,
/// and with the data fixes off the Load menu stays as the original had it.
#[test]
fn load_menu_shows_save_thumbnails() {
    let thumb_after = |fix: bool| -> Option<(usize, usize)> {
        let mut e = open_page(2, (88, 160))?;
        e.world.fix_data = fix;
        let dir = std::env::temp_dir().join(format!("orcbook-thumb-{}-{fix}", std::process::id()));
        e.set_ini("Common", "SaveDir", dir.to_str().unwrap());
        e.run_for(8000, 5);
        let click = |e: &mut Engine, at: (i32, i32), ms: i64| {
            press(e, at, true);
            press(e, at, false);
            e.run_for(ms, 5);
        };
        let thumb = |e: &Engine| {
            e.world.stage.sprites.iter().find(|s| (s.x, s.y, s.w, s.h) == (410, 50, 64, 48) && s.id != 800).map(|s| s.pixels.data.iter().filter(|&&p| p != 0).count())
        };
        // Inventory bar, the book, Save; slot 1, a name, SAVE.
        for at in [(14, 20), (62, 45), (316, 195), (300, 188)] {
            click(&mut e, at, 2000);
        }
        for c in "TEST".chars() {
            let Engine { vm, world } = &mut e;
            for m in [msg::KEY_DOWN, msg::KEY_CHAR, msg::KEY_UP] {
                world.key(vm, m, c as i32, 1, 0);
            }
            e.run_for(200, 5);
        }
        click(&mut e, (168, 370), 3000);
        assert!(dir.join("Save0001").exists(), "slot 1 saved");
        // Inventory bar, the book, Load (slot 1 is selected).
        for at in [(14, 20), (62, 45), (316, 140)] {
            click(&mut e, at, 2000);
        }
        let on_slot_1 = thumb(&e).unwrap_or(0);
        click(&mut e, (300, 168), 1000); // slot 2, empty
        let on_slot_2 = thumb(&e).unwrap_or(0);
        std::fs::remove_dir_all(&dir).ok();
        Some((on_slot_1, on_slot_2))
    };
    let Some((slot1, slot2)) = thumb_after(true) else { return };
    assert!(slot1 > 64 * 48 * 9 / 10, "slot 1's thumbnail is shown ({slot1} pixels)");
    assert_eq!(slot2, 0, "an empty slot shows none");
    let (orig1, _) = thumb_after(false).unwrap();
    assert_eq!(orig1, 0, "the original shows no thumbnail");
}

/// The leak's original cutscenes use Smacker's own audio codec (DPCM), not
/// the remaster's Bink audio. Play them instead of the remaster (if they
/// are present in W4/original_Cut_Scenes; 17 and 22 were never in the leak)
/// and check that page 103 plays its cutscene with sound.
#[test]
fn original_cutscene_plays_with_sound() {
    let Some(book) = book() else { return };
    let originals = book.root.join("W4/original_Cut_Scenes");
    if !originals.join("Mix_complete03.smk").exists() {
        return;
    }
    let mut e = Engine::new(book);
    assert_eq!(e.use_cutscene_folder(&originals).unwrap(), 18, "all but 17 and 22");
    e.enable_service_menu();
    e.vm.budget = Some(10_000_000);
    assert_eq!(e.boot(None), 0);
    e.run_for(1000, 5);
    press(&mut e, (47, 342), true); // Cut Scenes: 103
    press(&mut e, (47, 342), false);
    let mut capture = wa_engine::sound::Capture::new(22050, e.world.now);
    e.run_for_capturing(10_000, 5, &mut capture);
    assert!(!e.world.videos.is_empty() || e.world.libraries.get(103).is_some(), "the cutscene page ran");
    let tail = &capture.samples[capture.samples.len() / 2..];
    let rms = (tail.iter().map(|&s| (s * s) as f64).sum::<f64>() / tail.len() as f64).sqrt();
    assert!(rms > 0.01, "the cutscene is audible (rms {rms:.4})");
}
