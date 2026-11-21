//! Text output: UFI1 fonts drawn into raw sprites (play44's "Unicode
//! text" service). Behaviour per `docs/sprite-engine.md`, section Text.

use std::sync::Arc;

use wa_gfx::{Font, Glyph};
use wa_rsc::Tag;

use crate::World;
use crate::stage::Pixels;

const SLOTS: usize = 64;
const CR: u16 = 13;
const LF: u16 = 10;
const SPACE: u16 = b' ' as u16;
const ESCAPE: u16 = b'\\' as u16;
/// The bottom edge used when only measuring.
const UNBOUNDED: i32 = 0x8000;

#[derive(Clone)]
struct Slot {
    id: u16,
    font: Arc<Font>,
}

/// Font slots and the SetTextAlign state.
pub struct Text {
    slots: Vec<Option<Slot>>,
    /// Horizontal alignment: 0 left, 1 centre, 2 right.
    pub align: i32,
    /// Word-wrap over several lines (SetTextAlign v = 0) or one line only.
    pub multiline: bool,
    /// UniSetTextDirection (2 = right to left). Stored only: the game
    /// never calls it.
    pub direction: i32,
}

impl Default for Text {
    fn default() -> Self {
        Text { slots: vec![None; SLOTS], align: 0, multiline: true, direction: 0 }
    }
}

/// Glyph code of a UTF-16 unit. Fonts are indexed by the 8-bit
/// Windows-1252 code; strings hold UTF-16, so map the characters
/// Windows-1252 places in 0x80..0x9F back to their byte.
fn glyph_code(c: u16) -> u16 {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D,
        0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
        0x0153, 0x9D, 0x017E, 0x0178,
    ];
    if c < 0x100 {
        return c;
    }
    HIGH.iter().position(|&h| h == c).map_or(c, |i| 0x80 + i as u16)
}

fn is(c: u16, ch: u8) -> bool {
    c == ch as u16 || c == ch.to_ascii_lowercase() as u16
}

/// The number in an `\F<n>\` escape: up to 9 units before the closing
/// backslash, read like `strtol(…, 10)`. Leaves `i` on the last unit read.
fn slot_number(text: &[u16], i: &mut usize) -> i32 {
    let mut s = String::new();
    while s.len() < 9 && *i + 1 < text.len() && text[*i + 1] != ESCAPE {
        *i += 1;
        s.push(char::from_u32(text[*i] as u32).unwrap_or('?'));
    }
    let t = s.trim_start();
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let n = digits.bytes().take_while(u8::is_ascii_digit).fold(0i64, |n, d| n * 10 + (d - b'0') as i64);
    (if neg { -n } else { n }) as i32
}

/// Move `i` forward to the next backslash (or the last unit).
fn skip_to_escape(text: &[u16], i: &mut usize) {
    while *i + 1 < text.len() {
        *i += 1;
        if text[*i] == ESCAPE {
            break;
        }
    }
}

fn blit(px: &mut Pixels, g: &Glyph, x0: i32, y0: i32) {
    let (w, h) = (g.width as i32, g.height as i32);
    let data = Arc::make_mut(&mut px.data);
    for gy in 0..h {
        let y = y0 + gy;
        if !(0..px.height).contains(&y) {
            continue;
        }
        for gx in 0..w {
            let x = x0 + gx;
            let v = g.pixels[(gy * w + gx) as usize];
            if v != 0 && (0..px.width).contains(&x) {
                data[(y * px.width + x) as usize] = v;
            }
        }
    }
}

impl Text {
    /// UniSetFont: load font `id` into slot 0. 1 on success.
    pub fn set_font(&mut self, id: u16, load: impl FnOnce() -> Option<Font>) -> i32 {
        if self.slots[0].as_ref().is_some_and(|s| s.id == id) {
            return 1;
        }
        self.slots[0] = None;
        let shared = self.slots.iter().flatten().find(|s| s.id == id).map(|s| s.font.clone());
        match shared.or_else(|| load().map(Arc::new)) {
            Some(font) => {
                self.slots[0] = Some(Slot { id, font });
                1
            }
            None => 0,
        }
    }

    fn slot_font(&self, n: i32) -> Option<Arc<Font>> {
        let slot = self.slots.get(usize::try_from(n).ok()?)?.as_ref()?;
        Some(slot.font.clone())
    }

    /// Lay out (and, with a target, draw) `text` in the rectangle
    /// `l, t, r, b`. Returns the height used: from `t` to the bottom of
    /// the last line laid out. `text` is a scratch copy (`\D\…\D\` runs
    /// are reversed in place).
    pub fn layout(&self, text: &mut [u16], (l, t, r, b): (i32, i32, i32, i32), mut target: Option<&mut Pixels>) -> i32 {
        let n = text.len();
        // The font in use; `\F<n>\` switches it.
        let mut font = self.slot_font(0);
        let mut y = t;
        let mut bottom = 0;
        let mut hidden = false;
        let mut pos = 0;
        while pos < n {
            // Measure the line: find where it breaks.
            let mut mfont = font.clone();
            let (mut width, mut ink, mut prev) = (0, 0, SPACE);
            // The last word break: (position, width before it, ink bottom).
            let mut brk = (pos, 0, 0);
            let mut overflow = None;
            let mut esc = false;
            let mut i = pos;
            while i < n {
                let c = text[i];
                if c == LF {
                    i += 1;
                    continue;
                }
                if c == CR {
                    break;
                }
                if esc {
                    esc = false;
                    if is(c, b'D') {
                        skip_to_escape(text, &mut i);
                        prev = c;
                        i += 1;
                        continue;
                    }
                    if is(c, b'F') {
                        i += 1;
                        let k = slot_number(text, &mut i);
                        if let Some(f) = self.slot_font(k) {
                            mfont = Some(f);
                        }
                        prev = c;
                        i += 1;
                        continue;
                    }
                    // Anything else (including `H`, which only the drawing
                    // pass understands) is measured as an ordinary unit.
                } else if c == ESCAPE {
                    esc = true;
                    prev = c;
                    i += 1;
                    continue;
                }
                if c == SPACE && prev != SPACE {
                    brk = (i, width, ink);
                }
                prev = c;
                if let Some(g) = mfont.as_ref().and_then(|f| Some((f.glyph(glyph_code(c))?, f.line_height as i32))) {
                    let (g, height) = g;
                    width += g.advance();
                    ink = ink.max(g.c as i32 + height);
                    if c != SPACE && width > r - l {
                        overflow = Some(g.advance());
                        break;
                    }
                }
                i += 1;
            }
            let (end, next, line_w, line_ink) = match overflow {
                None => (i, if i < n { i + 1 } else { i }, width, ink),
                Some(adv) if brk.1 == 0 || !self.multiline => {
                    let w = width - adv;
                    if w == 0 {
                        // Not even one character fits.
                        return y - t;
                    }
                    (i, i, w, ink)
                }
                Some(_) => (brk.0, i, brk.1, brk.2),
            };
            bottom = y + line_ink;
            if b < bottom {
                break;
            }

            // Draw it.
            let mut x = match self.align {
                0 => l,
                2 => r - line_w,
                _ => (r - line_w - l) / 2 + l,
            };
            let mut line_h = 0;
            let mut esc = false;
            let mut in_run = false;
            let mut j = pos;
            while j < end {
                let c = text[j];
                let mut glyph = None;
                if c == LF {
                } else if esc {
                    esc = false;
                    if is(c, b'D') {
                        skip_to_escape(text, &mut j);
                        if in_run {
                            in_run = false;
                        } else {
                            let start = j + 1;
                            let mut k = start;
                            while k < n && !(text[k] == ESCAPE && text.get(k + 1).is_some_and(|&d| is(d, b'D'))) {
                                k += 1;
                            }
                            text[start.min(k)..k].reverse();
                            in_run = true;
                        }
                    } else if is(c, b'F') {
                        let k = slot_number(text, &mut j);
                        if let Some(f) = self.slot_font(k) {
                            font = Some(f);
                        }
                    } else if is(c, b'H') {
                        hidden = text.get(j + 1) != Some(&(b'0' as u16));
                        skip_to_escape(text, &mut j);
                    } else {
                        glyph = Some(c);
                    }
                } else if c == ESCAPE {
                    esc = true;
                } else {
                    glyph = Some(c);
                }
                if let (Some(c), Some(f)) = (glyph, font.as_ref()) {
                    let height = f.line_height as i32;
                    line_h = line_h.max(height);
                    if let Some(g) = f.glyph(glyph_code(c)) {
                        if let Some(px) = target.as_deref_mut().filter(|_| !hidden) {
                            blit(px, g, x + g.a as i32, y + height + g.c as i32 - g.height as i32);
                        }
                        x += g.advance();
                    }
                }
                j += 1;
            }
            // The next line starts after the break's spaces and line ends.
            while j < next && matches!(text[j], SPACE | CR | LF) {
                j += 1;
            }
            pos = j;
            y += line_h;
            if !self.multiline {
                break;
            }
        }
        bottom - t
    }
}

impl World {
    /// UniTextOut 0x927C: draw `text` into raw sprite `sprite` within the
    /// sprite-local rectangle (all zero = the whole sprite), creating the
    /// sprite if needed; sprite 0 only measures. Returns the height used.
    pub(crate) fn uni_text_out(&mut self, sprite: u16, text: &[u16], rect: (i32, i32, i32, i32)) -> i32 {
        let (mut l, mut t, mut r, mut b) = rect;
        let mut index = None;
        if sprite != 0 {
            index = self.stage.find(sprite);
            if index.is_none() {
                let h = self.uni_text_out(0, text, rect);
                b = t + h;
                if h != 0 {
                    self.stage.create(sprite, 0, r - l, h, 0);
                    index = self.stage.find(sprite);
                    if l != 0 || t != 0 {
                        self.stage.move_sprite(sprite, l, t, 0, 0);
                        (l, t, r, b) = (0, 0, r - l, b - t);
                    }
                }
            }
            if index.is_some_and(|i| self.stage.sprites[i].pixels.rle) {
                return 0;
            }
        }
        let mut text = text.to_vec();
        let Some(i) = index else {
            // Measuring: unbounded height, starting at 0.
            let rect = if (l, t, r, b) == (0, 0, 0, 0) { (0, 0, 0, 0) } else { (l, 0, r, UNBOUNDED) };
            return self.text.layout(&mut text, rect, None);
        };
        let px = &mut self.stage.sprites[i].pixels;
        let rect = if (l, t, r, b) == (0, 0, 0, 0) {
            (0, 0, px.width, px.height)
        } else {
            let rect = (l.max(0), t.max(0), r.min(px.width), b.min(px.height));
            if rect.2 <= rect.0 || rect.3 <= rect.1 {
                return 0;
            }
            rect
        };
        self.text.layout(&mut text, rect, Some(px))
    }

    /// UniSetFont 0x927D.
    pub(crate) fn uni_set_font(&mut self, id: u16) -> i32 {
        let libraries = &self.libraries;
        self.text.set_font(id, || Font::parse(libraries.bytes(Tag::UFI1, id)?).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font whose glyphs are solid blocks: 'A'..='Z' 4×6 (colour 7) with
    /// one pixel of spacing, space 3 wide, line height 8, baseline c = 1.
    fn font() -> Font {
        let mut v = b"AMIF1.0\0".to_vec();
        let codes: Vec<u16> = (b'A'..=b'Z').map(u16::from).chain([SPACE]).collect();
        v.extend((codes.len() as u16).to_le_bytes());
        v.extend([8, (-3i8) as u8, 0xFF]);
        for c in codes {
            let (w, h, b): (u8, u8, i8) = if c == SPACE { (0, 0, 3) } else { (4, 6, 1) };
            let mut data = Vec::new();
            if w > 0 {
                data.extend([2, 0, 7]);
                data.extend(((h as u16 - 1) * 2).to_le_bytes());
                for _ in 1..h {
                    data.extend(2u16.to_le_bytes());
                }
                for _ in 0..h {
                    data.extend([0x81, 0]);
                }
            }
            v.extend(c.to_le_bytes());
            v.extend([w, h, 0, b as u8, 1, 0]);
            v.extend((data.len() as u32).to_le_bytes());
            v.extend(data);
        }
        Font::parse(&v).unwrap()
    }

    fn text() -> Text {
        let mut t = Text::default();
        assert_eq!(t.set_font(1, || Some(font())), 1);
        t
    }

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn measures_lines_and_wraps_at_spaces() {
        let t = text();
        // One line: ink bottom = line height 8 + c 1.
        assert_eq!(t.layout(&mut units("AB CD"), (0, 0, 100, UNBOUNDED), None), 9);
        // "AB CD" is 23 wide; at 15 it wraps after "AB": two lines.
        assert_eq!(t.layout(&mut units("AB CD"), (0, 0, 15, UNBOUNDED), None), 8 + 9);
        // A carriage return breaks; a line feed is ignored.
        assert_eq!(t.layout(&mut units("AB\r\nCD"), (0, 0, 100, UNBOUNDED), None), 17);
        // Too narrow for a single character: nothing laid out.
        assert_eq!(t.layout(&mut units("AB"), (0, 0, 3, UNBOUNDED), None), 0);
    }

    #[test]
    fn single_line_mode_cuts_off() {
        let mut t = text();
        t.multiline = false;
        assert_eq!(t.layout(&mut units("AB CD EF"), (0, 0, 15, UNBOUNDED), None), 9);
    }

    #[test]
    fn draws_aligned_glyphs_into_the_sprite() {
        let mut t = text();
        t.align = 1;
        let mut px = Pixels::filled(20, 10, 0, 0);
        // "AB" is 10 wide (two 4-pixel glyphs + 1 spacing each): centred
        // in 20 starts at x = 5; glyph tops at 0 + 8 + 1 − 6 = 3.
        assert_eq!(t.layout(&mut units("AB"), (0, 0, 20, 10), Some(&mut px)), 9);
        let row = |y: usize| px.data[y * 20..y * 20 + 20].to_vec();
        assert_eq!(row(2), vec![0; 20]);
        let mut expect = vec![0; 20];
        expect[5..9].fill(7);
        expect[10..14].fill(7);
        for y in 3..9 {
            assert_eq!(row(y), expect, "row {y}");
        }
        assert_eq!(row(9), vec![0; 20]);
    }

    #[test]
    fn hidden_text_takes_space_but_is_not_drawn() {
        let t = text();
        let mut px = Pixels::filled(30, 10, 0, 0);
        t.layout(&mut units("\\H1\\A\\H0\\B"), (0, 0, 30, 10), Some(&mut px));
        let drawn: Vec<usize> = (0..30).filter(|&x| px.data[5 * 30 + x] == 7).collect();
        assert_eq!(drawn, (5..9).collect::<Vec<_>>());
    }

    #[test]
    fn maps_windows_1252_punctuation_to_font_codes() {
        assert_eq!(glyph_code(0x2019), 0x92);
        assert_eq!(glyph_code(0x2026), 0x85);
        assert_eq!(glyph_code(b'a' as u16), b'a' as u16);
    }
}
