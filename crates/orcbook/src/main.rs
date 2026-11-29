//! orcbook: play Warcraft Adventures: Lord of the Clans from its original
//! data files. Opens a window, runs the engine on the wall clock, and
//! wires up the mouse, keyboard and sound.

mod audio;
mod keys;
mod screen;

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use wa_engine::{Book, Engine, msg};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

use screen::Layout;

/// How often the engine clock advances (the original polled every ≥ 10 ms).
const TICK: Duration = Duration::from_millis(5);
/// Redraw at most this often.
const FRAME: Duration = Duration::from_millis(16);

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// The game folder (holding BOOK.INI) or the ini file itself.
    #[arg(default_value = ".")]
    game: PathBuf,
    /// Start in the developers' service menu (same as [Common] Debug=1).
    #[arg(long)]
    service_menu: bool,
    /// Start page (default: BOOK.INI [Common] StartUp).
    #[arg(long)]
    page: Option<u32>,
    /// Run in a window (default: as BOOK.INI's RunInWindow says).
    #[arg(long, conflicts_with = "fullscreen")]
    window: bool,
    /// Run fullscreen.
    #[arg(long)]
    fullscreen: bool,
    /// Window size as a multiple of 640×480.
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u32).range(1..=8))]
    scale: u32,
    /// No sound.
    #[arg(long)]
    mute: bool,
    /// Write the engine trace (script events, sounds, warnings) to this
    /// file, for bug reports. The per-frame tick events are left out.
    #[arg(long)]
    trace: Option<PathBuf>,
    /// Show the game data's own bugs as the original engine does (the
    /// misplaced ON/OFF buttons in the sound menu, the temporary
    /// text-to-speech voices on page 8, no save thumbnails in the Load
    /// menu) instead of correcting them.
    #[arg(long)]
    original_data_bugs: bool,
    /// Folder of replacement bitmaps and sounds (an override pack; see
    /// `wa-tool export`). Default: `override` next to BOOK.INI, if it exists.
    #[arg(long, value_name = "DIR", conflicts_with = "no_overrides")]
    overrides: Option<PathBuf>,
    /// Ignore any override pack.
    #[arg(long)]
    no_overrides: bool,
    /// Play the cutscenes from this folder instead of W4/Cut_Scenes, e.g.
    /// the leak's original set: each cutscene uses the file of the same
    /// name there, or its usual one if missing. Relative to the current
    /// folder, the game folder or its W4 folder.
    #[arg(long, value_name = "DIR")]
    cutscenes: Option<PathBuf>,
}

struct App {
    engine: Engine,
    start: Instant,
    title: String,
    scale: u32,
    fullscreen: bool,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    layout: Layout,
    modifiers: ModifiersState,
    /// The last mouse position on the game screen.
    mouse: (i32, i32),
    system_cursor: bool,
    last_present: Instant,
    last_close: Option<Instant>,
    error: Option<anyhow::Error>,
    trace: Option<std::io::BufWriter<std::fs::File>>,
    /// Running under WSLg, whose compositor crashes on winit's client-side
    /// window decorations: go without them.
    wslg: bool,
}

impl App {
    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let attrs = Window::default_attributes()
            .with_title(&self.title)
            .with_inner_size(PhysicalSize::new(screen::W * self.scale, screen::H * self.scale))
            .with_min_inner_size(PhysicalSize::new(screen::W / 2, screen::H / 2))
            .with_decorations(!self.wslg)
            .with_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
        let window = Rc::new(event_loop.create_window(attrs)?);
        let context = softbuffer::Context::new(window.clone()).map_err(|e| anyhow::anyhow!("{e}"))?;
        let surface = softbuffer::Surface::new(&context, window.clone()).map_err(|e| anyhow::anyhow!("{e}"))?;
        window.set_cursor_visible(false);
        let size = window.inner_size();
        self.layout = Layout::new(size.width, size.height);
        self.window = Some(window);
        self.surface = Some(surface);
        Ok(())
    }

    fn redraw(&mut self) -> Result<()> {
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else { return Ok(()) };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return Ok(()) };
        if self.layout.window != (size.width, size.height) {
            self.layout = Layout::new(size.width, size.height);
        }
        surface.resize(w, h).map_err(|e| anyhow::anyhow!("{e}"))?;
        let (pixels, palette) = self.engine.render();
        let mut buffer = surface.buffer_mut().map_err(|e| anyhow::anyhow!("{e}"))?;
        screen::present(&self.layout, &pixels, &palette, &mut buffer);
        buffer.present().map_err(|e| anyhow::anyhow!("{e}"))?;
        self.last_present = Instant::now();
        Ok(())
    }

    /// Hand the trace collected since the last call to the trace file (or
    /// drop it), so it doesn't grow for the whole session.
    fn flush_trace(&mut self) {
        use std::io::Write;
        if let Some(o) = &self.engine.world.overrides {
            for p in std::mem::take(&mut *o.problems.lock().unwrap_or_else(|e| e.into_inner())) {
                eprintln!("override: {p}");
            }
        }
        let entries = std::mem::take(&mut self.engine.world.trace);
        let Some(out) = self.trace.as_mut() else { return };
        let world = &self.engine.world;
        for t in &entries {
            if let wa_engine::Trace::Event { event, .. } = t {
                let name = world.name(wa_engine::Tag::EVNT, *event);
                if *event == msg::ANIMATION_TICK || name == "wAnimTick" || name == "wScrollToSet" {
                    continue;
                }
            }
            let _ = writeln!(out, "{:>9} {}", world.now, world.describe(t));
        }
    }

    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        if let Some(w) = &self.window {
            w.set_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
        }
    }

    /// Alt+F4 / the close button: ask the scripts (xQuitRequest); a
    /// non-zero result vetoes. A second request within a second quits
    /// regardless, so a stuck game can always be closed.
    fn close_requested(&mut self, event_loop: &ActiveEventLoop) {
        let again = self.last_close.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        self.last_close = Some(Instant::now());
        if again || self.engine.send(msg::QUIT_REQUEST, &[]) == 0 {
            event_loop.exit();
        }
    }

    fn keyboard(&mut self, event: KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let down = event.state == ElementState::Pressed;
        let alt = self.modifiers.alt_key();
        // Player shortcuts, not passed to the game.
        if down && (code == KeyCode::F11 || (alt && code == KeyCode::Enter)) {
            self.toggle_fullscreen();
            return;
        }
        // With Alt held Windows sends WM_SYSKEY*, which the game never saw.
        if alt {
            return;
        }
        let Some(vk) = keys::virtual_key(code) else { return };
        let Engine { vm, world } = &mut self.engine;
        if down {
            // lParam's high word: bit 14 = the key was already down.
            let flags = if event.repeat { 0x4000 } else { 0 };
            world.key(vm, msg::KEY_DOWN, vk, 1, flags);
            let chars: Vec<i32> = match keys::control_char(vk, self.modifiers.control_key()) {
                Some(c) => vec![c],
                None if self.modifiers.control_key() => vec![],
                None => event.text.iter().flat_map(|t| t.chars()).filter_map(keys::cp1252).collect(),
            };
            for c in chars {
                world.key(vm, msg::KEY_CHAR, c, 1, flags);
            }
        } else {
            world.key(vm, msg::KEY_UP, vk, 1, 0xC000);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none()
            && let Err(e) = self.create_window(event_loop)
        {
            self.error = Some(e.context("opening the window"));
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.close_requested(event_loop),
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.redraw() {
                    self.error = Some(e.context("drawing"));
                    event_loop.exit();
                }
            }
            WindowEvent::Resized(size) => {
                self.layout = Layout::new(size.width, size.height);
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = self.layout.game_point(position.x, position.y);
                if (x, y) != self.mouse {
                    self.mouse = (x, y);
                    let Engine { vm, world } = &mut self.engine;
                    world.mouse_move(vm, x, y);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let right = match button {
                    MouseButton::Left => false,
                    MouseButton::Right => true,
                    _ => return,
                };
                let (x, y) = self.mouse;
                let Engine { vm, world } = &mut self.engine;
                world.mouse_button(vm, x, y, right, state == ElementState::Pressed);
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => self.keyboard(event),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = self.start.elapsed().as_millis() as i64;
        self.engine.tick(now);
        self.flush_trace();
        if self.engine.world.exit {
            event_loop.exit();
            return;
        }
        if let Some(w) = &self.window {
            // SetCursor(0) asks for the system cursor; otherwise the game
            // draws its own.
            let system = self.engine.world.cursor.sprite == 0;
            if system != self.system_cursor {
                self.system_cursor = system;
                w.set_cursor_visible(system);
            }
            if self.last_present.elapsed() >= FRAME {
                w.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + TICK));
    }
}

/// The event loop. On Linux, winit picks Wayland whenever WAYLAND_DISPLAY
/// is set and fails if its socket is missing (as under some WSLg setups);
/// use X11 then.
fn event_loop() -> Result<EventLoop<()>> {
    let mut builder = EventLoop::builder();
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    {
        use winit::platform::x11::EventLoopBuilderExtX11;
        let var = |k| std::env::var_os(k).filter(|v| !v.is_empty());
        let wayland_socket = var("WAYLAND_DISPLAY").map(|d| {
            let d = PathBuf::from(d);
            if d.is_absolute() { d } else { var("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_default().join(d) }
        });
        if wayland_socket.is_some_and(|p| !p.exists()) && var("DISPLAY").is_some() {
            builder.with_x11();
        }
    }
    Ok(builder.build()?)
}

/// WSLg (Windows' Linux GUI support) quirks. Its sockets live in
/// /mnt/wslg/runtime-dir, and setups without systemd lack the usual
/// /run/user link, so point XDG_RUNTIME_DIR there when needed. Returns
/// whether we run under WSLg.
#[cfg(target_os = "linux")]
fn wslg_setup() -> bool {
    let runtime = std::path::Path::new("/mnt/wslg/runtime-dir");
    if !runtime.is_dir() {
        return false;
    }
    if let Some(display) = std::env::var_os("WAYLAND_DISPLAY").filter(|d| !d.is_empty()) {
        let current = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_default();
        if !current.join(&display).exists() && runtime.join(&display).exists() {
            // SAFETY: called first thing in main, before any other thread exists.
            unsafe { std::env::set_var("XDG_RUNTIME_DIR", runtime) };
        }
    }
    true
}

#[cfg(not(target_os = "linux"))]
fn wslg_setup() -> bool {
    false
}

fn main() -> Result<()> {
    let wslg = wslg_setup();
    let args = Args::parse();
    let ini = if args.game.is_dir() { args.game.join("BOOK.INI") } else { args.game.clone() };
    let book = Book::open(&ini).with_context(|| format!("opening {}", ini.display()))?;
    let mut engine = Engine::new(book);
    engine.world.fix_data = !args.original_data_bugs;
    if let Some(dir) = &args.cutscenes {
        let root = engine.world.book.root.clone();
        let found = [dir.clone(), root.join(dir), root.join("W4").join(dir)].into_iter().find(|d| d.is_dir());
        let Some(found) = found else { anyhow::bail!("cutscene folder {} not found", dir.display()) };
        let n = engine.use_cutscene_folder(&found).with_context(|| format!("reading {}", found.display()))?;
        eprintln!("{n} cutscenes from {}", found.display());
    }
    if !args.no_overrides {
        let default = engine.world.book.root.join("override");
        let dir = args.overrides.clone().or_else(|| default.is_dir().then_some(default));
        if let Some(dir) = dir {
            let n = engine.load_overrides(&dir).with_context(|| format!("reading overrides in {}", dir.display()))?;
            eprintln!("{n} override files from {}", dir.display());
        }
    }
    if args.service_menu {
        engine.enable_service_menu();
    }
    // A guard against runaway scripts: instructions per event.
    engine.vm.budget = Some(10_000_000);

    let windowed = engine.world.ini_get("Common", "RunInWindow").is_some_and(|v| v.trim() != "0");
    let fullscreen = args.fullscreen || !(args.window || windowed);
    let title = engine.world.ini_get("Common", "WindowTitle").unwrap_or_else(|| "Warcraft Adventures".into());

    let audio = if args.mute {
        None
    } else {
        match audio::start(engine.world.sound.clone()) {
            Ok(out) => {
                eprintln!("sound: {}", out.description);
                Some(out)
            }
            Err(e) => {
                eprintln!("no sound: {e:#}");
                None
            }
        }
    };

    let status = engine.boot(args.page);
    anyhow::ensure!(status == 0, "the start page failed to load (status {status})");

    let event_loop = event_loop()?;
    let mut app = App {
        engine,
        start: Instant::now(),
        title,
        scale: args.scale,
        fullscreen,
        window: None,
        surface: None,
        layout: Layout::new(screen::W, screen::H),
        modifiers: ModifiersState::empty(),
        mouse: (-1, -1),
        system_cursor: false,
        last_present: Instant::now(),
        last_close: None,
        error: None,
        wslg,
        trace: match &args.trace {
            Some(p) => Some(std::io::BufWriter::new(std::fs::File::create(p).with_context(|| format!("creating {}", p.display()))?)),
            None => None,
        },
    };
    app.flush_trace();
    event_loop.run_app(&mut app)?;
    if let Some(out) = app.trace.as_mut() {
        use std::io::Write;
        let w = &app.engine.world;
        let _ = writeln!(out, "\nnot implemented ({} services):", w.unhandled.len());
        for (id, n) in &w.unhandled {
            let _ = writeln!(out, "  {id:#06x} {:<24} x{n}", w.name(wa_engine::Tag::EVNT, *id));
        }
        let _ = out.flush();
    }
    drop(audio);
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}
