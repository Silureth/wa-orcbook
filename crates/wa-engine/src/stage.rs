//! The sprite stage: background, scroll position and the sprite list, in
//! world (background) coordinates. Rendering follows play44's sprite
//! engine; see `docs/sprite-engine.md`.

use std::sync::Arc;

use wa_gfx::{Bitmap, Method, ShadingTable};

pub const SCREEN_W: i32 = 640;
pub const SCREEN_H: i32 = 480;

/// Pixels of a sprite or background, top-down palette indices.
#[derive(Debug, Clone)]
pub struct Pixels {
    pub width: i32,
    pub height: i32,
    pub data: Arc<Vec<u8>>,
    /// RLE sprites (method 4) and raw images differ in how index 255 and a
    /// missing background are handled.
    pub rle: bool,
    /// Bitmap flags byte (0x2X = shading sprite using slot X).
    pub flags: u8,
}

impl Pixels {
    pub fn from_bitmap(b: &Bitmap) -> Pixels {
        Pixels {
            width: b.width as i32,
            height: b.height as i32,
            data: Arc::new(b.pixels.clone()),
            rle: b.header.method == Method::Sprite,
            flags: b.header.flags,
        }
    }

    pub fn filled(width: i32, height: i32, value: u8, flags: u8) -> Pixels {
        let n = (width.max(0) * height.max(0)) as usize;
        Pixels { width, height, data: Arc::new(vec![value; n]), rle: false, flags }
    }

    fn at(&self, x: i32, y: i32) -> u8 {
        self.data[(y * self.width + x) as usize]
    }
}

#[derive(Debug, Clone)]
pub struct Sprite {
    /// Bitmap / sprite id.
    pub id: u16,
    pub group: u32,
    pub layer: u16,
    /// World position of the top-left corner and the drawn size.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub pixels: Pixels,
}

impl Sprite {
    fn scaled(&self) -> bool {
        self.w != self.pixels.width || self.h != self.pixels.height
    }
}

#[derive(Default)]
pub struct Stage {
    pub background: Option<Pixels>,
    pub default_color: u8,
    pub scroll: (i32, i32),
    /// Drawing order: back to front (sorted by descending layer).
    pub sprites: Vec<Sprite>,
    pub shading: [Option<ShadingTable>; 16],
}

/// M(id, g): the sprite match used by DrawSprite and animation sprites.
fn matches(s: &Sprite, id: u16, group: u32) -> bool {
    s.id == id && s.group >> 16 == group >> 16 && (s.group & 0xFFFF == 0 || group == 0 || s.group == group)
}

impl Stage {
    fn insert(&mut self, s: Sprite) {
        // After every sprite with a layer ≥ this one (descending order).
        let at = self.sprites.iter().position(|o| o.layer < s.layer).unwrap_or(self.sprites.len());
        self.sprites.insert(at, s);
    }

    fn relayer(&mut self, i: usize, layer: u16) {
        if self.sprites[i].layer != layer {
            let mut s = self.sprites.remove(i);
            s.layer = layer;
            self.insert(s);
        }
    }

    /// DrawSprite core / animation sprite (0x88D0, 0x88D7). `pixels` is
    /// only needed to create a new sprite. `scale` is in percent with a
    /// pivot relative to the position; None keeps the scale of an
    /// existing sprite. Returns true if a sprite was created.
    #[allow(clippy::too_many_arguments)] // mirrors the engine message (0x88D7)
    pub fn draw(
        &mut self,
        id: u16,
        group: u32,
        layer: u16,
        pos: (i32, i32),
        pivot: (i32, i32),
        scale: Option<f64>,
        pixels: impl FnOnce() -> Option<Pixels>,
    ) -> bool {
        let place = |w: i32, h: i32, s: f64| {
            let s = s.clamp(5.0, 500.0) / 100.0;
            if (s - 1.0).abs() < 1e-9 {
                return (pos.0, pos.1, w, h);
            }
            let l = (pivot.0 as f64 * (1.0 - s)).ceil() as i32 + pos.0;
            let t = (pivot.1 as f64 * (1.0 - s)).ceil() as i32 + pos.1;
            let r = ((w as f64 - 0.1) * s + pivot.0 as f64 * (1.0 - s)).floor() as i32 + 1 + pos.0;
            let b = ((h as f64 - 0.1) * s + pivot.1 as f64 * (1.0 - s)).floor() as i32 + 1 + pos.1;
            (l, t, (r - l).max(0), (b - t).max(0))
        };
        if let Some(i) = self.sprites.iter().position(|s| matches(s, id, group)) {
            let s = &mut self.sprites[i];
            s.group = group;
            let cur = 100.0 * s.w as f64 / s.pixels.width.max(1) as f64;
            let (x, y, w, h) = place(s.pixels.width, s.pixels.height, scale.unwrap_or(cur));
            (s.x, s.y, s.w, s.h) = (x, y, w, h);
            self.relayer(i, layer);
            return false;
        }
        if let Some(px) = pixels() {
            let (x, y, w, h) = place(px.width, px.height, scale.unwrap_or(100.0));
            self.insert(Sprite { id, group, layer, x, y, w, h, pixels: px });
        }
        true
    }

    /// 0x88EF / MoveSprite-style relative move of the M match.
    pub fn shift(&mut self, id: u16, group: u32, dx: i32, dy: i32, dlayer: i32) {
        if let Some(i) = self.sprites.iter().position(|s| matches(s, id, group)) {
            self.sprites[i].x += dx;
            self.sprites[i].y += dy;
            let layer = (self.sprites[i].layer as i32 + dlayer) as u16;
            self.relayer(i, layer);
        }
    }

    /// MoveSprite 0x88EA: the first sprite with this id in a hi16 = 0
    /// group; its group becomes 0. `scale` 0 keeps the size.
    pub fn move_sprite(&mut self, id: u16, dx: i32, dy: i32, dlayer: i32, scale: i32) {
        if let Some(i) = self.sprites.iter().position(|s| s.id == id && s.group >> 16 == 0) {
            let s = &mut self.sprites[i];
            s.group = 0;
            s.x += dx;
            s.y += dy;
            if scale != 0 {
                let f = scale.clamp(5, 500) as f64 / 100.0;
                s.w = (s.pixels.width as f64 * f).round() as i32;
                s.h = (s.pixels.height as f64 * f).round() as i32;
            }
            let layer = (s.layer as i32 + dlayer) as u16;
            self.relayer(i, layer);
        }
    }

    /// ClearSprite 0x88D1.
    pub fn clear(&mut self, id: u16, group: u32) {
        self.sprites.retain(|s| {
            let id_ok = id == 0 || s.id == id;
            let group_ok = group == 0 || s.group == group || (group & 0xFFFF == 0 && group >> 16 == s.group >> 16);
            !(id_ok && group_ok)
        });
    }

    /// Put a ready-made sprite on stage at its layer (LoadSprite).
    pub fn add(&mut self, s: Sprite) {
        self.insert(s);
    }

    /// CreateSprite 0x88E9: a new raw sprite at (0, 0), group 0, layer 0.
    pub fn create(&mut self, id: u16, format: u32, w: i32, h: i32, fill: u8) {
        let flags = (format >> 8) as u8;
        let px = Pixels::filled(w, h, fill, flags);
        self.insert(Sprite { id, group: 0, layer: 0, x: 0, y: 0, w, h, pixels: px });
    }

    /// 0x8947: the sprite scripts mean by a bare id (the first with that
    /// id in a hi16 = 0 group).
    pub fn find(&self, id: u16) -> Option<usize> {
        self.sprites.iter().position(|s| s.id == id && s.group >> 16 == 0)
    }

    /// GetSpriteSize from a live sprite (unscaled size).
    pub fn size_of(&self, id: u16) -> Option<(i32, i32)> {
        self.find(id).map(|i| (self.sprites[i].pixels.width, self.sprites[i].pixels.height))
    }

    /// 0x8945: the topmost sprite with a non-zero pixel at a world point,
    /// ignoring layer-0 sprites.
    pub fn object_at(&self, x: i32, y: i32) -> u16 {
        for s in self.sprites.iter().rev() {
            if s.layer == 0 || x < s.x || y < s.y || x >= s.x + s.w || y >= s.y + s.h {
                continue;
            }
            let (sx, sy) = ((x - s.x) * s.pixels.width / s.w.max(1), (y - s.y) * s.pixels.height / s.h.max(1));
            if s.pixels.at(sx, sy) != 0 {
                return s.id;
            }
        }
        0
    }

    /// SetBackground 0x88CD: also resets the scroll.
    pub fn set_background(&mut self, px: Option<Pixels>) {
        self.scroll = (0, 0);
        self.background = px.map(|p| {
            if p.rle || p.flags != 0 && p.flags & 0xF0 == 0 {
                Pixels::filled(p.width, p.height, 0xFE, 0)
            } else {
                p
            }
        });
    }

    /// Render the visible 640×480 view (palette indices, top-down).
    pub fn render(&self) -> Vec<u8> {
        let (sx, sy) = self.scroll;
        let mut screen = vec![self.default_color; (SCREEN_W * SCREEN_H) as usize];
        let bg_at = |wx: i32, wy: i32| -> Option<u8> {
            let b = self.background.as_ref()?;
            (wx >= 0 && wy >= 0 && wx < b.width && wy < b.height).then(|| b.at(wx, wy))
        };
        if self.background.is_some() {
            for y in 0..SCREEN_H {
                for x in 0..SCREEN_W {
                    if let Some(p) = bg_at(x + sx, y + sy) {
                        screen[(y * SCREEN_W + x) as usize] = p;
                    }
                }
            }
        }
        let has_bg = self.background.is_some();
        for s in &self.sprites {
            let shading = wa_gfx::shading_slot(s.pixels.flags);
            if shading.is_none() && !s.pixels.rle && !has_bg {
                continue; // raw sprites need a background in the original
            }
            if s.scaled() && !has_bg {
                continue;
            }
            let table = shading.and_then(|slot| self.shading[slot as usize].as_ref());
            if shading.is_some() && table.is_none() {
                continue;
            }
            for dy in 0..s.h {
                let wy = s.y + dy;
                let y = wy - sy;
                if !(0..SCREEN_H).contains(&y) {
                    continue;
                }
                let py = dy * s.pixels.height / s.h.max(1);
                for dx in 0..s.w {
                    let wx = s.x + dx;
                    let x = wx - sx;
                    if !(0..SCREEN_W).contains(&x) {
                        continue;
                    }
                    let p = s.pixels.at(dx * s.pixels.width / s.w.max(1), py);
                    if p == 0 {
                        continue;
                    }
                    let at = (y * SCREEN_W + x) as usize;
                    if let Some(t) = table {
                        screen[at] = t.apply(p, screen[at]);
                    } else if p == 255 && has_bg {
                        if let Some(b) = bg_at(wx, wy) {
                            screen[at] = b;
                        }
                    } else {
                        screen[at] = p;
                    }
                }
            }
        }
        screen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(w: i32, h: i32, v: u8) -> Option<Pixels> {
        Some(Pixels { rle: true, ..Pixels::filled(w, h, v, 0) })
    }

    #[test]
    fn layers_matching_and_clearing() {
        let mut st = Stage::default();
        st.set_background(Some(Pixels::filled(1280, 480, 7, 0)));
        assert!(st.draw(1, 0x10005, 10, (0, 0), (0, 0), None, || px(4, 4, 1)));
        assert!(st.draw(2, 0x10005, 5, (2, 2), (0, 0), None, || px(4, 4, 2)));
        // Layer 5 is in front of layer 10.
        assert_eq!(st.sprites.iter().map(|s| s.id).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(st.object_at(3, 3), 2);
        // Re-drawing an existing sprite moves it without new pixels.
        assert!(!st.draw(1, 0x10005, 1, (100, 0), (0, 0), None, || panic!("must not reload")));
        assert_eq!(st.sprites.last().unwrap().id, 1, "layer 1 is now frontmost");
        let screen = st.render();
        assert_eq!(screen[0], 7);
        assert_eq!(screen[100], 1);
        st.clear(0, 0x10000); // everything in hi16 = 1
        assert!(st.sprites.is_empty());
    }

    #[test]
    fn scroll_and_background_pixel_rule() {
        let mut st = Stage::default();
        st.set_background(Some(Pixels::filled(1280, 480, 9, 0)));
        st.scroll = (640, 0);
        st.draw(3, 0, 1, (650, 10), (0, 0), None, || px(2, 1, 255));
        let screen = st.render();
        assert_eq!(screen[(10 * SCREEN_W + 10) as usize], 9, "255 shows the background");
        st.set_background(None);
        assert_eq!(st.scroll, (0, 0));
    }

    #[test]
    fn scaled_about_pivot() {
        let mut st = Stage::default();
        st.draw(4, 0, 1, (100, 100), (10, 10), Some(50.0), || px(20, 20, 3));
        let s = &st.sprites[0];
        assert_eq!((s.x, s.y, s.w, s.h), (105, 105, 10, 10));
    }
}
