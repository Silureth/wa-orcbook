//! The engine: pages, the message bus between scripts and engine
//! services, timers, input and the sprite stage.
//!
//! The original engine is a host program plus plug-in DLLs talking over a
//! message bus. Scripts "call system functions" by sending messages; a
//! message id bound by a loaded `EVNT` resource runs a handler script,
//! anything else goes to an engine service. Here the services are native
//! Rust and [`World`] is the bus. References: `docs/engine-core.md`,
//! `docs/sprite-engine.md`.

pub mod anims;
pub mod book;
pub mod buttons;
pub mod events;
mod fixes;
pub mod overrides;
pub mod library;
pub mod palette;
mod services;
pub mod sound;
mod sprite_copy;
pub mod stage;
pub mod tables;
pub mod text;
pub mod timers;
pub mod video;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use wa_rsc::Tag;
use wa_script::{EventBinding, Host, Script, Vm, Warning};

pub use book::Book;
pub use events::EventTable;
pub use library::Libraries;

use anims::Animations;
use buttons::Buttons;
use palette::ScreenPalette;
use stage::Stage;
use timers::{Fire, Timers};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("{0}: {1}")]
    Archive(PathBuf, wa_rsc::Error),
    #[error("page {0} is not listed in BOOK.INI [Libs]")]
    UnknownPage(u32),
    #[error("page {0}: file {1} not found")]
    MissingPage(u32, String),
}

/// Engine event and service ids.
pub mod msg {
    pub const ANIMATION_START: u32 = 0x1;
    pub const ANIMATION_END: u32 = 0x2;
    pub const LIBRARY_LOAD: u32 = 0x3;
    pub const LIBRARY_FREE: u32 = 0x4;
    pub const KEY_DOWN: u32 = 0x5;
    pub const KEY_CHAR: u32 = 0x6;
    pub const KEY_UP: u32 = 0x7;
    pub const QUIT_REQUEST: u32 = 0x8;
    pub const ANIMATION_TICK: u32 = 0x9;
    pub const LBUTTON_DOWN: u32 = 0xA;
    pub const LBUTTON_UP: u32 = 0xB;
    pub const RBUTTON_DOWN: u32 = 0xC;
    pub const RBUTTON_UP: u32 = 0xD;
    pub const MOUSE_IN: u32 = 0xE;
    pub const MOUSE_OUT: u32 = 0xF;
    pub const MOUSE_OVER: u32 = 0x10;
    pub const TIMER: u32 = 0x11;
    pub const LIB_LOAD_ERROR: u32 = 0x19;
    pub const SMACKER_START: u32 = 0x1E;
    pub const SMACKER_END: u32 = 0x1F;
    pub const SMACKER_FRAME: u32 = 0x20;
    /// From ckauser.dll (not shipped).
    pub const KA_GET_INI_STRING: u32 = 0x946F;
}

/// One line of the engine trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trace {
    PageLoaded(u32),
    PageFreed(u32),
    /// A message handled by a script (event id, script id, args).
    Event { event: u32, script: u32, args: Vec<i32> },
    /// A message no one handles yet.
    Unhandled { id: u32, args: Vec<i32> },
    Warning(String),
    Log(String),
}

/// Mouse cursor state (play44 book +0x244…).
#[derive(Debug, Clone, Default)]
pub struct Cursor {
    pub sprite: u16,
    pub hot: (i32, i32),
    /// Last mouse position in world coordinates.
    pub pos: (i32, i32),
    pub shown: bool,
    pub hidden: bool,
}

/// Everything but the script VM.
pub struct World {
    pub book: Book,
    pub libraries: Libraries,
    pub events: EventTable,
    pub stage: Stage,
    pub anims: Animations,
    pub palette: ScreenPalette,
    pub timers: Timers,
    pub buttons: Buttons,
    pub cursor: Cursor,
    /// Playing Smacker videos.
    pub videos: Vec<video::Video>,
    /// The FreeWalk walker (the player character).
    pub walker: wa_walk::Walker,
    /// The sound channels and mixer, shared with the audio output.
    pub sound: Arc<Mutex<sound::Mixer>>,
    /// Fonts and text settings.
    pub text: text::Text,
    /// Deferred page loads (`page | 0x10000`) and frees, run when the
    /// outermost script returns.
    pub deferred: VecDeque<u32>,
    /// Milliseconds since start (driven by the caller).
    pub now: i64,
    last_frame: i64,
    pub frames: u64,
    /// Exit was requested.
    pub exit: bool,
    pub trace: Vec<Trace>,
    /// How often each unhandled message id was sent.
    pub unhandled: BTreeMap<u32, usize>,
    /// Settings that take precedence over BOOK.INI (section, key, value).
    pub ini_overrides: Vec<(String, String, String)>,
    /// Correct known bugs in the game data (`fixes.rs`); on by default.
    pub fix_data: bool,
    /// Replacement files for bitmaps and sounds (`overrides.rs`).
    pub overrides: Option<overrides::Overrides>,
    tables: HashMap<u16, Arc<tables::Table>>,
}

impl World {
    pub fn name(&self, tag: Tag, id: u32) -> String {
        self.libraries.name_of(tag, id).map(str::to_string).unwrap_or_else(|| format!("{id:#06x}"))
    }

    /// One trace entry as text, with resource names.
    pub fn describe(&self, t: &Trace) -> String {
        match t {
            Trace::PageLoaded(p) => format!("page {p} loaded"),
            Trace::PageFreed(p) => format!("page {p} freed"),
            Trace::Event { event, script, args } => {
                format!("event {} -> {} {args:?}", self.name(Tag::EVNT, *event), self.name(Tag::SCRP, *script))
            }
            Trace::Unhandled { id, args } => format!("unhandled {} {args:?}", self.name(Tag::EVNT, *id)),
            Trace::Warning(m) => format!("warning {m}"),
            Trace::Log(m) => format!("log {m}"),
        }
    }

    pub fn log(&mut self, text: String) {
        self.trace.push(Trace::Log(text));
    }

    /// An ini value: overrides first, then BOOK.INI.
    pub fn ini_get(&self, section: &str, key: &str) -> Option<String> {
        self.ini_overrides
            .iter()
            .find(|(s, k, _)| s.eq_ignore_ascii_case(section) && k.eq_ignore_ascii_case(key))
            .map(|(_, _, v)| v.clone())
            .or_else(|| self.book.section(section)?.get(key).map(str::to_string))
    }

    fn frame_period(&self) -> i64 {
        (1000 / self.ini_get("Common", "FPS").and_then(|v| v.parse::<i64>().ok()).unwrap_or(10).max(1)).max(1)
    }

    // ---- pages ----------------------------------------------------------

    /// Page status: 1 loaded, 2 not in [Libs], 3 file missing, 0 OK.
    pub fn page_status(&self, id: u32) -> (u32, Option<PathBuf>) {
        if self.libraries.get(id).is_some() {
            return (1, None);
        }
        let Some(rel) = self.book.libraries().get(&id).cloned() else { return (2, None) };
        match self.book.resolve(&rel) {
            Some(p) if p.is_file() => (0, Some(p)),
            _ => (3, None),
        }
    }

    /// Load a page now: register its resources (the engine's 0x15
    /// notifications), then send xLibraryLoad. Returns the page status.
    pub fn load_page(&mut self, vm: &mut Vm, id: u32) -> u32 {
        let (status, path) = self.page_status(id);
        let Some(path) = path else { return status };
        let lib = match self.libraries.load(id, path) {
            Ok(l) => l,
            Err(e) => {
                self.trace.push(Trace::Warning(e.to_string()));
                return 3;
            }
        };
        let mut bindings = Vec::new();
        let mut buttons = Vec::new();
        let mut strings = Vec::new();
        for section in &lib.archive.root().sections {
            for e in &section.entries {
                let bytes = lib.archive.bytes(e);
                match section.tag {
                    Tag::EVNT => {
                        if let Ok(b) = EventBinding::parse(bytes) {
                            bindings.push((e.id as u32, b));
                        }
                    }
                    Tag::BUTN => buttons.extend(buttons::Button::parse(e.id, bytes)),
                    Tag::VARI => strings.extend(vari_strings(bytes)),
                    _ => {}
                }
            }
        }
        for (event, b) in bindings {
            self.events.load(event, id, b);
        }
        for b in buttons {
            self.buttons.add(b);
        }
        // VARI: string globals get a string (or another reference).
        for address in strings {
            let mut h = vm.read_i32(address).unwrap_or(0);
            if h == 0 {
                h = vm.strings.alloc();
            } else {
                vm.strings.add_ref(h);
            }
            vm.write_i32(address, h);
        }
        self.tables.clear();
        self.trace.push(Trace::PageLoaded(id));
        self.send(vm, msg::LIBRARY_LOAD, &[id as i32]);
        0
    }

    /// Free a page: unregister its resources (0x16), revalidate timers,
    /// send xLibraryFree.
    pub fn free_page(&mut self, vm: &mut Vm, id: u32) {
        let Some(lib) = self.libraries.unload(id) else { return };
        self.events.unload(id);
        for section in &lib.archive.root().sections {
            match section.tag {
                Tag::BUTN => section.entries.iter().for_each(|e| self.buttons.remove(e.id)),
                Tag::VARI => {
                    for e in &section.entries {
                        for address in vari_strings(lib.archive.bytes(e)) {
                            let mut h = vm.read_i32(address).unwrap_or(0);
                            vm.strings.release(&mut h);
                            vm.write_i32(address, h);
                        }
                    }
                }
                _ => {}
            }
        }
        self.tables.clear();
        let libraries = &self.libraries;
        self.timers.revalidate(|s| libraries.find(Tag::SCRP, s).is_some());
        self.trace.push(Trace::PageFreed(id));
        self.send(vm, msg::LIBRARY_FREE, &[id as i32]);
    }

    /// Run the deferred page operations (Script.dll's 0x9CAF).
    fn drain_deferred(&mut self, vm: &mut Vm) {
        while let Some(e) = self.deferred.pop_front() {
            if e >> 16 != 0 {
                self.load_page(vm, e & 0xFFFF);
            } else {
                self.free_page(vm, e);
            }
        }
    }

    pub fn table(&mut self, id: u16) -> Option<Arc<tables::Table>> {
        if let Some(t) = self.tables.get(&id) {
            return Some(t.clone());
        }
        let t = Arc::new(tables::Table::parse(self.libraries.bytes(Tag::DTAB, id)?)?);
        self.tables.insert(id, t.clone());
        Some(t)
    }

    /// A bitmap from the loaded pages, as stage pixels.
    pub fn bitmap(&self, id: u16) -> Option<stage::Pixels> {
        let bytes = self.libraries.bytes(Tag::BMAP, id)?;
        let original = wa_gfx::Bitmap::decode(bytes).ok().map(|b| stage::Pixels::from_bitmap(&b))?;
        self.override_bitmap(id, &original).or(Some(original))
    }

    // ---- messages ---------------------------------------------------------

    /// Send a message on the bus from the engine side.
    pub fn send(&mut self, vm: &mut Vm, id: u32, args: &[i32]) -> i32 {
        self.call(vm, id, args)
    }

    /// Run a script for an engine message (Script.dll 0x9C41) and drain
    /// the deferred queue when it was the outermost one.
    fn run_handler(&mut self, vm: &mut Vm, script: u32, args: &[i32]) -> i32 {
        let r = vm.call_event(self, script, args);
        if vm.depth() == 0 {
            self.drain_deferred(vm);
        }
        r
    }

    // ---- time -------------------------------------------------------------

    /// Advance the clock to `now` ms and do what the engine's idle loop
    /// does. Returns true if a frame was produced (time to present).
    pub fn tick(&mut self, vm: &mut Vm, now: i64) -> bool {
        self.now = now;
        self.run_timers(vm);
        // Free-running videos are polled every pass (the engine polls
        // every 10 ms); lockstep ones advance on the frame tick below.
        let playing = !self.videos.is_empty();
        self.poll_videos(vm, false);
        let period = self.frame_period();
        if now < self.last_frame + period {
            return playing;
        }
        if now - self.last_frame > 2 * period {
            self.last_frame = now;
        }
        self.last_frame += period;
        self.poll_videos(vm, true);
        self.animation_tick(vm);
        self.run_timers(vm);
        self.frames += 1;
        true
    }

    fn run_timers(&mut self, vm: &mut Vm) {
        for f in self.timers.due(self.now) {
            match f {
                Fire::Script { timer, script } => {
                    self.run_handler(vm, script as u32, &[timer as i32]);
                }
                Fire::Event { timer } => {
                    self.send(vm, msg::TIMER, &[timer as i32]);
                }
            }
        }
    }

    // ---- input ------------------------------------------------------------

    fn world_point(&self, x: i32, y: i32) -> (i32, i32) {
        (x + self.stage.scroll.0, y + self.stage.scroll.1)
    }

    pub fn mouse_move(&mut self, vm: &mut Vm, x: i32, y: i32) {
        let (wx, wy) = self.world_point(x, y);
        self.cursor.pos = (wx, wy);
        self.update_hover(vm);
        if self.cursor.shown && !self.cursor.hidden && self.cursor.sprite != 0 {
            self.draw_cursor();
        }
    }

    /// A mouse button: `right` selects the right button.
    pub fn mouse_button(&mut self, vm: &mut Vm, x: i32, y: i32, right: bool, down: bool) {
        if !self.cursor.shown {
            return;
        }
        let (wx, wy) = self.world_point(x, y);
        let object = self.stage.object_at(wx, wy) as u32;
        let button = self.buttons.hit(wx, wy, object) as i32;
        let event = match (right, down) {
            (false, true) => msg::LBUTTON_DOWN,
            (false, false) => msg::LBUTTON_UP,
            (true, true) => msg::RBUTTON_DOWN,
            (true, false) => msg::RBUTTON_UP,
        };
        self.send(vm, event, &[button, object as i32]);
    }

    /// xKeyDown/xKeyUp `{virtual key, repeat count, flags}` and xKeyChar
    /// `{character, repeat count, flags}` (the arguments of MFC's
    /// OnKeyDown/OnChar; flags = the high word of lParam).
    pub fn key(&mut self, vm: &mut Vm, event: u32, code: i32, repeat: i32, flags: i32) {
        self.send(vm, event, &[code, repeat, flags]);
    }

    fn update_hover(&mut self, vm: &mut Vm) {
        if !self.buttons.enabled {
            return;
        }
        let (x, y) = self.cursor.pos;
        let object = self.stage.object_at(x, y) as u32;
        let id = self.buttons.hit(x, y, object);
        let old = self.buttons.hover;
        if id != old {
            self.buttons.hover = id;
            if old != 0 {
                self.send(vm, msg::MOUSE_OUT, &[old as i32]);
            }
            if id != 0 {
                self.send(vm, msg::MOUSE_IN, &[id as i32]);
            }
        }
        self.send(vm, msg::MOUSE_OVER, &[id as i32, x, y]);
    }

    fn draw_cursor(&mut self) {
        let (id, (hx, hy), (x, y)) = (self.cursor.sprite, self.cursor.hot, self.cursor.pos);
        let px = self.bitmap(id);
        self.stage.draw(id, 1, 0, (x - hx, y - hy), (0, 0), None, || px);
    }
}

/// VARI: `{u32 0x929, u32 type, u32 count, u32 address}`; type 8 (string)
/// marks `count` string variables at `address`.
fn vari_strings(bytes: &[u8]) -> Vec<i32> {
    let w = |i: usize| bytes.get(4 * i..4 * i + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()));
    match (w(1), w(2), w(3)) {
        (Some(8), Some(count), Some(address)) if (0..10_000).contains(&count) => {
            (0..count).map(|i| address + 4 * i).collect()
        }
        _ => Vec::new(),
    }
}

impl Host for World {
    fn script(&mut self, id: u32) -> Option<Arc<Script>> {
        self.libraries.script(id)
    }

    fn native_script(&mut self, vm: &mut Vm, id: u32, argc: i32) -> Option<i32> {
        fixes::native_script(self, vm, id, argc)
    }

    fn call(&mut self, vm: &mut Vm, id: u32, args: &[i32]) -> i32 {
        // FreeWalk listens to the animation tick and to AnimationEnd (it
        // subscribed before any page's EVNT bindings, so it goes first).
        match id {
            msg::ANIMATION_TICK => self.walker_tick(vm),
            msg::ANIMATION_END if self.walker.animation_ended(args.first().copied().unwrap_or(0) as u16) => {
                self.walker_tick(vm);
            }
            _ => {}
        }
        let binding = self.events.active_binding(id, |page| self.libraries.is_enabled(page));
        if let Some((script, types)) = binding.and_then(|b| Some((events::choose_handler(b, args)?, b.arg_types.clone()))) {
            // Arguments declared as pointers (type bit 0x40) arrive as
            // native pointers and become script addresses for the handler.
            let args: Vec<i32> = args
                .iter()
                .enumerate()
                .map(|(i, &a)| match types.get(i) {
                    Some(t) if t & 0x40 != 0 && a != 0 => Vm::address_of_native(a).unwrap_or(a),
                    _ => a,
                })
                .collect();
            self.trace.push(Trace::Event { event: id, script, args: args.clone() });
            return self.run_handler(vm, script, &args);
        }
        match self.service(vm, id, args) {
            Some(r) => r,
            None => {
                *self.unhandled.entry(id).or_default() += 1;
                self.trace.push(Trace::Unhandled { id, args: args.to_vec() });
                0
            }
        }
    }

    fn warn(&mut self, w: Warning) {
        self.trace.push(Trace::Warning(format!("{w:?}")));
    }
}

/// The engine: the VM plus the world it acts on.
pub struct Engine {
    pub vm: Vm,
    pub world: World,
}

impl Engine {
    pub fn new(book: Book) -> Engine {
        let (mem, stack) = book.script_memory();
        Engine {
            vm: Vm::new(mem, stack),
            world: World {
                book,
                libraries: Libraries::default(),
                events: EventTable::default(),
                stage: Stage::default(),
                anims: Animations::default(),
                palette: ScreenPalette::default(),
                timers: Timers::default(),
                buttons: Buttons::new(),
                cursor: Cursor { shown: true, ..Cursor::default() },
                videos: Vec::new(),
                walker: wa_walk::Walker::default(),
                text: text::Text::default(),
                sound: Arc::default(),
                deferred: VecDeque::new(),
                now: 0,
                last_frame: 0,
                frames: 0,
                exit: false,
                trace: Vec::new(),
                unhandled: BTreeMap::new(),
                ini_overrides: Vec::new(),
                fix_data: true,
                overrides: None,
                tables: HashMap::new(),
            },
        }
    }

    /// Override a BOOK.INI setting for this run (BOOK.INI is untouched).
    pub fn set_ini(&mut self, section: &str, key: &str, value: &str) {
        let o = &mut self.world.ini_overrides;
        o.retain(|(s, k, _)| !(s.eq_ignore_ascii_case(section) && k.eq_ignore_ascii_case(key)));
        o.push((section.to_string(), key.to_string(), value.to_string()));
    }

    /// Use the override pack in `dir` (see `overrides.rs`). Returns how
    /// many files it holds.
    pub fn load_overrides(&mut self, dir: &std::path::Path) -> std::io::Result<usize> {
        let o = overrides::Overrides::scan(dir)?;
        let n = o.len();
        self.world.overrides = Some(o);
        Ok(n)
    }

    /// Play the cutscenes from another folder, e.g. the leak's original set
    /// instead of the remaster: each BOOK.INI `[Smacks]` entry uses the
    /// file of the same name (ignoring case) in `dir`, if there is one, and
    /// its usual file otherwise. Returns how many were redirected.
    pub fn use_cutscene_folder(&mut self, dir: &std::path::Path) -> std::io::Result<usize> {
        let files: std::collections::HashMap<String, std::path::PathBuf> = std::fs::read_dir(dir)?
            .flatten()
            .map(|f| (f.file_name().to_string_lossy().to_lowercase(), f.path()))
            .collect();
        let dir = std::fs::canonicalize(dir)?;
        let mut n = 0;
        for (id, rel) in self.world.book.smacks() {
            let name = rel.rsplit(['\\', '/']).next().unwrap_or(&rel).to_lowercase();
            if let Some(path) = files.get(&name) {
                let path = dir.join(path.file_name().unwrap_or_default());
                self.set_ini("Smacks", &id.to_string(), &path.to_string_lossy());
                n += 1;
            }
        }
        Ok(n)
    }

    /// Start in the developers' service menu (page 99): `[Common] Debug=1`.
    pub fn enable_service_menu(&mut self) {
        self.set_ini("Common", "Debug", "1");
    }

    /// Start-up: load the start page (or `page`) synchronously, which
    /// runs its xLibraryLoad handler. Returns the page status (0 = OK).
    pub fn boot(&mut self, page: Option<u32>) -> u32 {
        let start = page.or(self.world.book.startup_page()).unwrap_or(1);
        let Engine { vm, world } = self;
        let status = world.load_page(vm, start);
        world.drain_deferred(vm);
        status
    }

    /// Send a message as if from the engine.
    pub fn send(&mut self, id: u32, args: &[i32]) -> i32 {
        let Engine { vm, world } = self;
        world.call(vm, id, args)
    }

    /// Advance the clock; true when a new frame should be shown.
    pub fn tick(&mut self, now: i64) -> bool {
        let Engine { vm, world } = self;
        world.tick(vm, now)
    }

    /// Run `ms` milliseconds in steps of `step` ms (headless).
    pub fn run_for(&mut self, ms: i64, step: i64) {
        let end = self.world.now + ms;
        while self.world.now < end && !self.world.exit {
            let t = self.world.now + step;
            self.tick(t);
        }
    }

    /// [`Engine::run_for`], capturing the audio as it goes.
    pub fn run_for_capturing(&mut self, ms: i64, step: i64, capture: &mut sound::Capture) {
        let end = self.world.now + ms;
        while self.world.now < end && !self.world.exit {
            let t = self.world.now + step;
            self.tick(t);
            capture.pull(&self.world);
        }
    }

    /// The current screen: palette indices and the palette as shown.
    pub fn render(&self) -> (Vec<u8>, [[u8; 3]; 256]) {
        (self.world.stage.render(), self.world.palette.output())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ka_get_ini_string_reads_book_and_overrides() {
        let book = Book::parse("[Common]\r\nDebug=0\r\n", PathBuf::from("."));
        let mut e = Engine::new(book);
        let mut section = 0;
        let mut key = 0;
        e.vm.strings.set(&mut section, "Common".encode_utf16().collect());
        e.vm.strings.set(&mut key, "debug".encode_utf16().collect());
        let dest = 0x200; // a global string variable, initially empty
        let native = (wa_script::vm::NATIVE_BASE + dest as u32) as i32;

        assert_eq!(e.send(msg::KA_GET_INI_STRING, &[section, key, native]), 1);
        assert_eq!(e.vm.strings.text(e.vm.read_i32(dest).unwrap()).as_deref(), Some("0"));

        e.enable_service_menu();
        e.send(msg::KA_GET_INI_STRING, &[section, key, native]);
        assert_eq!(e.vm.strings.text(e.vm.read_i32(dest).unwrap()).as_deref(), Some("1"));
        assert!(e.world.unhandled.is_empty());
    }
}
