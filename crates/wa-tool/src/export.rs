//! `wa-tool export`: bitmaps and sounds in the override-pack layout
//! (`<container>/bmap/<name>.png`, `<container>/wave/<name>.wav`; see
//! wa-engine's `overrides.rs`), so any file can be edited and copied into
//! the game's `override/` folder as is.
//!
//! Each id is exported once, as the engine finds it in that container:
//! the root directory first, then inside animation bundles; a sound split
//! into chunks is joined. The file is named after the resource when the
//! name is unique in the container and safe as a file name, otherwise
//! `0x` and the hex id (the engine accepts both).

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use wa_rsc::{Archive, Entry, Tag};

/// One exported file, for `index.csv`.
pub struct Exported {
    pub container: String,
    pub tag: Tag,
    pub id: u16,
    pub name: String,
    pub file: PathBuf,
    /// Where it was found: `root` or the animation bundle's name.
    pub location: String,
    /// Sounds: seconds; bitmaps: 0.
    pub seconds: f64,
    /// Bitmaps: "WxH"; sounds: "rate Hz, channels".
    pub format: String,
}

/// The entry (or chunks) the engine would use for `id`, and where.
fn resolve(a: &Archive, tag: Tag, id: u16) -> Option<(Vec<&Entry>, String)> {
    let root = a.root();
    if let Some(e) = root.get(tag, id) {
        return Some((vec![e], "root".into()));
    }
    root.sections.iter().flat_map(|s| s.entries.iter().map(move |e| (s.tag, e))).find_map(|(btag, bundle)| {
        let chunks: Vec<&Entry> = bundle.nested.as_ref()?.section(tag)?.entries.iter().filter(|c| c.id == id).collect();
        let chunks = if tag == Tag::WAVE { chunks } else { chunks.into_iter().take(1).collect() };
        let place = a.name_of(btag, bundle.id).map(str::to_string).unwrap_or_else(|| format!("{btag}:0x{:04x}", bundle.id));
        (!chunks.is_empty()).then_some((chunks, place))
    })
}

/// Every id of `tag` in the container, root and bundles.
fn ids(a: &Archive, tag: Tag) -> Vec<u16> {
    let mut v: Vec<u16> = a.walk().into_iter().filter(|(p, _)| p.last().tag == tag).map(|(_, e)| e.id).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// File stems: the name if unique and file-safe, else `0x` + id.
fn stems(a: &Archive, tag: Tag, ids: &[u16]) -> HashMap<u16, String> {
    let mut uses: HashMap<String, usize> = HashMap::new();
    for &id in ids {
        if let Some(n) = a.name_of(tag, id) {
            *uses.entry(n.to_lowercase()).or_default() += 1;
        }
    }
    let safe = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !n.ends_with('.');
    ids.iter()
        .map(|&id| {
            let stem = match a.name_of(tag, id) {
                Some(n) if safe(n) && uses[&n.to_lowercase()] == 1 && !n.to_lowercase().starts_with("0x") => n.to_string(),
                _ => format!("0x{id:04x}"),
            };
            (id, stem)
        })
        .collect()
}

pub fn export(path: &Path, out: &Path, sounds: bool, images: bool, palette: Option<&wa_gfx::Palette>) -> Result<Vec<Exported>> {
    let a = Archive::open(path).with_context(|| format!("opening {}", path.display()))?;
    let container = path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let dir = out.join(&container);
    let mut done = Vec::new();
    if sounds {
        let ids = ids(&a, Tag::WAVE);
        let stems = stems(&a, Tag::WAVE, &ids);
        for id in ids {
            let Some((chunks, location)) = resolve(&a, Tag::WAVE, id) else { continue };
            let pcm = match chunks.as_slice() {
                [one] => wa_audio::decode(a.bytes(one)),
                many => wa_audio::decode_chunked(many.iter().map(|e| a.bytes(e))).map(|v| v.into_iter().next().unwrap_or_default()),
            };
            let pcm = pcm.with_context(|| format!("{}: WAVE 0x{id:04x}", path.display()))?;
            let file = dir.join("wave").join(format!("{}.wav", stems[&id]));
            fs::create_dir_all(file.parent().unwrap())?;
            wa_audio::write_wav(std::io::BufWriter::new(fs::File::create(&file)?), &pcm)?;
            done.push(Exported {
                container: container.clone(),
                tag: Tag::WAVE,
                id,
                name: a.name_of(Tag::WAVE, id).unwrap_or("").to_string(),
                file,
                location,
                seconds: pcm.duration_secs(),
                format: format!("{} Hz, {} ch", pcm.sample_rate, pcm.channels),
            });
        }
    }
    if images {
        let own = a.root().section(Tag::CTBL).and_then(|s| s.entries.first()).and_then(|e| wa_gfx::Palette::parse(a.bytes(e)).ok());
        let pal = palette.cloned().or(own).unwrap_or_else(wa_gfx::Palette::grayscale);
        let ids = ids(&a, Tag::BMAP);
        let stems = stems(&a, Tag::BMAP, &ids);
        for id in ids {
            let Some((entries, location)) = resolve(&a, Tag::BMAP, id) else { continue };
            let bm = wa_gfx::Bitmap::decode(a.bytes(entries[0])).with_context(|| format!("{}: BMAP 0x{id:04x}", path.display()))?;
            if bm.width == 0 || bm.height == 0 {
                continue;
            }
            let file = dir.join("bmap").join(format!("{}.png", stems[&id]));
            fs::create_dir_all(file.parent().unwrap())?;
            write_indexed_png(&file, bm.width as u32, bm.height as u32, &bm.pixels, &pal)?;
            done.push(Exported {
                container: container.clone(),
                tag: Tag::BMAP,
                id,
                name: a.name_of(Tag::BMAP, id).unwrap_or("").to_string(),
                file,
                location,
                seconds: 0.0,
                format: format!("{}x{}", bm.width, bm.height),
            });
        }
    }
    Ok(done)
}

/// An 8-bit indexed PNG with the palette; index 0 is marked transparent
/// so editors show it as such (the engine reads the indices only).
fn write_indexed_png(file: &Path, w: u32, h: u32, indices: &[u8], pal: &wa_gfx::Palette) -> Result<()> {
    let mut plte: Vec<u8> = pal.colors.iter().flatten().copied().collect();
    plte.resize(768, 0);
    let mut enc = png::Encoder::new(std::io::BufWriter::new(fs::File::create(file)?), w, h);
    enc.set_color(png::ColorType::Indexed);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_palette(plte);
    enc.set_trns(vec![0u8]);
    enc.write_header()?.write_image_data(indices).with_context(|| format!("writing {}", file.display()))?;
    Ok(())
}

/// `index.csv` next to the containers: one row per file.
pub fn write_index(out: &Path, rows: &[Exported], extra: &BTreeMap<(String, u16), Vec<String>>, extra_header: &[&str]) -> Result<PathBuf> {
    let path = out.join("index.csv");
    let mut f = std::io::BufWriter::new(fs::File::create(&path)?);
    // One row per line: line breaks (song lyrics) become spaces.
    let q = |s: &str| format!("\"{}\"", s.replace("\r\n", " ").replace(['\n', '\r'], " ").replace('"', "\"\""));
    let mut header = vec!["container", "kind", "id", "name", "file", "found_in", "seconds", "format"];
    header.extend_from_slice(extra_header);
    writeln!(f, "{}", header.join(","))?;
    for r in rows {
        let rel = r.file.strip_prefix(out).unwrap_or(&r.file).to_string_lossy().replace('\\', "/");
        let mut cols = vec![
            r.container.clone(),
            r.tag.file_stem(),
            format!("0x{:04x}", r.id),
            q(&r.name),
            q(&rel),
            q(&r.location),
            format!("{:.2}", r.seconds),
            q(&r.format),
        ];
        if !extra_header.is_empty() {
            let more = extra.get(&(r.container.clone(), r.id)).filter(|_| r.tag == Tag::WAVE);
            for k in 0..extra_header.len() {
                cols.push(q(more.and_then(|m| m.get(k)).map(String::as_str).unwrap_or("")));
            }
        }
        writeln!(f, "{}", cols.join(","))?;
    }
    Ok(path)
}
