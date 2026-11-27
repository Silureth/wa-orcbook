//! Copying pictures between sprites, and sprites to and from files:
//! RenderSprite2Sprite (0x8900), SaveSprite (0x8913), LoadSprite (0x8912).
//!
//! The scripts use them for the save menu's thumbnail (the screen at 10 %
//! into a 64×48 sprite) and for F12 screenshots (the screen into a 640×480
//! sprite, which SaveSprite writes at offset 1078 of a file the script
//! then completes with a BMP header and palette).

use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Arc;

use wa_script::Vm;

use crate::World;
use crate::stage::{Pixels, SCREEN_H, SCREEN_W, Sprite};

/// "SPRT", then id, group, format, layer, left, top, width, height.
const HEADER: usize = 36;

impl World {
    /// RenderSprite2Sprite(dst, src, x, y, scale %): draw `src` into the
    /// raw sprite `dst` (−1: the background) at (x, y), scaled. `src` −2 is
    /// the screen as currently composed, −1 the background, otherwise a
    /// sprite (bare id) or a bitmap. `scale` is a float (the scripts push
    /// it as f32). Scaling takes the nearest source pixel.
    pub(crate) fn render_sprite_to_sprite(&mut self, dst: i32, src: i32, x: i32, y: i32, scale: f32) -> i32 {
        let source = match src {
            -2 => Some(Pixels {
                width: SCREEN_W,
                height: SCREEN_H,
                data: Arc::new(self.stage.render()),
                rle: false,
                flags: 0,
            }),
            -1 => self.stage.background.clone(),
            id => {
                let id = id as u16;
                self.stage.find(id).map(|i| self.stage.sprites[i].pixels.clone()).or_else(|| self.bitmap(id))
            }
        };
        let Some(s) = source else { return 0 };
        let target = match dst {
            -1 => self.stage.background.as_mut(),
            id => self.stage.find(id as u16).map(|i| &mut self.stage.sprites[i].pixels),
        };
        let Some(t) = target else { return 0 };
        let scale = if scale > 0.0 && scale.is_finite() { scale as f64 / 100.0 } else { 1.0 };
        let (w, h) = ((s.width as f64 * scale) as i32, (s.height as f64 * scale) as i32);
        let (tw, th) = (t.width, t.height);
        let data = Arc::make_mut(&mut t.data);
        for dy in 0..h {
            let ty = y + dy;
            let sy = (dy as f64 / scale) as i32;
            if !(0..th).contains(&ty) || sy >= s.height {
                continue;
            }
            for dx in 0..w {
                let (tx, sx) = (x + dx, (dx as f64 / scale) as i32);
                if (0..tw).contains(&tx) && sx < s.width {
                    data[(ty * tw + tx) as usize] = s.data[(sy * s.width + sx) as usize];
                }
            }
        }
        1
    }

    /// SaveSprite(file, id, offset, &size): the sprite's header and pixels
    /// (rows bottom-up, as a BMP stores them) at `offset` in a file of the
    /// save directory. `size` gets the bytes written. Result 1/0.
    pub(crate) fn save_sprite(&mut self, vm: &mut Vm, args: &[i32]) -> i32 {
        let a = |i: usize| args.get(i).copied().unwrap_or(0);
        let Some(name) = vm.strings.text(a(0)) else { return 0 };
        let Some(i) = self.stage.find(a(1) as u16) else { return 0 };
        let s = &self.stage.sprites[i];
        let (w, h) = (s.pixels.width, s.pixels.height);
        let mut out = b"SPRT".to_vec();
        let format = (s.pixels.flags as i32) << 8;
        for v in [s.id as i32, s.group as i32, format, s.layer as i32, s.x, s.y, w, h] {
            out.extend(v.to_le_bytes());
        }
        for row in (0..h).rev() {
            out.extend(&s.pixels.data[(row * w) as usize..((row + 1) * w) as usize]);
        }
        let dir = self.save_dir();
        let written = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            let mut f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(&name))?;
            f.seek(SeekFrom::Start(a(2).max(0) as u64))?;
            f.write_all(&out)
        })();
        if written.is_err() {
            return 0;
        }
        if let Some(p) = Vm::address_of_native(a(3)) {
            vm.write_i32(p, out.len() as i32);
        }
        1
    }

    /// LoadSprite(file, offset): reads what SaveSprite wrote and puts the
    /// sprite back on stage. Result: its id, or 0.
    pub(crate) fn load_sprite(&mut self, vm: &mut Vm, args: &[i32]) -> i32 {
        let a = |i: usize| args.get(i).copied().unwrap_or(0);
        let Some(name) = vm.strings.text(a(0)) else { return 0 };
        let read = (|| -> std::io::Result<Vec<u8>> {
            let mut f = std::fs::File::open(self.save_dir().join(&name))?;
            f.seek(SeekFrom::Start(a(1).max(0) as u64))?;
            let mut buf = Vec::new();
            f.read_to_end(&mut buf)?;
            Ok(buf)
        })();
        let Ok(buf) = read else { return 0 };
        if buf.len() < HEADER || &buf[..4] != b"SPRT" {
            return 0;
        }
        let v = |k: usize| i32::from_le_bytes(buf[4 + 4 * k..8 + 4 * k].try_into().unwrap());
        let (id, group, format, layer, x, y, w, h) = (v(0), v(1), v(2), v(3), v(4), v(5), v(6), v(7));
        if w <= 0 || h <= 0 || buf.len() < HEADER + (w * h) as usize {
            return 0;
        }
        let rows = &buf[HEADER..HEADER + (w * h) as usize];
        let mut data = Vec::with_capacity(rows.len());
        for row in (0..h).rev() {
            data.extend(&rows[(row * w) as usize..((row + 1) * w) as usize]);
        }
        let pixels = Pixels { width: w, height: h, data: Arc::new(data), rle: false, flags: (format >> 8) as u8 };
        self.stage.add(Sprite { id: id as u16, group: group as u32, layer: layer as u16, x, y, w, h, pixels });
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use crate::{Book, Engine};

    fn engine() -> Engine {
        Engine::new(Book::parse("[Common]\r\n", PathBuf::from(".")))
    }

    #[test]
    fn screen_into_a_thumbnail() {
        let mut e = engine();
        let w = &mut e.world;
        w.stage.set_background(Some(Pixels::filled(1280, 480, 7, 0)));
        w.stage.create(500, 0, 64, 48, 0);
        assert_eq!(w.render_sprite_to_sprite(500, -2, 0, 0, 10.0), 1);
        let t = &w.stage.sprites[w.stage.find(500).unwrap()].pixels;
        assert!(t.data.iter().all(|&p| p == 7), "every thumbnail pixel comes from the screen");
        assert_eq!(w.render_sprite_to_sprite(501, -2, 0, 0, 10.0), 0, "missing target");
    }

    #[test]
    fn sprite_file_round_trip() {
        let dir = std::env::temp_dir().join(format!("orcbook-sprite-{}", std::process::id()));
        let mut e = engine();
        e.set_ini("Common", "SaveDir", dir.to_str().unwrap());
        // A 2×2 sprite: rows [1, 2] and [3, 4], at (5, 6) on layer 9.
        let px = Pixels { width: 2, height: 2, data: Arc::new(vec![1, 2, 3, 4]), rle: false, flags: 0 };
        e.world.stage.add(Sprite { id: 700, group: 0, layer: 9, x: 5, y: 6, w: 2, h: 2, pixels: px });
        let mut file = 0;
        e.vm.strings.set(&mut file, "shot.bin".encode_utf16().collect());
        let size_at = 0x200;
        let size_ptr = (wa_script::vm::NATIVE_BASE + size_at as u32) as i32;
        assert_eq!(e.send(0x8913, &[file, 700, 10, size_ptr]), 1);
        assert_eq!(e.vm.read_i32(size_at), Some(36 + 4));
        let bytes = std::fs::read(dir.join("shot.bin")).unwrap();
        assert_eq!(&bytes[10..14], b"SPRT");
        assert_eq!(&bytes[46..], [3, 4, 1, 2], "rows bottom-up, as in a BMP");
        e.world.stage.clear(700, 0);
        assert_eq!(e.send(0x8912, &[file, 10]), 700);
        let s = &e.world.stage.sprites[e.world.stage.find(700).unwrap()];
        assert_eq!((s.x, s.y, s.layer, &s.pixels.data[..]), (5, 6, 9, &[1, 2, 3, 4][..]));
        std::fs::remove_dir_all(dir).ok();
    }
}
