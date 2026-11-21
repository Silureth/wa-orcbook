//! Presenting the 640×480 palettised screen in a window of any size:
//! scaled up keeping 4:3 (whole multiples when the window is big enough,
//! for crisp pixels) and centred on black.

pub const W: u32 = 640;
pub const H: u32 = 480;

/// Where the game picture lands in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub window: (u32, u32),
    /// Top-left corner and size of the picture.
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Layout {
    pub fn new(ww: u32, wh: u32) -> Layout {
        let (ww, wh) = (ww.max(1), wh.max(1));
        let whole = (ww / W).min(wh / H);
        let (w, h) = if whole >= 1 {
            (W * whole, H * whole)
        } else if ww * H <= wh * W {
            (ww, ww * H / W)
        } else {
            (wh * W / H, wh)
        };
        Layout { window: (ww, wh), x: (ww - w) / 2, y: (wh - h) / 2, w: w.max(1), h: h.max(1) }
    }

    /// A window position (physical pixels) as the nearest game screen
    /// position.
    pub fn game_point(self, px: f64, py: f64) -> (i32, i32) {
        let gx = (px - self.x as f64) * W as f64 / self.w as f64;
        let gy = (py - self.y as f64) * H as f64 / self.h as f64;
        (gx.clamp(0.0, W as f64 - 1.0) as i32, gy.clamp(0.0, H as f64 - 1.0) as i32)
    }
}

/// Scale `pixels` (640×480 palette indices) through `palette` into
/// `out` (0RGB, window-sized, row-major).
pub fn present(layout: &Layout, pixels: &[u8], palette: &[[u8; 3]; 256], out: &mut [u32]) {
    let (ww, wh) = layout.window;
    let rgb: Vec<u32> = palette.iter().map(|&[r, g, b]| (r as u32) << 16 | (g as u32) << 8 | b as u32).collect();
    let cols: Vec<usize> = (0..layout.w).map(|x| (x * W / layout.w) as usize).collect();
    for wy in 0..wh {
        let row = &mut out[(wy * ww) as usize..((wy + 1) * ww) as usize];
        if wy < layout.y || wy >= layout.y + layout.h {
            row.fill(0);
            continue;
        }
        let sy = ((wy - layout.y) * H / layout.h) as usize;
        let src = &pixels[sy * W as usize..(sy + 1) * W as usize];
        let (left, rest) = row.split_at_mut(layout.x as usize);
        let (mid, right) = rest.split_at_mut(layout.w as usize);
        left.fill(0);
        right.fill(0);
        for (d, &sx) in mid.iter_mut().zip(&cols) {
            *d = rgb[src[sx] as usize];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_keep_4_3_and_prefer_whole_multiples() {
        assert_eq!(Layout::new(1280, 960), Layout { window: (1280, 960), x: 0, y: 0, w: 1280, h: 960 });
        // 1920×1080: ×2 (1280×960) centred.
        assert_eq!(Layout::new(1920, 1080), Layout { window: (1920, 1080), x: 320, y: 60, w: 1280, h: 960 });
        // Smaller than 640×480: shrink, keeping the aspect.
        assert_eq!(Layout::new(320, 480), Layout { window: (320, 480), x: 0, y: 120, w: 320, h: 240 });
    }

    #[test]
    fn maps_window_points_to_the_game() {
        let l = Layout::new(1920, 1080);
        assert_eq!(l.game_point(320.0, 60.0), (0, 0));
        assert_eq!(l.game_point(1599.0, 1019.0), (639, 479));
        assert_eq!(l.game_point(2000.0, 500.0), (639, 220));
        assert_eq!(l.game_point(10.0, 10.0), (0, 0));
    }

    #[test]
    fn presents_through_the_palette_with_borders() {
        let l = Layout::new(1282, 960);
        let mut palette = [[0u8; 3]; 256];
        palette[1] = [0x12, 0x34, 0x56];
        let pixels = vec![1u8; (W * H) as usize];
        let mut out = vec![7u32; 1282 * 960];
        present(&l, &pixels, &palette, &mut out);
        assert_eq!((out[0], out[1], out[1280], out[1281]), (0, 0x123456, 0x123456, 0));
    }
}
