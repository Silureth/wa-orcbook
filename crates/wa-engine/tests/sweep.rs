//! Whole-game sweeps through the service menu, for finding freezes and
//! missing pieces after engine changes. Slow, so ignored by default:
//!
//! ```text
//! cargo test --release -p wa-engine --test sweep -- --ignored --nocapture
//! ```
//!
//! `pages` opens every adventure and cutscene page and lets it run 40 s;
//! `hotspots` (about 15 min) tries Eye, Hand and Mouth on every hotspot of
//! every adventure page, each from a fresh visit. Both print what went
//! wrong, with counts and the first place it happened. Events that only
//! some pages handle show up as "unhandled"; that is normal.

use std::collections::BTreeMap;
use std::path::PathBuf;

use wa_engine::{Book, Engine, Tag, Trace};

fn book() -> Option<Book> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../BOOK.INI");
    p.exists().then(|| Book::open(p).unwrap())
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

/// The service menu cell for a page (Warcr099 onxLRButtonUp: column
/// 1 + (x − 28) / 39; adventure rows 30 px from y 144, cutscene rows 22 px
/// from y 287).
fn menu_point(page: u32) -> (i32, i32) {
    let col = |c: i32| 28 + 39 * (c - 1) + 19;
    if page <= 57 {
        let (r, c) = (((page - 1) / 15) as i32, ((page - 1) % 15 + 1) as i32);
        (col(c), 144 + 30 * r + 15)
    } else {
        let k = (page - 101) as i32;
        (col(k / 6 + 1), 287 + 22 * (k % 6) + 11)
    }
}

fn open(page: u32) -> Option<Engine> {
    let mut e = Engine::new(book()?);
    e.enable_service_menu();
    e.vm.budget = Some(10_000_000);
    e.boot(None);
    e.run_for(1000, 5);
    let p = menu_point(page);
    press(&mut e, p, true);
    press(&mut e, p, false);
    e.run_for(8000, 5);
    Some(e)
}

type Report = BTreeMap<String, (usize, String)>;

/// Note the trace's problems (not per-frame noise or argument-count
/// mismatches, which the original tolerates) under `at`.
fn collect(e: &mut Engine, at: &str, out: &mut Report) {
    let trace = std::mem::take(&mut e.world.trace);
    for t in &trace {
        let key = match t {
            Trace::Unhandled { id, .. } if *id != 0x10 => format!("unhandled {}", e.world.name(Tag::EVNT, *id)),
            Trace::Warning(s) if !s.contains("ArgumentCount") => e.world.describe(t),
            Trace::Log(s) if s.contains("not found") || s.contains("animation 0x") => format!("log {s}"),
            _ => continue,
        };
        out.entry(key).or_insert((0, at.to_string())).0 += 1;
    }
}

fn print(out: &Report) {
    for (k, (n, at)) in out {
        println!("{n:6}  {k}   [first: {at}]");
    }
}

#[test]
#[ignore]
fn pages() {
    if book().is_none() {
        return;
    }
    let mut out = Report::new();
    for p in (1..=57).chain((101..=131).filter(|p| *p != 126)) {
        let mut e = open(p).unwrap();
        if !e.world.trace.iter().any(|t| matches!(t, Trace::PageLoaded(q) if *q == p)) {
            out.insert(format!("page {p} did not load"), (1, String::new()));
            continue;
        }
        e.run_for(40_000, 5);
        collect(&mut e, &format!("page {p}"), &mut out);
    }
    print(&out);
}

#[test]
#[ignore]
fn hotspots() {
    if book().is_none() {
        return;
    }
    let wait_for_cursor = |e: &mut Engine, secs: u32| {
        let mut t = 0;
        while e.world.cursor.hidden && t < secs {
            e.run_for(1000, 5);
            t += 1;
        }
    };
    let mut out = Report::new();
    let mut stuck = Vec::new();
    for p in 1..=57u32 {
        let mut e = open(p).unwrap();
        wait_for_cursor(&mut e, 300);
        let mut spots: Vec<u16> = Vec::new();
        for y in (0..480).step_by(8) {
            for x in (0..640).step_by(8) {
                let w = &e.world;
                let (wx, wy) = (x + w.stage.scroll.0, y + w.stage.scroll.1);
                let b = w.buttons.hit(wx, wy, w.stage.object_at(wx, wy) as u32);
                if b != 0 && w.name(Tag::BUTN, b as u32).to_lowercase().starts_with("hotspot") && !spots.contains(&b) {
                    spots.push(b);
                }
            }
        }
        for &h in &spots {
            for verb in ["Eye", "Hand", "Mouth"] {
                let mut e = open(p).unwrap();
                wait_for_cursor(&mut e, 300);
                e.world.trace.clear();
                let Some(at) = find(&e, &|b, _| b == h) else { continue };
                press(&mut e, at, true);
                e.run_for(800, 5);
                let Some(v) = find(&e, &|_, n| n.contains(verb)) else {
                    press(&mut e, at, false);
                    continue;
                };
                press(&mut e, v, false);
                e.run_for(1000, 5);
                wait_for_cursor(&mut e, 90);
                let here = format!("page {p} {} {verb}", e.world.name(Tag::BUTN, h as u32));
                if e.world.cursor.hidden && e.world.libraries.get(p).is_some() && e.world.videos.is_empty() {
                    stuck.push(here.clone());
                }
                collect(&mut e, &here, &mut out);
            }
        }
        eprintln!("page {p}: {} hotspots", spots.len());
    }
    print(&out);
    for s in &stuck {
        println!("stuck (cursor hidden for 90 s): {s}");
    }
}
