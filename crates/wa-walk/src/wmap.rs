//! The `WMAP` resource: a grid of walkable areas, the depth table that
//! gives scale and drawing layer by screen y, and portals between areas.
//! Parser after FreeWalk.dll 0x100013F0.

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Portal {
    pub a: (i32, i32),
    pub b: (i32, i32),
    /// Pose entering at A and after leaving at B, going A→B.
    pub pose_ab: (i32, i32),
    /// Pose entering at B and after leaving at A, going B→A.
    pub pose_ba: (i32, i32),
    pub anim_pos_ab: (i32, i32),
    pub anim_pos_ba: (i32, i32),
    pub anim_ab: i32,
    pub anim_ba: i32,
    /// Areas of the two end points, computed at load.
    pub area_a: i8,
    pub area_b: i8,
}

impl Portal {
    pub fn allows_ab(&self) -> bool {
        self.anim_ab != 0 || self.anim_ba == 0
    }

    pub fn allows_ba(&self) -> bool {
        !(self.anim_ba == 0 && self.anim_ab != 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkMap {
    pub version: i32,
    pub portals: Vec<Portal>,
    /// Skipped by the engine; always [90, 15, 10, 5].
    pub header: [i32; 4],
    pub cell: i32,
    /// (y, zlayer, scale) rows, y strictly descending; `depth[0].0` is the baseline.
    pub depth: Vec<(i32, i32, i32)>,
    pub width: usize,
    pub height: usize,
    /// Area ids per cell, row 0 at the bottom; 0 = blocked. Old-format
    /// (version 10000) bit masks are already converted.
    pub cells: Vec<u8>,
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn i32(&mut self) -> Result<i32> {
        let b = self.data.get(self.at..self.at + 4).ok_or(Error::Truncated)?;
        self.at += 4;
        Ok(i32::from_le_bytes(b.try_into().unwrap()))
    }
    fn u8(&mut self) -> Result<u8> {
        let b = *self.data.get(self.at).ok_or(Error::Truncated)?;
        self.at += 1;
        Ok(b)
    }
}

impl WalkMap {
    pub fn parse(data: &[u8]) -> Result<WalkMap> {
        let mut r = Reader { data, at: 0 };
        let first = r.i32()?;
        let (version, mut header, mut raw_portals) = (first, [0; 4], Vec::new());
        let header_start = if first >= 10000 {
            let n = r.i32()?;
            if !(0..=1000).contains(&n) {
                return Err(Error::Malformed("portal count"));
            }
            for _ in 0..n {
                let mut p = [0i32; 14];
                for v in &mut p {
                    *v = r.i32()?;
                }
                raw_portals.push(p);
            }
            0
        } else {
            // Legacy layout without portals (not used by the game data):
            // the first word is already header[0].
            header[0] = first;
            1
        };
        for h in header.iter_mut().skip(header_start) {
            *h = r.i32()?;
        }
        let cell = r.i32()?;
        let n_depth = r.i32()?;
        if cell <= 0 || !(1..=32).contains(&n_depth) {
            return Err(Error::Malformed("cell size or depth table"));
        }
        let mut depth = Vec::new();
        for _ in 0..n_depth {
            depth.push((r.i32()?, r.i32()?, r.i32()?));
        }
        for _ in 0..0x90 {
            r.i32()?;
        }
        let width = r.i32()?;
        let height = r.i32()?;
        if !(1..=4096).contains(&width) || !(0..=4096).contains(&height) {
            return Err(Error::Malformed("grid size"));
        }
        let (width, height) = (width as usize, height as usize);
        let mut cells = Vec::with_capacity(width * height);
        for _ in 0..height {
            let mut row = Vec::with_capacity(width);
            while row.len() < width {
                let value = r.u8()?;
                let count = r.u8()? as usize;
                row.extend(std::iter::repeat_n(value, count));
            }
            row.truncate(width);
            cells.extend(row);
        }
        if r.at != data.len() {
            return Err(Error::Malformed("trailing data"));
        }

        let mut map = WalkMap { version, portals: Vec::new(), header, cell, depth, width, height, cells };
        if version <= 10000 {
            map.convert_old_cells();
        }
        map.portals = raw_portals
            .iter()
            .map(|p| Portal {
                a: (p[0], p[1]),
                b: (p[2], p[3]),
                pose_ab: (p[4], p[5]),
                pose_ba: (p[6], p[7]),
                anim_pos_ab: (p[8], p[9]),
                anim_pos_ba: (p[10], p[11]),
                anim_ab: p[12],
                anim_ba: p[13],
                area_a: map.area_char(p[0] as f32, p[1] as f32),
                area_b: map.area_char(p[2] as f32, p[3] as f32),
            })
            .collect();
        Ok(map)
    }

    /// The walker's state before any FWSetMap (FreeWalk constructor): no
    /// grid (everything walkable, area 0), cell 10, depth rows y 480/200
    /// with z-layer 10/100 and scale 100/100.
    pub fn empty() -> WalkMap {
        WalkMap {
            version: 10001,
            portals: Vec::new(),
            header: [90, 15, 10, 5],
            cell: 10,
            depth: vec![(480, 10, 100), (200, 100, 100)],
            width: 0,
            height: 0,
            cells: Vec::new(),
        }
    }

    pub fn has_grid(&self) -> bool {
        self.width > 0
    }

    /// The pathfinder's area test on a grid cell (FreeWalk 0x10004F90).
    pub fn area_cell(&self, gx: i32, gy: i32) -> i8 {
        if !self.has_grid() {
            return 0;
        }
        if gx < 0 || gx as usize >= self.width || gy < 0 || self.baseline() - self.cell * gy < 0 {
            return 0;
        }
        if !self.row_valid(gy) {
            return -1;
        }
        match self.value(gx, gy) {
            0 => -1,
            v => v as i8,
        }
    }

    /// Version 10000 maps store bit masks where a set bit means "not in
    /// this area". Convert to area ids like the engine does.
    fn convert_old_cells(&mut self) {
        let rows = ((self.baseline() - self.horizon() - 1) / self.cell - 1).max(0) as usize;
        let mut mask = 0u8;
        for row in self.cells.chunks(self.width).take(rows) {
            for &c in row {
                mask |= c;
            }
        }
        if mask == 0 {
            mask = 1;
        }
        for c in &mut self.cells {
            let x = *c ^ mask;
            *c = if x == 0 { 0 } else { 1 + x.trailing_zeros() as u8 };
        }
    }

    /// The bottom line of the walkable region (y[0], usually 480).
    pub fn baseline(&self) -> i32 {
        self.depth[0].0
    }

    /// The horizon: rows at or above this y are not walkable.
    pub fn horizon(&self) -> i32 {
        self.depth.last().unwrap().0
    }

    /// Grid cell of a pixel (may be out of range).
    pub fn cell_of(&self, x: f32, y: f32) -> (i32, i32) {
        ((x / self.cell as f32).floor() as i32, ((self.baseline() as f32 - y) / self.cell as f32).floor() as i32)
    }

    /// Whether row `gy` is below the horizon.
    pub fn row_valid(&self, gy: i32) -> bool {
        self.baseline() - self.cell * gy > self.horizon()
    }

    /// The raw cell value; rows beyond the grid read as blocked (the
    /// original reads past its buffer for six maps).
    fn value(&self, gx: i32, gy: i32) -> u8 {
        if gx < 0 || gy < 0 || gx as usize >= self.width || gy as usize >= self.height {
            0
        } else {
            self.cells[gy as usize * self.width + gx as usize]
        }
    }

    /// FWGetArea: 0 = off the grid or above the horizon, −1 = blocked,
    /// otherwise the area id.
    pub fn area(&self, x: i32, y: i32) -> i32 {
        if !self.has_grid() {
            return 0;
        }
        let (gx, gy) = self.cell_of(x as f32, y as f32);
        if gx < 0 || gx as usize >= self.width || gy < 0 || !self.row_valid(gy) {
            return 0;
        }
        match self.value(gx, gy) {
            0 => -1,
            v => v as i32,
        }
    }

    /// The pathfinder's area test (FreeWalk 0x10004F90).
    pub fn area_char(&self, x: f32, y: f32) -> i8 {
        let (gx, gy) = self.cell_of(x, y);
        self.area_cell(gx, gy)
    }

    /// 1 = walkable, 0 = blocked (or above the horizon but on screen),
    /// −1 = off the map (FreeWalk 0x10002830).
    pub fn walkable(&self, gx: i32, gy: i32) -> i32 {
        if !self.has_grid() {
            return 1;
        }
        if gx < 0 || gx as usize >= self.width || gy < 0 || self.baseline() - self.cell * gy < 0 {
            return -1;
        }
        if !self.row_valid(gy) {
            return 0;
        }
        (self.value(gx, gy) != 0) as i32
    }

    fn interpolate(&self, y: i32, pick: impl Fn(&(i32, i32, i32)) -> i32, default: i32) -> i32 {
        let d = &self.depth;
        if y > d[0].0 {
            return pick(&d[0]);
        }
        if y < d[d.len() - 1].0 {
            return pick(&d[d.len() - 1]);
        }
        for i in 0..d.len() {
            if d[i].0 <= y {
                if d[i].0 == y || i == 0 {
                    return pick(&d[i]);
                }
                let (y0, y1) = (d[i - 1].0, d[i].0);
                return (pick(&d[i - 1]) * (y - y1) + pick(&d[i]) * (y0 - y)) / (y0 - y1);
            }
        }
        default
    }

    /// FWGetScale: percentage at screen y.
    pub fn scale_at(&self, y: i32) -> i32 {
        self.interpolate(y, |r| r.2, 100)
    }

    /// FWGetZLayer: drawing layer at screen y (smaller = in front).
    pub fn zlayer_at(&self, y: i32) -> i32 {
        self.interpolate(y, |r| r.1, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(version: i32, cells: &[&[u8]], width: i32) -> Vec<u8> {
        let mut v = Vec::new();
        let mut w = |x: i32| v.extend(x.to_le_bytes());
        w(version);
        w(1);
        // One portal from (5,475) to (35,475), no animations.
        for x in [5, 475, 35, 475, 2, 2, 6, 6, 0, 0, 0, 0, 0, 0] {
            w(x);
        }
        for x in [90, 15, 10, 5] {
            w(x);
        }
        w(10); // cell
        w(2); // depth rows
        for x in [480, 520, 100, 440, 480, 50] {
            w(x);
        }
        for _ in 0..0x90 {
            w(0);
        }
        w(width);
        w(cells.len() as i32);
        for row in cells {
            for &c in *row {
                v.push(c);
                v.push(1);
            }
        }
        v
    }

    #[test]
    fn parses_grid_areas_and_depth() {
        // Bottom row: area 1, blocked, area 2, area 2. Second row free.
        let m = WalkMap::parse(&build(10001, &[&[1, 0, 2, 2], &[1, 1, 1, 1]], 4)).unwrap();
        assert_eq!((m.width, m.height, m.cell), (4, 2, 10));
        assert_eq!(m.area(5, 475), 1);
        assert_eq!(m.area(15, 475), -1);
        assert_eq!(m.area(25, 475), 2);
        assert_eq!(m.area(5, 465), 1);
        assert_eq!(m.area(5, 400), 0, "above the horizon");
        assert_eq!(m.walkable(1, 0), 0);
        assert_eq!(m.walkable(-1, 0), -1);
        assert_eq!(m.portals[0].area_a, 1);
        assert_eq!(m.portals[0].area_b, 2);
        assert!(m.portals[0].allows_ab() && m.portals[0].allows_ba());
        // Depth: 480 → scale 100, 440 → 50, 460 → 75; z 520 → 480.
        assert_eq!((m.scale_at(480), m.scale_at(440), m.scale_at(460)), (100, 50, 75));
        assert_eq!(m.zlayer_at(460), 500);
        assert_eq!(m.scale_at(600), 100);
        assert_eq!(m.scale_at(0), 50);
    }

    #[test]
    fn converts_version_10000_masks() {
        // Old format: 63 = blocked, 62 → area 1, 61 → area 2 (mask 63).
        let m = WalkMap::parse(&build(10000, &[&[62, 61, 63, 62], &[63, 63, 63, 63]], 4)).unwrap();
        assert_eq!(&m.cells[..4], &[1, 2, 0, 1]);
    }

    #[test]
    fn rejects_trailing_data() {
        let mut b = build(10001, &[&[1, 1]], 2);
        b.push(0);
        assert_eq!(WalkMap::parse(&b), Err(Error::Malformed("trailing data")));
    }
}
