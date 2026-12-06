//! The launcher: a settings screen in the game's own look (the main
//! menu's stone wall and the game's fonts), shown in the
//! player window before the game starts. Its choices are saved to
//! `orcbook.ini` (see `settings.rs`).

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use wa_engine::Book;
use wa_gfx::{Bitmap, Font, Palette};
use wa_rsc::{Archive, Tag};

use crate::screen::{H, W};
use crate::settings::Settings;

/// Pictures, fonts and colours from the game data.
pub struct Assets {
    background: Vec<u8>,
    palette: [[u8; 3]; 256],
    /// Each colour → the palette colour nearest to it at 35 % brightness.
    dark: [u8; 256],
    fonts: HashMap<String, Font>,
}

fn open_page(book: &Book, page: u32) -> Result<Archive> {
    let rel = book
        .section("Libs")
        .and_then(|s| s.get(&page.to_string()))
        .with_context(|| format!("BOOK.INI lists no page {page}"))?;
    let path = book.resolve(rel).with_context(|| format!("page {page} ({rel}) not found"))?;
    Archive::open(&path).with_context(|| format!("opening {}", path.display()))
}

fn by_name<'a>(a: &'a Archive, tag: Tag, name: &str) -> Option<&'a [u8]> {
    let id = a.symbols()?.group(tag)?.symbols.iter().find(|s| s.name == name)?.id as u16;
    Some(a.bytes(a.get(tag, id)?))
}

impl Assets {
    pub fn load(book: &Book) -> Result<Assets> {
        let menu = open_page(book, 100)?;
        let system = open_page(book, 99)?;
        let pal = menu
            .root()
            .section(Tag::CTBL)
            .and_then(|s| s.entries.first())
            .and_then(|e| Palette::parse(menu.bytes(e)).ok())
            .context("no palette on page 100")?;
        let mut palette = [[0u8; 3]; 256];
        for (i, c) in pal.colors.iter().take(256).enumerate() {
            palette[i] = *c;
        }
        palette[255] = [255, 255, 255];
        let bg = by_name(&menu, Tag::BMAP, "Background").context("no main menu background")?;
        let bg = Bitmap::decode(bg)?;
        anyhow::ensure!((bg.width, bg.height) == (W as usize, H as usize), "unexpected background size");
        let mut dark = [0u8; 256];
        for (i, d) in dark.iter_mut().enumerate() {
            let target = palette[i].map(|v| v as i32 * 35 / 100);
            let dist = |c: [u8; 3]| (0..3).map(|k| (c[k] as i32 - target[k]).pow(2)).sum::<i32>();
            *d = (0..255).min_by_key(|&j| dist(palette[j])).unwrap_or(0) as u8;
        }
        let mut fonts = HashMap::new();
        for s in system.symbols().and_then(|t| t.group(Tag::UFI1)).map(|g| g.symbols.as_slice()).unwrap_or(&[]) {
            if let Some(f) = system.get(Tag::UFI1, s.id as u16).and_then(|e| Font::parse(system.bytes(e)).ok()) {
                fonts.insert(s.name.clone(), f);
            }
        }
        Ok(Assets { background: bg.pixels, palette, dark, fonts })
    }
}

/// A 640×480 picture in palette indices, with drawing helpers.
pub struct Canvas<'a> {
    pub pixels: Vec<u8>,
    assets: &'a Assets,
}

impl<'a> Canvas<'a> {
    pub fn new(assets: &'a Assets) -> Canvas<'a> {
        Canvas { pixels: assets.background.clone(), assets }
    }

    /// Darken a rectangle (to about a third of its brightness).
    pub fn darken(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        for y in y0.max(0)..y1.min(H as i32) {
            for x in x0.max(0)..x1.min(W as i32) {
                let p = &mut self.pixels[(y * W as i32 + x) as usize];
                *p = self.assets.dark[*p as usize];
            }
        }
    }

    pub fn text_width(&self, font: &str, text: &str) -> i32 {
        let Some(f) = self.assets.fonts.get(font) else { return 0 };
        text.chars().filter_map(|c| f.glyph(cp1252(c))).map(|g| g.advance()).sum()
    }

    /// Draw `text` with its line's top-left at (x, y). Returns the width.
    pub fn text(&mut self, font: &str, text: &str, x: i32, y: i32) -> i32 {
        let Some(f) = self.assets.fonts.get(font) else { return 0 };
        let mut pen = x;
        for c in text.chars() {
            let Some(g) = f.glyph(cp1252(c)) else { continue };
            let (gw, gh) = (g.width as i32, g.height as i32);
            let (x0, y0) = (pen + g.a as i32, y + f.line_height as i32 + g.c as i32 - gh);
            for gy in 0..gh {
                for gx in 0..gw {
                    let v = g.pixels[(gy * gw + gx) as usize];
                    let (px, py) = (x0 + gx, y0 + gy);
                    if v != 0 && (0..W as i32).contains(&px) && (0..H as i32).contains(&py) {
                        self.pixels[(py * W as i32 + px) as usize] = v;
                    }
                }
            }
            pen += g.advance();
        }
        pen - x
    }

    pub fn palette(&self) -> [[u8; 3]; 256] {
        self.assets.palette
    }
}

/// One line of the launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Display,
    Scale,
    Sound,
    Cutscenes,
    FixData,
    Overrides,
    ServiceMenu,
    ShowLauncher,
}

const FIELDS: [Field; 8] = [
    Field::Display,
    Field::Scale,
    Field::Sound,
    Field::Cutscenes,
    Field::FixData,
    Field::Overrides,
    Field::ServiceMenu,
    Field::ShowLauncher,
];

/// What can be pointed at: a line, or a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Row(usize),
    Play,
    Quit,
}

/// What the player has to do after an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Only the picture changed.
    Redraw,
    /// Fullscreen or the window size changed: apply them to the window.
    Window,
    Play,
    Quit,
}

const PANEL: (i32, i32, i32, i32) = (80, 30, 560, 450);
const ROW_TOP: i32 = 118;
const ROW_STEP: i32 = 32;
const LABEL_X: i32 = 112;
const VALUE_RIGHT: i32 = 528;
const BUTTON_Y: i32 = 392;
const PLAY_X: i32 = 220;
const QUIT_X: i32 = 420;
const NORMAL: &str = "Antiq160";
const VALUE: &str = "Antiq161";
const LIT: &str = "Antiq162";

pub struct Launcher {
    assets: Assets,
    pub settings: Settings,
    /// "" (the BOOK.INI cutscenes) and the other folders of cutscenes.
    cutscene_sets: Vec<String>,
    has_overrides: bool,
    title: String,
    hover: Option<Item>,
}

impl Launcher {
    pub fn new(book: &Book, settings: Settings) -> Result<Launcher> {
        let assets = Assets::load(book)?;
        let mut cutscene_sets = vec![String::new()];
        cutscene_sets.extend(cutscene_folders(book));
        let title = book.section("Common").and_then(|s| s.get("WindowTitle")).unwrap_or("").to_string();
        Ok(Launcher {
            assets,
            settings,
            cutscene_sets,
            has_overrides: book.root.join("override").is_dir(),
            title,
            hover: None,
        })
    }

    fn label(f: Field) -> &'static str {
        match f {
            Field::Display => "Display",
            Field::Scale => "Window size",
            Field::Sound => "Sound",
            Field::Cutscenes => "Cutscenes",
            Field::FixData => "Fix data bugs",
            Field::Overrides => "Override pack",
            Field::ServiceMenu => "Developer menu",
            Field::ShowLauncher => "Show this at start",
        }
    }

    fn value(&self, f: Field) -> String {
        let on = |b: bool| if b { "On" } else { "Off" }.to_string();
        let s = &self.settings;
        match f {
            Field::Display => if s.fullscreen { "Fullscreen" } else { "Window" }.into(),
            Field::Scale => format!("{}x", s.scale),
            Field::Sound => on(s.sound),
            Field::Cutscenes if self.cutscene_sets.len() == 1 => "Standard (no other set)".into(),
            Field::Cutscenes if s.cutscenes.is_empty() => "Standard".into(),
            Field::Cutscenes => s.cutscenes.clone(),
            Field::FixData => on(s.fix_data),
            Field::Overrides if !self.has_overrides => "None found".into(),
            Field::Overrides => on(s.overrides),
            Field::ServiceMenu => on(s.service_menu),
            Field::ShowLauncher => if s.show_launcher { "Yes" } else { "No" }.into(),
        }
    }

    /// Step a line's value (forward, or back with `back`).
    fn change(&mut self, f: Field, back: bool) -> Action {
        let s = &mut self.settings;
        match f {
            Field::Display => {
                s.fullscreen = !s.fullscreen;
                return Action::Window;
            }
            Field::Scale => {
                s.scale = if back { (s.scale + 2) % 4 + 1 } else { s.scale % 4 + 1 };
                return Action::Window;
            }
            Field::Sound => s.sound = !s.sound,
            Field::Cutscenes => {
                let n = self.cutscene_sets.len();
                let at = self.cutscene_sets.iter().position(|c| c.eq_ignore_ascii_case(&s.cutscenes)).unwrap_or(0);
                s.cutscenes = self.cutscene_sets[if back { (at + n - 1) % n } else { (at + 1) % n }].clone();
            }
            Field::FixData => s.fix_data = !s.fix_data,
            Field::Overrides if self.has_overrides => s.overrides = !s.overrides,
            Field::Overrides => {}
            Field::ServiceMenu => s.service_menu = !s.service_menu,
            Field::ShowLauncher => s.show_launcher = !s.show_launcher,
        }
        Action::Redraw
    }

    fn item_at(&self, x: i32, y: i32) -> Option<Item> {
        if (LABEL_X - 12..VALUE_RIGHT + 12).contains(&x) && y >= ROW_TOP {
            let row = ((y - ROW_TOP) / ROW_STEP) as usize;
            if row < FIELDS.len() {
                return Some(Item::Row(row));
            }
        }
        if (BUTTON_Y - 6..BUTTON_Y + 38).contains(&y) {
            if (PLAY_X - 70..PLAY_X + 70).contains(&x) {
                return Some(Item::Play);
            }
            if (QUIT_X - 70..QUIT_X + 70).contains(&x) {
                return Some(Item::Quit);
            }
        }
        None
    }

    /// Mouse moved to (x, y) on the 640×480 screen.
    pub fn mouse_move(&mut self, x: i32, y: i32) -> Action {
        let item = self.item_at(x, y);
        if item == self.hover {
            return Action::Redraw;
        }
        self.hover = item;
        Action::Redraw
    }

    /// A mouse button was pressed; `back` for the right button.
    pub fn click(&mut self, x: i32, y: i32, back: bool) -> Action {
        self.hover = self.item_at(x, y);
        self.activate(back)
    }

    fn activate(&mut self, back: bool) -> Action {
        match self.hover {
            Some(Item::Row(r)) => self.change(FIELDS[r], back),
            Some(Item::Play) => Action::Play,
            Some(Item::Quit) => Action::Quit,
            None => Action::Redraw,
        }
    }

    /// Keyboard: arrows move and change, Enter/Space activate, Esc quits.
    pub fn key(&mut self, key: Key) -> Action {
        let order: Vec<Item> = (0..FIELDS.len()).map(Item::Row).chain([Item::Play, Item::Quit]).collect();
        let at = self.hover.and_then(|h| order.iter().position(|&o| o == h));
        match key {
            Key::Up | Key::Down => {
                let n = order.len();
                let next = match (at, key == Key::Down) {
                    (None, true) => 0,
                    (None, false) => n - 2,
                    (Some(i), true) => (i + 1) % n,
                    (Some(i), false) => (i + n - 1) % n,
                };
                self.hover = Some(order[next]);
                Action::Redraw
            }
            Key::Left | Key::Right => match self.hover {
                Some(Item::Row(_)) => self.activate(key == Key::Left),
                Some(Item::Play) | Some(Item::Quit) => {
                    self.hover = Some(if self.hover == Some(Item::Play) { Item::Quit } else { Item::Play });
                    Action::Redraw
                }
                None => Action::Redraw,
            },
            Key::Enter if self.hover.is_none() || matches!(self.hover, Some(Item::Row(_))) => Action::Play,
            Key::Enter | Key::Space => self.activate(false),
            Key::Escape => Action::Quit,
        }
    }

    /// The launcher screen: palette indices and the palette.
    pub fn render(&self) -> (Vec<u8>, [[u8; 3]; 256]) {
        let mut c = Canvas::new(&self.assets);
        let (x0, y0, x1, y1) = PANEL;
        c.darken(x0, y0, x1, y1);
        let centre = |c: &Canvas, font: &str, t: &str| (x0 + x1) / 2 - c.text_width(font, t) / 2;
        // "orcbook" and, in white, the version (as `orcbook --version`).
        let version = concat!(" ", env!("CARGO_PKG_VERSION"));
        let width = c.text_width(VALUE, "orcbook") + c.text_width(NORMAL, version);
        let x = (x0 + x1) / 2 - width / 2;
        let x = x + c.text(VALUE, "orcbook", x, y0 + 12);
        c.text(NORMAL, version, x, y0 + 12);
        if !self.title.is_empty() {
            let x = centre(&c, NORMAL, &self.title);
            c.text(NORMAL, &self.title, x, y0 + 46);
        }
        for (r, &f) in FIELDS.iter().enumerate() {
            let y = ROW_TOP + r as i32 * ROW_STEP;
            let lit = self.hover == Some(Item::Row(r));
            c.text(if lit { LIT } else { NORMAL }, Launcher::label(f), LABEL_X, y);
            let v = self.value(f);
            let w = c.text_width(VALUE, &v);
            c.text(if lit { LIT } else { VALUE }, &v, VALUE_RIGHT - w, y);
        }
        for (item, text, cx) in [(Item::Play, "PLAY", PLAY_X), (Item::Quit, "QUIT", QUIT_X)] {
            let font = if self.hover == Some(item) { LIT } else { VALUE };
            let w = c.text_width(font, text);
            c.darken(cx - 60, BUTTON_Y - 4, cx + 60, BUTTON_Y + 36);
            c.text(font, text, cx - w / 2, BUTTON_Y);
        }
        let palette = c.palette();
        (c.pixels, palette)
    }
}

/// Keys the launcher understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Space,
    Escape,
}

/// Folders other than the BOOK.INI cutscenes' own that hold at least one
/// of its cutscene files: in the game folder, in W4, or inside the
/// standard cutscene folder. Named relative to the game folder or W4 (as
/// `--cutscenes` resolves them).
pub fn cutscene_folders(book: &Book) -> Vec<String> {
    let smacks = book.smacks();
    let names: Vec<String> =
        smacks.values().map(|r| r.rsplit(['\\', '/']).next().unwrap_or(r).to_lowercase()).collect();
    let default = smacks.values().next().and_then(|r| book.resolve(r)).and_then(|p| p.parent().map(Path::to_path_buf));
    let mut out = Vec::new();
    let w4 = ["W4", "w4"].iter().map(|d| book.root.join(d)).find(|d| d.is_dir());
    let mut bases = vec![(book.root.clone(), String::new())];
    if let Some(w4) = &w4 {
        bases.push((w4.clone(), String::new()));
    }
    // Inside the standard folder: named "<its name>/<sub>", which resolves
    // from the game folder or W4 like the others.
    if let Some(def) = &default {
        let inside = w4.as_ref().and_then(|w| def.strip_prefix(w).ok()).or_else(|| def.strip_prefix(&book.root).ok());
        if let Some(rel) = inside {
            bases.push((def.clone(), format!("{}/", rel.to_string_lossy().replace('\\', "/"))));
        }
    }
    for (base, prefix) in bases {
        let Ok(dir) = std::fs::read_dir(&base) else { continue };
        for d in dir.flatten().map(|d| d.path()).filter(|p| p.is_dir()) {
            if default.as_deref().is_some_and(|def| same_dir(def, &d)) {
                continue;
            }
            let holds = std::fs::read_dir(&d)
                .map(|f| f.flatten().any(|f| names.contains(&f.file_name().to_string_lossy().to_lowercase())))
                .unwrap_or(false);
            let name = format!("{prefix}{}", d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
            if holds && !out.iter().any(|o: &String| o.eq_ignore_ascii_case(&name)) {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn cp1252(c: char) -> u16 {
    let u = c as u32;
    if u < 256 { u as u16 } else { b'?' as u16 }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn book() -> Option<Book> {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../BOOK.INI");
        p.exists().then(|| Book::open(p).unwrap())
    }

    pub fn write_png(path: &Path, pixels: &[u8], palette: &[[u8; 3]; 256]) {
        let rgb: Vec<u8> = pixels.iter().flat_map(|&p| palette[p as usize]).collect();
        let mut enc = png::Encoder::new(std::fs::File::create(path).unwrap(), W, H);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&rgb).unwrap();
    }

    #[test]
    fn mouse_and_keyboard() {
        let Some(book) = book() else { return };
        let mut l = Launcher::new(&book, Settings::defaults(&book)).unwrap();
        let row = |r: i32| ROW_TOP + r * ROW_STEP + 5;
        let full = l.settings.fullscreen;
        assert_eq!(l.click(300, row(0), false), Action::Window);
        assert_eq!(l.settings.fullscreen, !full);
        assert_eq!(l.click(300, row(1), false), Action::Window);
        assert_eq!(l.settings.scale, 3);
        l.click(300, row(1), true);
        l.click(300, row(1), true);
        assert_eq!(l.settings.scale, 1, "right click steps back");
        l.click(300, row(1), true);
        assert_eq!(l.settings.scale, 4, "and wraps");
        assert_eq!(l.click(300, row(2), false), Action::Redraw);
        assert!(!l.settings.sound);
        assert_eq!(l.click(PLAY_X, BUTTON_Y + 10, false), Action::Play);
        assert_eq!(l.click(QUIT_X, BUTTON_Y + 10, false), Action::Quit);
        assert_eq!(l.click(10, 10, false), Action::Redraw, "nothing there");
        // Keyboard: down from nothing selects the first line; up wraps to
        // the buttons; Enter on a line plays, Escape quits.
        l.hover = None;
        l.key(Key::Down);
        assert_eq!(l.hover, Some(Item::Row(0)));
        l.key(Key::Up);
        assert_eq!(l.hover, Some(Item::Quit));
        l.key(Key::Left);
        assert_eq!(l.hover, Some(Item::Play));
        assert_eq!(l.key(Key::Space), Action::Play);
        l.hover = Some(Item::Row(2));
        assert_eq!(l.key(Key::Right), Action::Redraw);
        assert!(l.settings.sound, "Right changes the line's value");
        assert_eq!(l.key(Key::Enter), Action::Play);
        assert_eq!(l.key(Key::Escape), Action::Quit);
    }

    #[test]
    fn finds_other_cutscene_sets_next_to_and_inside_the_standard_one() {
        let root = std::env::temp_dir().join(format!("orcbook-sets-{}", std::process::id()));
        for d in ["W4/Cut_Scenes/original", "W4/other", "W4/unrelated"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in ["W4/Cut_Scenes/Intro.smk", "W4/Cut_Scenes/original/INTRO.SMK", "W4/other/intro.smk", "W4/unrelated/x.smk"] {
            std::fs::write(root.join(f), b"").unwrap();
        }
        let book = Book::parse("[Smacks]\r\n1=w4\\Cut_Scenes\\Intro.smk\r\n", root.clone());
        let found = cutscene_folders(&book);
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(found, ["Cut_Scenes/original", "other"]);
    }

    #[test]
    fn cutscene_sets_cycle_through_the_folders() {
        let Some(book) = book() else { return };
        let folders = cutscene_folders(&book);
        assert!(!folders.iter().any(|f| f.eq_ignore_ascii_case("Cut_Scenes")), "the standard set is not listed");
        let mut l = Launcher::new(&book, Settings::defaults(&book)).unwrap();
        let mut seen = vec![l.value(Field::Cutscenes)];
        for _ in 0..folders.len() {
            l.change(Field::Cutscenes, false);
            seen.push(l.value(Field::Cutscenes));
        }
        l.change(Field::Cutscenes, false);
        assert_eq!(l.value(Field::Cutscenes), "Standard", "back to the start");
        assert_eq!(seen.len(), folders.len() + 1);
        if book.root.join("W4/original_Cut_Scenes").is_dir() {
            assert!(folders.contains(&"original_Cut_Scenes".to_string()), "{folders:?}");
        }
    }

    /// The launcher screen with the pointer on the Cutscenes line; writes
    /// $LAUNCHER_PREVIEW.
    #[test]
    #[ignore]
    fn launcher_preview() {
        let Some(book) = book() else { return };
        let mut l = Launcher::new(&book, Settings::defaults(&book)).unwrap();
        assert_eq!(l.click(300, ROW_TOP + 3 * ROW_STEP + 5, false), Action::Redraw);
        let (px, pal) = l.render();
        write_png(Path::new(&std::env::var("LAUNCHER_PREVIEW").unwrap()), &px, &pal);
    }

    /// Renders every game font for choosing; writes $LAUNCHER_PREVIEW.
    #[test]
    #[ignore]
    fn font_preview() {
        let Some(book) = book() else { return };
        let assets = Assets::load(&book).unwrap();
        let mut c = Canvas::new(&assets);
        c.darken(20, 10, 620, 470);
        let mut names: Vec<&String> = assets.fonts.keys().collect();
        names.sort();
        for (i, name) in names.iter().enumerate() {
            c.text(name, &format!("{name}: Fullscreen  Sound On  2x  PLAY"), 30, 20 + i as i32 * 48);
        }
        write_png(Path::new(&std::env::var("LAUNCHER_PREVIEW").unwrap()), &c.pixels, &c.palette());
    }
}
