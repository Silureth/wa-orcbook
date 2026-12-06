//! Override packs: files that replace game resources at load time, so
//! fixes and replacements never touch the original data.
//!
//! Layout, relative to the pack folder (by default `override/` next to
//! BOOK.INI):
//!
//! ```text
//! <container>/bmap/<name>.png    replaces a bitmap (sprite or background)
//! <container>/wave/<name>.wav    replaces a sound (whole, also when the
//!                                original is split into chunks)
//! ```
//!
//! `<container>` is the `.rsc` file's name without extension (`warcr005`),
//! `<name>` the resource's name from the container's symbol table
//! (`wa-tool symbols`), or `0x` and its 4-digit hex id for unnamed ones.
//! All of it is case-insensitive. `wa-tool export` writes files in this
//! layout, ready to edit and copy over.
//!
//! - **PNG:** an 8-bit indexed PNG is used as palette indices, unchanged
//!   (index 0 is transparent, 255 shows what is underneath, as in the
//!   game). Any other PNG is matched to the screen palette: alpha below
//!   128 becomes transparent, other pixels the nearest of colours 1–254.
//!   Shadow sprites (shading tables) must be indexed. The size may differ
//!   from the original's; it is drawn from the same top-left corner.
//! - **WAV:** integer PCM, 8/16/24-bit, any rate, mono or stereo.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use wa_rsc::Tag;

use crate::sound::Clip;
use crate::stage::Pixels;
use crate::{World, library::Library};

/// Tags that can be overridden, with their folder name and file extension.
const KINDS: [(Tag, &str, &str); 2] = [(Tag::BMAP, "bmap", "png"), (Tag::WAVE, "wave", "wav")];

#[derive(Default)]
pub struct Overrides {
    pub root: PathBuf,
    /// (container, tag, name or `0x…` id), all lowercase → file.
    files: HashMap<(String, Tag, String), PathBuf>,
    /// Which file (if any) a (page, tag, id) resolves to.
    resolved: Mutex<HashMap<(u32, Tag, u16), Option<PathBuf>>>,
    pixels: Mutex<HashMap<(PathBuf, u64), Option<Pixels>>>,
    clips: Mutex<HashMap<PathBuf, Option<Clip>>>,
    /// Files that could not be used, with the reason; the player prints
    /// and clears them.
    pub problems: Mutex<Vec<String>>,
}

impl Overrides {
    /// Index the pack folder. Files in unknown places are reported as
    /// problems, so typos don't go unnoticed.
    pub fn scan(root: &Path) -> std::io::Result<Overrides> {
        let mut o = Overrides { root: root.to_path_buf(), ..Overrides::default() };
        let mut problems = Vec::new();
        for container in std::fs::read_dir(root)?.flatten().filter(|d| d.path().is_dir()) {
            let cname = container.file_name().to_string_lossy().to_lowercase();
            for kind in std::fs::read_dir(container.path())?.flatten() {
                let kname = kind.file_name().to_string_lossy().to_lowercase();
                let Some(&(tag, _, ext)) = KINDS.iter().find(|k| k.1 == kname) else {
                    problems.push(format!("{}: not a bmap or wave folder; ignored", kind.path().display()));
                    continue;
                };
                for f in std::fs::read_dir(kind.path())?.flatten() {
                    let p = f.path();
                    let ok = p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
                    match (ok, p.file_stem()) {
                        (true, Some(stem)) => {
                            o.files.insert((cname.clone(), tag, stem.to_string_lossy().to_lowercase()), p);
                        }
                        _ => problems.push(format!("{}: expected a .{ext} file; ignored", p.display())),
                    }
                }
            }
        }
        o.problems = Mutex::new(problems);
        Ok(o)
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The override file for resource `id` of `tag`, as found in `lib`.
    fn file_for(&self, lib: &Library, tag: Tag, id: u16) -> Option<PathBuf> {
        let mut resolved = self.resolved.lock().unwrap_or_else(|e| e.into_inner());
        resolved
            .entry((lib.id, tag, id))
            .or_insert_with(|| {
                let container = lib.path.file_stem()?.to_string_lossy().to_lowercase();
                let by_id = format!("0x{id:04x}");
                let name = lib.archive.name_of(tag, id).map(str::to_lowercase);
                [name, Some(by_id)].into_iter().flatten().find_map(|n| self.files.get(&(container.clone(), tag, n)).cloned())
            })
            .clone()
    }

    fn problem(&self, msg: String) {
        self.problems.lock().unwrap_or_else(|e| e.into_inner()).push(msg);
    }
}

impl World {
    /// An override for bitmap `id` (as the engine would find it now), or
    /// None to use the original. `original` supplies the flags that decide
    /// how the sprite is drawn.
    pub(crate) fn override_bitmap(&self, id: u16, original: &Pixels) -> Option<Pixels> {
        let o = self.overrides.as_ref()?;
        let (lib, _) = self.libraries.find(Tag::BMAP, id)?;
        let path = o.file_for(lib, Tag::BMAP, id)?;
        let indexed_only = wa_gfx::shading_slot(original.flags).is_some();
        let key = (path.clone(), if indexed_only { 0 } else { palette_hash(&self.palette.master) });
        let mut cache = o.pixels.lock().unwrap_or_else(|e| e.into_inner());
        let px = cache.entry(key).or_insert_with(|| match decode_png(&path, &self.palette.master, indexed_only) {
            Ok(p) => Some(p),
            Err(e) => {
                o.problem(format!("{}: {e}; using the original", path.display()));
                None
            }
        });
        px.clone().map(|p| Pixels { rle: original.rle, flags: original.flags, ..p })
    }

    /// An override for sound `id`, or None to use the original.
    pub(crate) fn override_wave(&self, id: u16) -> Option<Clip> {
        let o = self.overrides.as_ref()?;
        let (lib, _) = self.libraries.find_chunks(Tag::WAVE, id)?;
        let path = o.file_for(lib, Tag::WAVE, id)?;
        let mut cache = o.clips.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry(path.clone())
            .or_insert_with(|| {
                let pcm = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| wa_audio::read_wav(&b).map_err(|e| e.to_string()));
                match pcm {
                    Ok(p) => Some(Clip { rate: p.sample_rate, channels: p.channels, samples: p.samples.into() }),
                    Err(e) => {
                        o.problem(format!("{}: {e}; using the original", path.display()));
                        None
                    }
                }
            })
            .clone()
    }
}

fn palette_hash(p: &[[u8; 3]; 256]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}

/// A PNG as palette indices (see the module docs).
fn decode_png(path: &Path, palette: &[[u8; 3]; 256], indexed_only: bool) -> Result<Pixels, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    let indexed = {
        let info = decoder.read_header_info().map_err(|e| e.to_string())?;
        info.color_type == png::ColorType::Indexed
    };
    if indexed {
        decoder.set_transformations(png::Transformations::IDENTITY);
    } else if indexed_only {
        return Err("a shadow sprite needs an 8-bit indexed PNG".into());
    } else {
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    }
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    // png 0.18: None when the decoded image would not fit in memory.
    let size = reader.output_buffer_size().ok_or("the image is too large")?;
    let mut buf = vec![0; size];
    let frame = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (frame.width as usize, frame.height as usize);
    let data: Vec<u8> = if indexed {
        if frame.bit_depth != png::BitDepth::Eight {
            return Err("indexed PNGs must be 8-bit".into());
        }
        (0..h).flat_map(|y| buf[y * frame.line_size..y * frame.line_size + w].iter().copied()).collect()
    } else {
        let channels = frame.color_type.samples();
        let mut nearest: HashMap<[u8; 3], u8> = HashMap::new();
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = &buf[y * frame.line_size..];
            for x in 0..w {
                let px = &row[x * channels..(x + 1) * channels];
                let (rgb, alpha) = match channels {
                    1 => ([px[0]; 3], 255),
                    2 => ([px[0]; 3], px[1]),
                    3 => ([px[0], px[1], px[2]], 255),
                    _ => ([px[0], px[1], px[2]], px[3]),
                };
                out.push(if alpha < 128 { 0 } else { *nearest.entry(rgb).or_insert_with(|| closest(palette, rgb)) });
            }
        }
        out
    };
    Ok(Pixels { width: w as i32, height: h as i32, data: Arc::new(data), rle: false, flags: 0 })
}

/// The palette index (1–254) nearest to a colour.
fn closest(palette: &[[u8; 3]; 256], c: [u8; 3]) -> u8 {
    let d = |p: [u8; 3]| (0..3).map(|i| (p[i] as i32 - c[i] as i32).pow(2)).sum::<i32>();
    (1..=254).min_by_key(|&i| d(palette[i])).unwrap_or(1) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(path: &Path, w: u32, h: u32, color: png::ColorType, palette: Option<Vec<u8>>, data: &[u8]) {
        let f = std::fs::File::create(path).unwrap();
        let mut enc = png::Encoder::new(f, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        if let Some(p) = palette {
            enc.set_palette(p);
        }
        enc.write_header().unwrap().write_image_data(data).unwrap();
    }

    #[test]
    fn indexed_png_keeps_indices_and_rgba_is_matched() {
        let dir = std::env::temp_dir().join(format!("orcbook-ovr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut palette = [[0u8; 3]; 256];
        palette[7] = [200, 10, 10];
        palette[9] = [10, 10, 200];

        let p = dir.join("a.png");
        write_png(&p, 2, 1, png::ColorType::Indexed, Some(vec![0; 768]), &[255, 7]);
        let px = decode_png(&p, &palette, true).unwrap();
        assert_eq!((px.width, px.height, &px.data[..]), (2, 1, &[255u8, 7][..]));

        let p = dir.join("b.png");
        write_png(&p, 3, 1, png::ColorType::Rgba, None, &[190, 20, 0, 255, 0, 0, 250, 255, 9, 9, 9, 0]);
        let px = decode_png(&p, &palette, false).unwrap();
        assert_eq!(&px.data[..], &[7, 9, 0], "nearest colours; transparent stays 0");
        assert!(decode_png(&p, &palette, true).is_err(), "shadow sprites must be indexed");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn scan_indexes_by_container_kind_and_name() {
        let dir = std::env::temp_dir().join(format!("orcbook-scan-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Warcr005/BMAP")).unwrap();
        std::fs::create_dir_all(dir.join("warcr005/wave")).unwrap();
        std::fs::create_dir_all(dir.join("warcr005/fonts")).unwrap();
        std::fs::write(dir.join("Warcr005/BMAP/Background.PNG"), b"").unwrap();
        std::fs::write(dir.join("warcr005/wave/0x0c99.wav"), b"").unwrap();
        std::fs::write(dir.join("warcr005/wave/notes.txt"), b"").unwrap();
        let o = Overrides::scan(&dir).unwrap();
        assert_eq!(o.len(), 2);
        assert!(o.files.contains_key(&("warcr005".into(), Tag::BMAP, "background".into())));
        assert!(o.files.contains_key(&("warcr005".into(), Tag::WAVE, "0x0c99".into())));
        assert_eq!(o.problems.lock().unwrap().len(), 2, "the fonts folder and notes.txt");
        std::fs::remove_dir_all(dir).ok();
    }
}
