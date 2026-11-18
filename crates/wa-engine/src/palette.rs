//! The screen palette: 256 master colours plus a brightness percentage
//! (play44 palette module, core routine 0x10005730).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenPalette {
    pub master: [[u8; 3]; 256],
    pub brightness: u32,
}

impl Default for ScreenPalette {
    /// Start-up state: all black except entry 255 white.
    fn default() -> Self {
        let mut master = [[0; 3]; 256];
        master[255] = [255, 255, 255];
        ScreenPalette { master, brightness: 100 }
    }
}

impl ScreenPalette {
    /// Copy colours in at `start` and/or change the brightness (None
    /// keeps it). Entry 0 stays black and 255 white.
    pub fn set(&mut self, colors: Option<&[[u8; 3]]>, start: usize, brightness: Option<u32>) {
        if let Some(b) = brightness {
            self.brightness = b.min(100);
        }
        if let Some(c) = colors {
            for (i, rgb) in c.iter().enumerate() {
                if let Some(slot) = self.master.get_mut(start + i) {
                    *slot = *rgb;
                }
            }
        }
        self.master[0] = [0, 0, 0];
        self.master[255] = [255, 255, 255];
    }

    /// The colours as shown: master × brightness / 100. The fixed
    /// entries 0 and 255 are scaled too, matching the engine, which only
    /// skips them when re-applying brightness alone.
    pub fn output(&self) -> [[u8; 3]; 256] {
        let mut out = self.master;
        for rgb in &mut out[1..255] {
            for c in rgb.iter_mut() {
                *c = (*c as u32 * self.brightness / 100) as u8;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_and_fixed_entries() {
        let mut p = ScreenPalette::default();
        p.set(Some(&[[10, 20, 30], [200, 100, 50]]), 0, Some(50));
        assert_eq!(p.master[0], [0, 0, 0], "entry 0 forced black");
        assert_eq!(p.master[1], [200, 100, 50]);
        assert_eq!(p.output()[1], [100, 50, 25]);
        p.set(None, 0, Some(250));
        assert_eq!(p.brightness, 100);
        assert_eq!(p.output()[255], [255, 255, 255]);
    }
}
