//! `wa-tool`: inspect and extract Warcraft Adventures data files.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use wa_rsc::{Archive, EntryPath, Tag};

mod anim_render;
mod catalogue;
mod export;

/// `println!` that returns an error instead of panicking when stdout is
/// closed (e.g. `wa-tool list ... | head`).
macro_rules! out {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        writeln!(std::io::stdout(), $($arg)*)?
    }};
}

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Summarise containers: header and entry counts per tag.
    Info {
        /// .rsc files, or folders to search recursively (e.g. the game's W4 folder).
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// List every entry of one container.
    List {
        file: PathBuf,
        /// Only show entries with this tag (e.g. BMAP, STR, ANIM).
        #[arg(long)]
        tag: Option<String>,
    },
    /// Print a container's symbol table.
    Symbols {
        file: PathBuf,
        /// Only show this group (e.g. EVNT).
        #[arg(long)]
        tag: Option<String>,
    },
    /// Write every entry's raw payload to disk (STR entries also as .txt).
    Extract {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Output folder; each container gets a subfolder named after it.
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
    },
    /// Decode every sound to 16-bit WAV (top-level WAVE entries and the
    /// chunked sounds inside animations).
    Sounds {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
    },
    /// Decode every bitmap to PNG (transparent sprites keep their alpha).
    Images {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        #[arg(short, long, default_value = "out")]
        out: PathBuf,
        /// Container whose first palette to use instead of each container's
        /// own. Needed for shared containers that have no palette (e.g.
        /// Warcr211-214, WARCR092); otherwise they are rendered in grey.
        #[arg(long)]
        palette: Option<PathBuf>,
    },
    /// Export every script's original source (.c), a disassembly listing
    /// interleaved with the source (.asm), and an events.txt per container
    /// listing event → handler scripts.
    Scripts {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        #[arg(short, long, default_value = "out/scripts")]
        out: PathBuf,
    },
    /// Play an animation (and the sub-animations it starts) and render its
    /// frames: frame_NNN.png, an animated anim.png (8 fps) and log.txt.
    Anim {
        /// Container holding the animation.
        file: PathBuf,
        /// Animation id, hex (e.g. 0922).
        id: String,
        /// More containers to look in for animations and bitmaps (e.g.
        /// Warcr211 for Thrall's sprites).
        #[arg(long)]
        with: Vec<PathBuf>,
        /// Draw over this background BMAP id (hex) from the container.
        #[arg(long)]
        background: Option<String>,
        /// Offset the animation, "x,y".
        #[arg(long, default_value = "0,0")]
        at: String,
        /// Container whose first palette to use (default: the animation's own).
        #[arg(long)]
        palette: Option<PathBuf>,
        #[arg(long, default_value_t = 600)]
        max_frames: usize,
        /// Install shading table STBL `id` in `slot`, "SLOT=ID" (hex id);
        /// repeatable. Unlisted slots use the first STBL found.
        #[arg(long)]
        shade: Vec<String>,
        #[arg(short, long, default_value = "out/anim")]
        out: PathBuf,
    },
    /// Boot the game headless (no window yet): load the start page, fire
    /// its load event, and print the event trace plus the engine services
    /// the scripts asked for that are not implemented yet.
    Boot {
        /// BOOK.INI, or the game folder containing it.
        #[arg(default_value = "..")]
        game: PathBuf,
        /// Start in the developers' service menu (same as [Common] Debug=1).
        #[arg(long)]
        service_menu: bool,
        /// Start page (default: BOOK.INI [Common] StartUp).
        #[arg(long)]
        page: Option<u32>,
        /// Run the engine clock for this many seconds after start-up.
        #[arg(long, default_value_t = 2.0)]
        seconds: f64,
        /// Write the screen as a PNG at the end.
        #[arg(long)]
        screenshot: Option<PathBuf>,
        /// Only print the summary, not the event trace.
        #[arg(short, long)]
        quiet: bool,
        /// Left-click at screen x,y at time t seconds ("x,y,t"); repeatable.
        #[arg(long)]
        click: Vec<String>,
        /// Move the mouse to screen x,y at time t seconds ("x,y,t"); repeatable.
        #[arg(long = "move")]
        moves: Vec<String>,
        /// Press and release a key at time t seconds ("code,t": a virtual
        /// key code, which for letters, digits and space is the character);
        /// repeatable.
        #[arg(long = "key")]
        keys: Vec<String>,
        /// Record what the game plays (the mixer output, 44.1 kHz stereo)
        /// into this WAV file.
        #[arg(long)]
        wav: Option<PathBuf>,
        /// Also write a screenshot at time t seconds (into the screenshot's
        /// folder, as shot_<t>.png); repeatable.
        #[arg(long)]
        shot: Vec<f64>,
    },
    /// Decode a Smacker cutscene: print its header and check every frame;
    /// with --png, write frames as PNG.
    Smk {
        file: PathBuf,
        /// Write every Nth frame as PNG (0 = none).
        #[arg(long, default_value_t = 0)]
        png_every: usize,
        /// Decode the audio track to a WAV file.
        #[arg(long)]
        wav: Option<PathBuf>,
        #[arg(short, long, default_value = "out/smk")]
        out: PathBuf,
    },
    /// Export sounds and/or bitmaps in the override-pack layout
    /// (`<container>/wave/<name>.wav`, `<container>/bmap/<name>.png`, as
    /// indexed PNGs) plus an index.csv. Edit a file and copy it, with its
    /// folders, into the game's `override/` folder to replace the original.
    Export {
        /// Containers or folders of them (e.g. ../W4).
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        #[arg(short, long, default_value = "out/export")]
        out: PathBuf,
        /// Only sounds.
        #[arg(long, conflicts_with = "images")]
        sounds: bool,
        /// Only bitmaps.
        #[arg(long)]
        images: bool,
        /// Container whose first palette colours the PNGs of containers
        /// without one (they are greyscale otherwise; the indices, which
        /// are what the engine uses, are right either way).
        #[arg(long)]
        palette: Option<PathBuf>,
        /// The design documents (Warcraftdocs), whose script names the
        /// speaker of each line. Default: `Warcraftdocs` next to the W4
        /// folder, if found.
        #[arg(long)]
        design_docs: Option<PathBuf>,
    },
    /// Parse every container and check that its index accounts for every byte.
    Verify {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) if is_broken_pipe(&e) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn is_broken_pipe(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Command::Info { paths } => {
            for path in find_containers(&paths)? {
                info(&path)?;
            }
        }
        Command::List { file, tag } => list(&file, tag.as_deref())?,
        Command::Symbols { file, tag } => symbols(&file, tag.as_deref())?,
        Command::Extract { paths, out } => {
            let files = find_containers(&paths)?;
            let mut total = 0;
            for path in &files {
                total += extract(path, &out)?;
            }
            out!("extracted {total} entries from {} containers into {}", files.len(), out.display());
        }
        Command::Sounds { paths, out } => {
            let files = find_containers(&paths)?;
            let (mut count, mut secs) = (0, 0.0);
            for path in &files {
                let (c, s) = sounds(path, &out)?;
                count += c;
                secs += s;
            }
            out!("decoded {count} sounds ({:.1} minutes) from {} containers into {}", secs / 60.0, files.len(), out.display());
        }
        Command::Images { paths, out, palette } => {
            let forced = palette.map(|p| first_palette(&open(&p)?).context("that container has no palette")).transpose()?;
            let files = find_containers(&paths)?;
            let mut count = 0;
            for path in &files {
                count += images(path, &out, forced.as_ref())?;
            }
            out!("wrote {count} images from {} containers into {}", files.len(), out.display());
        }
        Command::Anim { file, id, with, background, at, palette, max_frames, shade, out } => {
            let hex = |s: &str| u16::from_str_radix(s.trim_start_matches("0x"), 16).with_context(|| format!("bad hex id {s:?}"));
            let mut archives = vec![open(&file)?];
            for w in &with {
                archives.push(open(w)?);
            }
            let palette = match palette {
                Some(p) => first_palette(&open(&p)?).context("that container has no palette")?,
                None => archives.iter().find_map(first_palette).context("no palette found; use --palette")?,
            };
            let (x, y) = at.split_once(',').context("--at expects x,y")?;
            let opts = anim_render::Options {
                archives: &archives,
                id: hex(&id)?,
                background: background.as_deref().map(hex).transpose()?,
                at: (x.trim().parse()?, y.trim().parse()?),
                max_frames,
                shading: shade
                    .iter()
                    .map(|s| {
                        let (slot, id) = s.split_once('=').context("--shade expects SLOT=ID")?;
                        Ok((slot.parse()?, hex(id)?))
                    })
                    .collect::<Result<_>>()?,
            };
            let r = anim_render::render(&opts, &palette)?;
            fs::create_dir_all(&out)?;
            for n in 0..r.frames.len() {
                anim_render::write_frame(&out.join(format!("frame_{n:03}.png")), &r, n)?;
            }
            anim_render::write_apng(&out.join("anim.png"), &r)?;
            fs::write(out.join("log.txt"), r.log.join("\n") + "\n")?;
            out!("{} frames ({:.1} s at 8 fps) written to {}", r.frames.len(), r.frames.len() as f64 / 8.0, out.display());
        }
        Command::Scripts { paths, out } => {
            let files = find_containers(&paths)?;
            let mut count = 0;
            for path in &files {
                count += scripts(path, &out)?;
            }
            out!("exported {count} scripts from {} containers into {}", files.len(), out.display());
        }
        Command::Boot { game, service_menu, page, seconds, screenshot, quiet, click, moves, keys, shot, wav } => {
            let points = |list: &[String], what: &str| {
                list.iter()
                    .map(|c| {
                        let v: Vec<f64> = c.split(',').map(|p| p.trim().parse()).collect::<std::result::Result<_, _>>()?;
                        anyhow::ensure!(v.len() == 3, "--{what} expects x,y,t");
                        Ok((v[0] as i32, v[1] as i32, v[2]))
                    })
                    .collect::<Result<Vec<_>>>()
            };
            let keys = keys
                .iter()
                .map(|k| {
                    let (code, t) = k.split_once(',').ok_or_else(|| anyhow::anyhow!("--key expects code,t"))?;
                    Ok((code.trim().parse()?, t.trim().parse()?))
                })
                .collect::<Result<Vec<_>>>()?;
            let input = Input { clicks: points(&click, "click")?, moves: points(&moves, "move")?, keys, shots: shot, wav };
            boot(&game, service_menu, page, seconds, screenshot.as_deref(), quiet, &input)?
        }
        Command::Smk { file, png_every, wav, out } => smk(&file, png_every, wav.as_deref(), &out)?,
        Command::Verify { paths } => return verify(&paths),
        Command::Export { paths, out, sounds, images, palette, design_docs } => {
            let forced = palette.map(|p| first_palette(&open(&p)?).context("that container has no palette")).transpose()?;
            let (want_sounds, want_images) = (sounds || !images, images || !sounds);
            let files = find_containers(&paths)?;
            let docs = design_docs.or_else(|| {
                let w4 = files.first()?.parent()?.parent()?;
                let d = w4.parent()?.join("Warcraftdocs");
                d.is_dir().then_some(d)
            });
            let design = docs.as_deref().map(catalogue::read_design_speakers).unwrap_or_default();
            let mut rows = Vec::new();
            let mut extra = catalogue::Catalogue::new();
            for path in &files {
                let done = export::export(path, &out, want_sounds, want_images, forced.as_ref())?;
                if want_sounds {
                    let a = open(path)?;
                    let durations = done.iter().filter(|r| r.tag == Tag::WAVE).map(|r| (r.id, r.seconds)).collect();
                    let mut lines = catalogue::container_lines(&a, &durations);
                    let mut sounds: Vec<(u16, catalogue::Line, String)> = done
                        .iter()
                        .filter(|r| r.tag == Tag::WAVE)
                        .map(|r| {
                            let mut line = lines.remove(&r.id).unwrap_or_default();
                            let source = catalogue::attach_speakers(&mut line, &r.name, &design);
                            (r.id, line, source)
                        })
                        .collect();
                    catalogue::name_others(&mut sounds);
                    let container = path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
                    for (id, line, source) in sounds {
                        extra.insert((container.clone(), id), line.columns(&source));
                    }
                }
                rows.extend(done);
            }
            let header: &[&str] = if want_sounds { &catalogue::HEADER } else { &[] };
            let index = export::write_index(&out, &rows, &extra, header)?;
            if want_sounds {
                let known = extra.values().filter(|c| !c[4].is_empty()).count();
                let subtitled = extra.values().filter(|c| !c[2].is_empty()).count();
                out!(
                    "{subtitled} sounds have subtitles, {known} a speaker ({} line codes read from the design script in {})",
                    design.len(),
                    docs.as_deref().map_or("nowhere".into(), |d| d.display().to_string())
                );
            }
            let (n_wav, secs) = rows.iter().filter(|r| r.tag == Tag::WAVE).fold((0, 0.0), |(n, s), r| (n + 1, s + r.seconds));
            let n_png = rows.len() - n_wav;
            out!(
                "exported {n_wav} sounds ({:.1} minutes) and {n_png} bitmaps from {} containers into {}; index: {}",
                secs / 60.0,
                files.len(),
                out.display(),
                index.display()
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn open(path: &Path) -> Result<Archive> {
    Archive::open(path).with_context(|| format!("reading {}", path.display()))
}

fn parse_tag(s: &str) -> Result<Tag> {
    if s.eq_ignore_ascii_case("symbols") {
        return Ok(Tag::SYMBOLS);
    }
    let mut b = [b' '; 4];
    anyhow::ensure!(!s.is_empty() && s.len() <= 4 && s.is_ascii(), "tag must be 1-4 ASCII characters: {s:?}");
    for (dst, src) in b.iter_mut().zip(s.to_ascii_uppercase().bytes()) {
        *dst = src;
    }
    Ok(Tag(b))
}

/// Expand files and folders into a sorted list of `.rsc` files.
fn find_containers(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        for entry in fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))? {
            let path = entry?.path();
            if path.is_dir() {
                walk(&path, out)?;
            } else if is_rsc(&path) {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            walk(p, &mut out)?;
        } else {
            out.push(p.clone());
        }
    }
    out.sort();
    anyhow::ensure!(!out.is_empty(), "no .rsc files found");
    Ok(out)
}

fn is_rsc(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc"))
}

fn info(path: &Path) -> Result<()> {
    let a = open(path)?;
    let h = a.header();
    let walk = a.walk();
    let nested = walk.iter().filter(|(_, e)| e.nested.is_some()).count();
    out!(
        "{}  {} bytes, version {:#x}, index {:#x}, plain data {:#x}, {} entries ({} nested directories)",
        path.display(),
        a.len(),
        h.version,
        h.index_size,
        h.data_size,
        walk.len(),
        nested
    );
    let mut per_tag: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (p, e) in &walk {
        if e.nested.is_none() {
            let slot = per_tag.entry(p.last().tag.to_string()).or_default();
            slot.0 += 1;
            slot.1 += e.len();
        }
    }
    for (tag, (count, bytes)) in per_tag {
        out!("    {tag:10} {count:6} entries {bytes:12} bytes");
    }
    Ok(())
}

fn list(path: &Path, tag: Option<&str>) -> Result<()> {
    let a = open(path)?;
    let filter = tag.map(parse_tag).transpose()?;
    out!("{:<34} {:>6} {:>10} {:>9}  name", "path", "flags", "offset", "size");
    for (p, e) in a.walk() {
        if filter.is_some_and(|f| f != p.last().tag) {
            continue;
        }
        let name = entry_name(&a, &p).unwrap_or_default();
        out!("{:<34} {:>#6x} {:>#10x} {:>9}  {name}", p.to_string(), e.flags, e.range.start, e.len());
    }
    Ok(())
}

fn symbols(path: &Path, tag: Option<&str>) -> Result<()> {
    let a = open(path)?;
    let filter = tag.map(parse_tag).transpose()?;
    let table = a.symbols().context("container has no symbol table")?;
    for g in &table.groups {
        if filter.is_some_and(|f| f != g.tag) {
            continue;
        }
        out!("{} \"{}\" ({} symbols)", g.tag, g.type_name, g.symbols.len());
        for s in &g.symbols {
            out!("    {:#06x}  {}", s.id, s.name);
        }
    }
    Ok(())
}

/// Symbol-table names apply to top-level entries only; nested ids are a
/// separate numbering that we have not mapped yet.
fn entry_name<'a>(a: &'a Archive, path: &EntryPath) -> Option<&'a str> {
    if path.depth() > 0 {
        return None;
    }
    let last = path.last();
    a.name_of(last.tag, last.id)
}

fn extract(path: &Path, out: &Path) -> Result<usize> {
    let a = open(path)?;
    let root = container_out_dir(path, out);
    let mut written = 0;
    for (p, e) in a.walk() {
        if e.nested.is_some() {
            continue; // its children are written individually
        }
        let file = root.join(entry_relpath(&a, &p));
        fs::create_dir_all(file.parent().unwrap())?;
        let bytes = a.bytes(e);
        fs::write(&file, bytes).with_context(|| format!("writing {}", file.display()))?;
        if p.last().tag == Tag::STR && bytes.len() >= 2 {
            let text = wa_rsc::text::decode_cp1252(&bytes[2..]);
            fs::write(file.with_extension("txt"), text)?;
        }
        written += 1;
    }
    Ok(written)
}

fn container_out_dir(path: &Path, out: &Path) -> PathBuf {
    out.join(path.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default())
}

/// Returns (sounds written, total seconds).
fn sounds(path: &Path, out: &Path) -> Result<(usize, f64)> {
    let a = open(path)?;
    let root = container_out_dir(path, out);
    let label = |tag: Tag, id: u16| match a.name_of(tag, id) {
        Some(name) => format!("{id:04x}_{}", sanitize(name)),
        None => format!("{id:04x}"),
    };
    let mut written = (0, 0.0);
    let mut save = |rel: PathBuf, pcm: &wa_audio::Pcm| -> Result<()> {
        let file = root.join(rel);
        fs::create_dir_all(file.parent().unwrap())?;
        let w = std::io::BufWriter::new(fs::File::create(&file)?);
        wa_audio::write_wav(w, pcm).with_context(|| format!("writing {}", file.display()))?;
        written.0 += 1;
        written.1 += pcm.duration_secs();
        Ok(())
    };

    for section in &a.root().sections {
        for e in &section.entries {
            if section.tag == Tag::WAVE {
                let pcm = wa_audio::decode(a.bytes(e))
                    .with_context(|| format!("{}: WAVE {:#06x}", path.display(), e.id))?;
                save(PathBuf::from("wave").join(format!("{}.wav", label(Tag::WAVE, e.id))), &pcm)?;
            }
            let Some(dir) = &e.nested else { continue };
            let Some(waves) = dir.section(Tag::WAVE) else { continue };
            // Chunks of one sound share an id; keep first-appearance order.
            let mut groups: Vec<(u16, Vec<&[u8]>)> = Vec::new();
            for w in &waves.entries {
                match groups.iter_mut().find(|(id, _)| *id == w.id) {
                    Some((_, chunks)) => chunks.push(a.bytes(w)),
                    None => groups.push((w.id, vec![a.bytes(w)])),
                }
            }
            for (wave_id, chunks) in groups {
                let pcms = wa_audio::decode_chunked(chunks).with_context(|| {
                    format!("{}: {} {:#06x} / WAVE {wave_id:#06x}", path.display(), section.tag, e.id)
                })?;
                for (k, pcm) in pcms.iter().enumerate() {
                    let suffix = if k == 0 { String::new() } else { format!("-{k}") };
                    let name = format!("{}_{wave_id:04x}{suffix}.wav", label(section.tag, e.id));
                    save(PathBuf::from(section.tag.file_stem()).join(name), pcm)?;
                }
            }
        }
    }
    Ok(written)
}

/// Names for script listings from the container's symbol table.
struct SymbolNamer<'a>(&'a Archive);

impl wa_script::Namer for SymbolNamer<'_> {
    fn function(&self, id: u32) -> Option<String> {
        self.0.symbols()?.name_of(Tag::EVNT, id).map(str::to_string)
    }
    fn script(&self, id: u32) -> Option<String> {
        self.0.symbols()?.name_of(Tag::SCRP, id).map(str::to_string)
    }
}

fn scripts(path: &Path, out: &Path) -> Result<usize> {
    use std::fmt::Write as _;
    let a = open(path)?;
    let root = container_out_dir(path, out);
    fs::create_dir_all(&root)?;
    let name = |tag: Tag, id: u32| a.symbols().and_then(|s| s.name_of(tag, id)).unwrap_or("?").to_string();

    let mut n = 0;
    for e in a.root().section(Tag::SCRP).map(|s| s.entries.as_slice()).unwrap_or_default() {
        let s = wa_script::Script::parse(a.bytes(e)).with_context(|| format!("{}: SCRP {:#06x}", path.display(), e.id))?;
        let script_name = name(Tag::SCRP, e.id as u32);
        let header = format!(
            "// {script_name} (SCRP {:#06x}) from {}\r\n// {} bytes of arguments, {} bytes of locals, {} bytes of bytecode\r\n\r\n",
            e.id,
            path.file_name().unwrap_or_default().to_string_lossy(),
            s.args_size,
            s.frame_size - s.args_size,
            s.code.len()
        );
        let stem = format!("{:04x}_{}", e.id, sanitize(&script_name));
        fs::write(root.join(format!("{stem}.c")), header + &s.source)?;
        let namer = SymbolNamer(&a);
        let asm = wa_script::disasm::listing(&s, &namer).with_context(|| format!("{}: SCRP {:#06x}", path.display(), e.id))?;
        fs::write(root.join(format!("{stem}.asm")), format!("; {script_name} (SCRP {:#06x})\n{asm}", e.id))?;
        n += 1;
    }

    let mut events = String::new();
    for e in a.root().section(Tag::EVNT).map(|s| s.entries.as_slice()).unwrap_or_default() {
        let b = wa_script::EventBinding::parse(a.bytes(e)).with_context(|| format!("{}: EVNT {:#06x}", path.display(), e.id))?;
        writeln!(events, "{} ({:#06x}) args {:x?} from {}", name(Tag::EVNT, e.id as u32), e.id, b.arg_types, b.source_guid())?;
        for h in &b.handlers {
            let filter = if h.filter == 0 { "any".to_string() } else { format!("{:#06x}", h.filter) };
            writeln!(events, "    if arg1 = {filter:<8} -> {} ({:#06x})", name(Tag::SCRP, h.script), h.script)?;
        }
    }
    if !events.is_empty() {
        fs::write(root.join("events.txt"), events)?;
    }
    Ok(n)
}

/// Simulated input for `boot`: (x, y, seconds) points and screenshot times.
struct Input {
    clicks: Vec<(i32, i32, f64)>,
    moves: Vec<(i32, i32, f64)>,
    keys: Vec<(i32, f64)>,
    shots: Vec<f64>,
    wav: Option<PathBuf>,
}

fn boot(game: &Path, service_menu: bool, page: Option<u32>, seconds: f64, screenshot: Option<&Path>, quiet: bool, input: &Input) -> Result<()> {
    use wa_engine::{Book, Engine, Trace};
    let ini = if game.is_dir() { game.join("BOOK.INI") } else { game.to_path_buf() };
    let book = Book::open(&ini)?;
    let mut e = Engine::new(book);
    if service_menu {
        e.enable_service_menu();
    }
    e.vm.budget = Some(10_000_000);
    let mut capture = input.wav.as_ref().map(|_| wa_engine::sound::Capture::new(44_100, 0));
    let status = e.boot(page);
    anyhow::ensure!(status == 0, "start page failed to load (status {status})");
    let mut run = |e: &mut Engine, ms: i64, step: i64| match capture.as_mut() {
        Some(c) => e.run_for_capturing(ms, step, c),
        None => e.run_for(ms, step),
    };
    let shot_dir = screenshot.and_then(|p| p.parent()).unwrap_or(Path::new(".")).to_path_buf();
    let save = |e: &Engine, path: &Path| -> Result<()> {
        let (pixels, palette) = e.render();
        let rgba: Vec<u8> = pixels.iter().flat_map(|&p| { let [r, g, b] = palette[p as usize]; [r, g, b, 255] }).collect();
        write_png(path, 640, 480, &rgba)
    };
    // Timeline of input and screenshots.
    enum Ev { Click(i32, i32), Move(i32, i32), Key(i32), Shot(f64) }
    let ms = |t: f64| (t * 1000.0) as i64;
    let mut timeline: Vec<(i64, Ev)> = input.clicks.iter().map(|&(x, y, t)| (ms(t), Ev::Click(x, y))).collect();
    timeline.extend(input.moves.iter().map(|&(x, y, t)| (ms(t), Ev::Move(x, y))));
    timeline.extend(input.keys.iter().map(|&(k, t)| (ms(t), Ev::Key(k))));
    timeline.extend(input.shots.iter().map(|&t| (ms(t), Ev::Shot(t))));
    timeline.sort_by_key(|(t, _)| *t);
    for (t, ev) in timeline {
        let now = e.world.now;
        if t > now {
            run(&mut e, t - now, 5);
        }
        match ev {
            Ev::Click(x, y) => {
                let wa_engine::Engine { vm, world } = &mut e;
                world.mouse_move(vm, x, y);
                world.mouse_button(vm, x, y, false, true);
                world.mouse_button(vm, x, y, false, false);
            }
            Ev::Key(code) => {
                use wa_engine::msg;
                let wa_engine::Engine { vm, world } = &mut e;
                world.key(vm, msg::KEY_DOWN, code, 1, 0);
                world.key(vm, msg::KEY_CHAR, code, 1, 0);
                world.key(vm, msg::KEY_UP, code, 1, 0);
            }
            Ev::Move(x, y) => {
                let wa_engine::Engine { vm, world } = &mut e;
                world.mouse_move(vm, x, y);
            }
            Ev::Shot(s) => save(&e, &shot_dir.join(format!("shot_{s}.png")))?,
        }
    }
    let end = (seconds * 1000.0) as i64;
    if end > e.world.now {
        let left = end - e.world.now;
        run(&mut e, left, 5);
    }

    let w = &e.world;
    if !quiet {
        for t in &w.trace {
            match t {
                Trace::PageLoaded(p) => out!("page {p} loaded"),
                Trace::PageFreed(p) => out!("page {p} freed"),
                Trace::Event { event, script, args } => {
                    out!("event {} -> {} {args:?}", w.name(Tag::EVNT, *event), w.name(Tag::SCRP, *script))
                }
                Trace::Unhandled { id, args } => out!("  todo  {} {args:?}", w.name(Tag::EVNT, *id)),
                Trace::Warning(m) => out!("  warning {m}"),
                Trace::Log(m) => out!("  log {m}"),
            }
        }
    }
    out!("\nafter {seconds} s: {} frames, pages {:?}, {} sprites, {} animations, scroll {:?}",
        w.frames, w.libraries.ids(), w.stage.sprites.len(), w.anims.list.len(), w.stage.scroll);
    out!("cursor {:?}; walker at {:?} pose {} area {} walking {}", w.cursor, w.walker.pos, w.walker.pose, w.walker.area, w.walker.walking);
    out!("not implemented yet ({} services):", w.unhandled.len());
    for (id, n) in &w.unhandled {
        out!("  {:#06x} {:<24} x{n}", id, w.name(Tag::EVNT, *id));
    }
    if let Some(path) = screenshot {
        save(&e, path)?;
        out!("screenshot written to {}", path.display());
    }
    if let (Some(path), Some(c)) = (&input.wav, capture.as_ref()) {
        let samples: Vec<i16> = c.samples.iter().map(|&x| (x * 32767.0).round() as i16).collect();
        let peak = c.samples.iter().fold(0f32, |m, &x| m.max(x.abs()));
        let pcm = wa_audio::Pcm { sample_rate: c.rate, channels: 2, samples };
        wa_audio::write_wav(std::io::BufWriter::new(fs::File::create(path)?), &pcm)?;
        out!("audio: {:.1} s, peak {peak:.2}, written to {}", pcm.duration_secs(), path.display());
    }
    Ok(())
}

fn smk(file: &Path, png_every: usize, wav: Option<&Path>, out: &Path) -> Result<()> {
    let data = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let s = std::sync::Arc::new(wa_smk::Smacker::parse(data)?);
    let h = &s.header;
    out!("SMK{} {}x{} {} frames at {:.2} fps, flags {:#x}", h.version, h.width, h.height, h.frames, h.fps(), h.flags);
    for t in s.audio_tracks() {
        out!("  audio track {}: {} Hz, {}, {}{}{}", t.index, t.rate, if t.stereo { "stereo" } else { "mono" },
            if t.sixteen_bit { "16-bit" } else { "8-bit" },
            if t.bink_dct { ", Bink audio (DCT)" } else if t.bink_rdft { ", Bink audio (RDFT)" } else if t.compressed { ", Smacker DPCM" } else { "" },
            "");
    }
    let (track, mut audio) = match s.soundtrack() {
        Some((t, a)) => (Some(t), Some(a)),
        None => (None, None),
    };
    let mut samples: Vec<f32> = Vec::new();
    let (mut size_ok, mut size_bad) = (0, 0);
    let mut d = s.decoder();
    let (mut n, mut worst, mut audio_bytes) = (0, 0isize, 0usize);
    if png_every > 0 {
        fs::create_dir_all(out)?;
    }
    while let Some(f) = d.next_frame()? {
        worst = worst.max(f.video_bits_left.abs());
        audio_bytes += f.audio.iter().map(|(_, a)| a.len()).sum::<usize>();
        if let (Some(a), Some(t)) = (audio.as_mut(), track) {
            for (_, chunk) in f.audio.iter().filter(|(i, _)| *i == t.index) {
                let pcm = a.decode_chunk(chunk).with_context(|| format!("audio in frame {}", f.index))?;
                // The declared size, in bytes of the track's sample width
                // (Bink always decodes to 16-bit).
                let reported = u32::from_le_bytes(chunk[..4].try_into().unwrap()) as usize;
                let width = if t.sixteen_bit || t.bink_dct { 2 } else { 1 };
                if reported == pcm.len() * width { size_ok += 1 } else { size_bad += 1 }
                samples.extend(pcm);
            }
        }
        if png_every > 0 && f.index % png_every == 0 {
            let rgba: Vec<u8> = d.pixels.iter().flat_map(|&p| { let [r, g, b] = d.palette[p as usize]; [r, g, b, 255] }).collect();
            write_png(&out.join(format!("frame_{:05}.png", f.index)), h.width, h.height, &rgba)?;
        }
        n += 1;
    }
    out!("decoded {n} frames; max unread video bits in a frame: {worst}; audio data: {audio_bytes} bytes");
    if let Some(t) = track {
        let ch = if t.stereo { 2 } else { 1 };
        let peak = samples.iter().fold(0f32, |m, &v| m.max(v.abs()));
        let rms = (samples.iter().map(|&v| (v * v) as f64).sum::<f64>() / samples.len().max(1) as f64).sqrt();
        let clipped = samples.iter().filter(|v| v.abs() > 1.0).count();
        out!("audio: {} samples/channel ({:.1} s), chunk sizes match {size_ok}/{}, peak {peak:.3}, rms {rms:.4}, clipped {clipped}",
            samples.len() / ch, samples.len() as f64 / ch as f64 / t.rate as f64, size_ok + size_bad);
        if let Some(path) = wav {
            let pcm = wa_audio::Pcm {
                sample_rate: t.rate,
                channels: if t.stereo { 2 } else { 1 },
                samples: samples.iter().map(|&v| (v * 32767.0).clamp(-32768.0, 32767.0) as i16).collect(),
            };
            wa_audio::write_wav(std::io::BufWriter::new(fs::File::create(path)?), &pcm)?;
            out!("wav written to {}", path.display());
        }
    }
    Ok(())
}

fn first_palette(a: &Archive) -> Option<wa_gfx::Palette> {
    let entry = a.root().section(Tag::CTBL)?.entries.first()?;
    wa_gfx::Palette::parse(a.bytes(entry)).ok()
}

fn images(path: &Path, out: &Path, forced: Option<&wa_gfx::Palette>) -> Result<usize> {
    let a = open(path)?;
    let palette = match (forced, first_palette(&a)) {
        (Some(p), _) => p.clone(),
        (None, Some(p)) => p,
        (None, None) => {
            eprintln!("note: {} has no palette; writing greyscale (use --palette)", path.display());
            wa_gfx::Palette::grayscale()
        }
    };
    let root = container_out_dir(path, out);
    let mut written = 0;
    for (p, e) in a.walk() {
        if p.last().tag != Tag::BMAP {
            continue;
        }
        let bm = wa_gfx::Bitmap::decode(a.bytes(e)).with_context(|| format!("{}: {p}", path.display()))?;
        if bm.width == 0 || bm.height == 0 {
            continue;
        }
        let file = root.join(entry_relpath(&a, &p)).with_extension("png");
        fs::create_dir_all(file.parent().unwrap())?;
        write_png(&file, bm.width as u32, bm.height as u32, &bm.to_rgba(&palette))?;
        written += 1;
    }
    Ok(written)
}

fn write_png(file: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    let w = std::io::BufWriter::new(fs::File::create(file)?);
    let mut enc = png::Encoder::new(w, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba).with_context(|| format!("writing {}", file.display()))?;
    Ok(())
}

/// Relative output path, e.g. `anim/0bc0_Name/wave/002_0c95.wave`. Nested
/// entries get their section position as a prefix because their ids repeat.
fn entry_relpath(a: &Archive, path: &EntryPath) -> PathBuf {
    let mut rel = PathBuf::new();
    for (depth, step) in path.0.iter().enumerate() {
        let mut part = if depth == 0 {
            format!("{:04x}", step.id)
        } else {
            format!("{:03}_{:04x}", step.index, step.id)
        };
        if depth == 0
            && let Some(name) = a.name_of(step.tag, step.id)
        {
            part.push('_');
            part.push_str(&sanitize(name));
        }
        let tag = step.tag;
        rel.push(tag.file_stem());
        if depth + 1 == path.0.len() {
            rel.push(format!("{part}.{}", tag.file_stem()));
        } else {
            rel.push(part);
        }
    }
    rel
}

/// Keep names portable across Windows, macOS and Linux file systems.
fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' })
        .collect::<String>()
        .trim_end_matches('.')
        .chars()
        .take(64)
        .collect()
}

fn verify(paths: &[PathBuf]) -> Result<ExitCode> {
    let files = find_containers(paths)?;
    let (mut bad, mut entries, mut bytes) = (0, 0, 0);
    for path in &files {
        match Archive::open(path) {
            Ok(a) => {
                entries += a.walk().len();
                bytes += a.len();
                let issues = a.check();
                if !issues.is_empty() {
                    bad += 1;
                    out!("FAIL {}", path.display());
                    for i in issues {
                        out!("     {i}");
                    }
                }
            }
            Err(e) => {
                bad += 1;
                out!("FAIL {}: {e}", path.display());
            }
        }
    }
    out!(
        "{} containers, {entries} entries, {bytes} bytes: {}",
        files.len(),
        if bad == 0 { "all OK".to_string() } else { format!("{bad} with problems") }
    );
    Ok(if bad == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
