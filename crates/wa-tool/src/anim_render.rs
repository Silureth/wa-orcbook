//! `wa-tool anim`: play an animation (with the sub-animations it starts)
//! and render every frame. A tiny stand-in for the engine's sprite stage,
//! good enough to look at animations; the real stage comes with the engine.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use wa_anim::{Action, Animation, Player};
use wa_gfx::{Bitmap, Palette, ShadingTable};
use wa_rsc::{Archive, Directory, Tag};

/// Where an animation's sprite ids are looked up.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Scope {
    /// The root BMAP section of archive `n` (then the other archives).
    Root(usize),
    /// The BMAP section of the nested bundle `ANIM id` in archive `n`.
    Bundle(usize, u16),
}

struct Instance {
    handle: u32,
    player: Player,
    scope: Scope,
    x: i32,
    y: i32,
}

struct Sprite {
    scope: Scope,
    bitmap: u16,
    x: i32,
    y: i32,
    layer: u16,
    order: u64,
}

pub struct Options<'a> {
    pub archives: &'a [Archive],
    pub id: u16,
    pub background: Option<u16>,
    pub at: (i32, i32),
    pub max_frames: usize,
    /// Shading table (STBL id) per slot. Scripts install these with
    /// SetShadingTable; until we run scripts, unlisted slots get the first
    /// STBL found.
    pub shading: Vec<(u8, u16)>,
}

pub struct Rendered {
    pub width: u32,
    pub height: u32,
    /// Palette indices per frame.
    pub frames: Vec<Vec<u8>>,
    /// RGB palette for the frames (entry 0 is the backdrop when there is
    /// no background).
    pub palette: Vec<u8>,
    pub log: Vec<String>,
}

pub fn render(opts: &Options, palette: &Palette) -> Result<Rendered> {
    let mut stage = Stage { archives: opts.archives, bitmaps: HashMap::new(), next_handle: 1, order: 0 };

    let (width, height, background) = match opts.background {
        Some(id) => {
            let bm = stage.bitmap(Scope::Root(0), id).with_context(|| format!("background {id:#06x} not found"))?;
            (bm.width as u32, bm.height as u32, Some(bm.pixels.clone()))
        }
        None => (640, 480, None),
    };
    let tables = shading_tables(opts)?;

    let mut instances = vec![stage.instantiate(opts.id, opts.at, None)?];
    let mut sprites: HashMap<(u32, u16), Sprite> = HashMap::new();
    let mut frames = Vec::new();
    let mut log = Vec::new();

    while instances.iter().any(|i| !i.player.is_finished()) && frames.len() < opts.max_frames {
        // Pass 1 for every instance (may append sub-animations, which take
        // part in this same tick), then pass 2 for every instance.
        let mut i = 0;
        while i < instances.len() {
            let actions = instances[i].player.events()?;
            for a in actions {
                log.push(format!("{:3} anim {:#06x}: {a}", frames.len() + 1, instances[i].handle & 0xFFFF));
                match a {
                    Action::StartAnimation { id } => {
                        let at = (instances[i].x, instances[i].y);
                        match stage.instantiate(id, at, Some(instances[i].scope)) {
                            Ok(sub) => instances.push(sub),
                            Err(e) => log.push(format!("    (could not start {id:#06x}: {e})")),
                        }
                    }
                    other => apply(&mut stage, &instances[i], other, &mut sprites),
                }
            }
            i += 1;
        }
        for inst in &mut instances {
            for a in inst.player.frame()? {
                log.push(format!("{:3} anim {:#06x}: {a}", frames.len() + 1, inst.handle & 0xFFFF));
                apply(&mut stage, inst, a, &mut sprites);
            }
        }
        frames.push(compose(&mut stage, width, height, background.as_deref(), &sprites, &tables));
    }
    let mut rgb: Vec<u8> = (0..=255u8).flat_map(|i| palette.rgb(i)).collect();
    if background.is_none() {
        rgb[..3].copy_from_slice(&[40, 40, 48]);
    }
    Ok(Rendered { width, height, frames, palette: rgb, log })
}

fn apply(stage: &mut Stage, inst: &Instance, action: Action, sprites: &mut HashMap<(u32, u16), Sprite>) {
    match action {
        Action::DrawSprite { bitmap, x, y, layer, persistent } => {
            // Persistent sprites go to group 0 and outlive the animation.
            let group = if persistent { 0 } else { inst.handle };
            // Moving an existing sprite keeps its place among equal layers
            // (the engine only re-sorts when the layer changes).
            let order = match sprites.get(&(group, bitmap)) {
                Some(old) if old.layer == layer => old.order,
                _ => {
                    stage.order += 1;
                    stage.order
                }
            };
            sprites.insert(
                (group, bitmap),
                Sprite { scope: inst.scope, bitmap, x: inst.x + x as i32, y: inst.y + y as i32, layer, order },
            );
        }
        Action::ClearSprite { bitmap } => {
            sprites.remove(&(inst.handle, bitmap));
        }
        _ => {}
    }
}

struct Stage<'a> {
    archives: &'a [Archive],
    bitmaps: HashMap<(Scope, u16), Option<Arc<Bitmap>>>,
    next_handle: u32,
    order: u64,
}

impl Stage<'_> {
    fn find_anim(&self, id: u16) -> Option<(usize, &wa_rsc::Entry)> {
        self.archives.iter().enumerate().find_map(|(n, a)| a.get(Tag::ANIM, id).map(|e| (n, e)))
    }

    /// Start animation `id`. A reference track inside a bundle first looks
    /// for a sub-animation of that bundle, then for a top-level animation.
    fn instantiate(&mut self, id: u16, at: (i32, i32), parent: Option<Scope>) -> Result<Instance> {
        let in_bundle = match parent {
            Some(Scope::Bundle(n, b)) => {
                self.bundle_dir(n, b).and_then(|d| d.get(Tag::ANIM, id)).map(|e| (self.archives[n].bytes(e), Scope::Bundle(n, b)))
            }
            _ => None,
        };
        let (bytes, scope) = match in_bundle {
            Some(found) => found,
            None => {
                let (n, entry) = self.find_anim(id).with_context(|| format!("ANIM {id:#06x} not found"))?;
                let a = &self.archives[n];
                match &entry.nested {
                    // A bundle's main program has the bundle's own id.
                    Some(dir) => {
                        let anims = dir.section(Tag::ANIM).context("bundle has no ANIM")?;
                        let main = anims.entries.iter().find(|e| e.id == id).or(anims.entries.first()).context("empty bundle")?;
                        (a.bytes(main), Scope::Bundle(n, id))
                    }
                    None => (a.bytes(entry), Scope::Root(n)),
                }
            }
        };
        let anim = Animation::parse(bytes)?;
        let handle = self.next_handle << 16 | id as u32;
        self.next_handle += 1;
        Ok(Instance { handle, player: Player::new(Arc::new(anim)), scope, x: at.0, y: at.1 })
    }

    fn bundle_dir(&self, n: usize, id: u16) -> Option<&Directory> {
        self.archives[n].get(Tag::ANIM, id)?.nested.as_deref()
    }

    fn bitmap(&mut self, scope: Scope, id: u16) -> Option<Arc<Bitmap>> {
        if let Some(b) = self.bitmaps.get(&(scope, id)) {
            return b.clone();
        }
        let found = match scope {
            Scope::Bundle(n, anim) => self
                .bundle_dir(n, anim)
                .and_then(|d| d.get(Tag::BMAP, id))
                .map(|e| self.archives[n].bytes(e)),
            Scope::Root(n) => std::iter::once(n)
                .chain((0..self.archives.len()).filter(|&m| m != n))
                .find_map(|m| self.archives[m].get(Tag::BMAP, id).map(|e| self.archives[m].bytes(e))),
        };
        let bm = found.and_then(|bytes| Bitmap::decode(bytes).ok()).map(Arc::new);
        self.bitmaps.insert((scope, id), bm.clone());
        bm
    }
}

fn shading_tables(opts: &Options) -> Result<Vec<Option<ShadingTable>>> {
    let load = |id: u16| -> Result<Option<ShadingTable>> {
        let found = opts.archives.iter().find_map(|a| a.get(Tag::STBL, id).map(|e| a.bytes(e)));
        found.map(|bytes| ShadingTable::parse(bytes).context("bad STBL")).transpose()
    };
    let first = opts
        .archives
        .iter()
        .find_map(|a| a.root().section(Tag::STBL)?.entries.first().map(|e| a.bytes(e)))
        .map(ShadingTable::parse)
        .transpose()?;
    let mut tables = vec![first; 16];
    for &(slot, id) in &opts.shading {
        tables[slot as usize & 15] = load(id)?;
        if tables[slot as usize & 15].is_none() {
            bail!("STBL {id:#06x} not found");
        }
    }
    Ok(tables)
}

/// Composite in palette indices, as the engine does (shading sprites remap
/// what is underneath).
fn compose(
    stage: &mut Stage,
    width: u32,
    height: u32,
    background: Option<&[u8]>,
    sprites: &HashMap<(u32, u16), Sprite>,
    tables: &[Option<ShadingTable>],
) -> Vec<u8> {
    let (w, h) = (width as i32, height as i32);
    let mut canvas = match background {
        Some(bg) => bg.to_vec(),
        None => vec![0u8; (w * h) as usize],
    };
    let mut order: Vec<&Sprite> = sprites.values().collect();
    // The engine keeps sprites sorted by descending layer and draws from
    // the highest: layer 1 is in front. Equal layers draw oldest first.
    order.sort_by_key(|s| (std::cmp::Reverse(s.layer), s.order));
    for s in order {
        let Some(bm) = stage.bitmap(s.scope, s.bitmap) else { continue };
        let shading = wa_gfx::shading_slot(bm.header.flags).map(|slot| tables[slot as usize].as_ref());
        if shading == Some(None) {
            continue; // no table installed for this slot: the engine skips it too
        }
        for row in 0..bm.height as i32 {
            let y = s.y + row;
            if !(0..h).contains(&y) {
                continue;
            }
            for col in 0..bm.width as i32 {
                let x = s.x + col;
                let index = bm.pixels[(row * bm.width as i32 + col) as usize];
                if !(0..w).contains(&x) || index == wa_gfx::TRANSPARENT {
                    continue;
                }
                let at = (y * w + x) as usize;
                match shading {
                    Some(Some(table)) => canvas[at] = table.apply(index, canvas[at]),
                    _ if wa_gfx::is_drawn(index) => canvas[at] = index,
                    _ => {}
                }
            }
        }
    }
    canvas
}

fn indexed_encoder<W: std::io::Write>(w: W, r: &Rendered) -> png::Encoder<'static, W> {
    let mut enc = png::Encoder::new(w, r.width, r.height);
    enc.set_color(png::ColorType::Indexed);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_palette(r.palette.clone());
    enc.set_compression(png::Compression::Best);
    enc
}

/// Write one frame as an indexed PNG.
pub fn write_frame(path: &Path, r: &Rendered, frame: usize) -> Result<()> {
    let w = std::io::BufWriter::new(std::fs::File::create(path)?);
    indexed_encoder(w, r).write_header()?.write_image_data(&r.frames[frame])?;
    Ok(())
}

/// Write the frames as an animated PNG at the engine's 8 frames per second.
pub fn write_apng(path: &Path, r: &Rendered) -> Result<()> {
    if r.frames.is_empty() {
        bail!("no frames to write");
    }
    let w = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = indexed_encoder(w, r);
    enc.set_animated(r.frames.len() as u32, 0)?;
    enc.set_frame_delay(1, 8)?;
    let mut writer = enc.write_header()?;
    let w = r.width as usize;
    for (n, f) in r.frames.iter().enumerate() {
        // After the first frame, store only the rectangle that changed;
        // earlier pixels stay (dispose: none, blend: source).
        let (x0, y0, x1, y1) = match n {
            0 => (0, 0, w, r.height as usize),
            _ => changed_rect(&r.frames[n - 1], f, w).unwrap_or((0, 0, 1, 1)),
        };
        // The png crate checks each call against the current size and
        // position, so move to the origin before resizing.
        writer.set_frame_position(0, 0)?;
        writer.set_frame_dimension((x1 - x0) as u32, (y1 - y0) as u32)?;
        writer.set_frame_position(x0 as u32, y0 as u32)?;
        writer.set_dispose_op(png::DisposeOp::None)?;
        writer.set_blend_op(png::BlendOp::Source)?;
        let mut part = Vec::with_capacity((x1 - x0) * (y1 - y0));
        for y in y0..y1 {
            part.extend_from_slice(&f[y * w + x0..y * w + x1]);
        }
        writer.write_image_data(&part)?;
    }
    writer.finish()?;
    Ok(())
}

/// Bounding box (x0, y0, x1, y1), exclusive, of the pixels that differ.
fn changed_rect(a: &[u8], b: &[u8], w: usize) -> Option<(usize, usize, usize, usize)> {
    let mut rect: Option<(usize, usize, usize, usize)> = None;
    for (y, (ra, rb)) in a.chunks_exact(w).zip(b.chunks_exact(w)).enumerate() {
        let Some(first) = ra.iter().zip(rb).position(|(p, q)| p != q) else { continue };
        let last = w - ra.iter().rev().zip(rb.iter().rev()).position(|(p, q)| p != q).unwrap();
        rect = Some(match rect {
            None => (first, y, last, y + 1),
            Some((x0, y0, x1, _)) => (x0.min(first), y0, x1.max(last), y + 1),
        });
    }
    rect
}
