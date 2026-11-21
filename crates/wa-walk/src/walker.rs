//! The FreeWalk walker: plans a walk on the page's walk map and plays it
//! one animation node per tick. A state machine that returns
//! [`Command`]s for the engine to execute (FreeWalk sent them as bus
//! messages). Follows `docs/walking.md`; FreeWalk.dll addresses in comments.

use std::collections::VecDeque;

use crate::WalkMap;

/// Something the walker asks the engine to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// StartAnimation(anim, x, y, z).
    Start { anim: u16, x: i32, y: i32, z: i32 },
    /// MoveAnimation(anim, dx, dy, dz): relative.
    Move { anim: u16, dx: i32, dy: i32, dz: i32 },
    /// ScaleAnimation(anim, scale %, pivotX, pivotY).
    Scale { anim: u16, scale: i32, px: i32, py: i32 },
    Stop { anim: u16 },
    /// Event FWDone 0x12.
    Done { x: i32, y: i32, ax: i32, ay: i32, pose: i32, scale: i32, z: i32 },
    /// Event FWSkipCustom 0x13.
    SkipCustom { anim: u16 },
    /// Event FWAreaChanged 0x14.
    AreaChanged { area: i32 },
}

/// Code of a portal-animation node.
const PORTAL: i32 = -999;

/// The 68 animation codes FWSetAnim accepts (.data 0x10007020).
const CODES: [i32; 68] = [
    2, 4, 6, 8, // stand
    9, -9, 11, -11, 13, -13, 15, -15, 10, -10, 12, -12, 14, -14, 16, -16, // walk
    0x92, -0x92, 0x98, -0x98, 0xA2, -0xA2, 0xB2, -0xB2, 0xB4, -0xB4, 0xC4, -0xC4, 0xD4, -0xD4, 0xD6, -0xD6, 0xE6,
    -0xE6, 0xF6, -0xF6, 0xF8, -0xF8, 0x108, -0x108, // walk → stand
    0x29, 0x2B, 0x2A, 0x4B, 0x4D, 0x4C, 0x6D, 0x6F, 0x6E, 0x89, 0x8F, 0x810, // stand → walk
    0x24, 0x26, 0x28, 0x42, 0x46, 0x48, 0x62, 0x64, 0x68, 0x82, 0x84, 0x86, // stand → stand
];

fn code_index(code: i32) -> Option<usize> {
    CODES.iter().position(|&c| c == code)
}

/// Map into the walk directions 9..16 / stand poses 1..8.
fn wrap_w(x: i32) -> i32 {
    (x - 9).rem_euclid(8) + 9
}
fn wrap_s(x: i32) -> i32 {
    (x - 1).rem_euclid(8) + 1
}
fn is_walk(x: i32) -> bool {
    (9..=16).contains(&x)
}

#[derive(Debug, Clone, Copy, Default)]
struct AnimSlot {
    anim: u16,
    off: (i32, i32),
    count: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Node {
    anim_x: i32,
    anim_y: i32,
    x: i32,
    y: i32,
    code: i32,
    anim: u16,
    step: i32,
}

type P = (f64, f64);

pub struct Walker {
    pub map: WalkMap,
    pub pos: (i32, i32),
    pub anim_pos: (i32, i32),
    pub area: i32,
    pub pose: i32,
    cur_anim: u16,
    /// Portal animation being waited for (released by its AnimationEnd).
    waiting: u16,
    pub suspended: bool,
    pub walking: bool,
    area_pending: bool,
    path: VecDeque<Node>,
    slots: [AnimSlot; 68],
    step_size: (i32, i32, i32),
    max_slide: (i32, i32),
    prev: (i32, i32, i32),
    off_map_ok: bool,
    smooth_flag: bool,
}

impl Default for Walker {
    fn default() -> Self {
        Walker {
            map: WalkMap::empty(),
            pos: (0, 0),
            anim_pos: (0, 0),
            area: 0,
            pose: 4,
            cur_anim: 0,
            waiting: 0,
            suspended: false,
            walking: false,
            area_pending: false,
            path: VecDeque::new(),
            slots: [AnimSlot::default(); 68],
            step_size: (90, 15, 52),
            max_slide: (10, 5),
            prev: (0, 0, 0),
            off_map_ok: false,
            smooth_flag: true,
        }
    }
}

impl Walker {
    // ---- simple functions -------------------------------------------------

    /// FWSetMap: keeps position, path and animations.
    pub fn set_map(&mut self, map: WalkMap) {
        self.map = map;
    }

    /// FWSetAnim(code, anim, offX, offY, count); unknown codes are ignored.
    pub fn set_anim(&mut self, code: i32, anim: u16, off_x: i32, off_y: i32, count: i32) {
        if let Some(i) = code_index(code) {
            self.slots[i] = AnimSlot { anim, off: (off_x, off_y), count };
        }
    }

    pub fn set_step_size(&mut self, h: i32, v: i32, d: i32) {
        self.step_size = (h, v, d);
    }

    /// FWSetMaxSlide: stored but never used by the original.
    pub fn set_max_slide(&mut self, a: i32, b: i32) {
        self.max_slide = (a, b);
    }

    /// FWSetStartPoint: position and area, no event.
    pub fn set_start_point(&mut self, x: i32, y: i32) {
        self.pos = (x, y);
        self.area = self.map.area(x, y);
    }

    pub fn scale_at(&self, y: i32) -> i32 {
        self.map.scale_at(y)
    }

    pub fn zlayer_at(&self, y: i32) -> i32 {
        self.map.zlayer_at(y)
    }

    // ---- geometry ---------------------------------------------------------

    fn cell(&self) -> f64 {
        self.map.cell as f64
    }

    fn grid(&self, (x, y): (i32, i32)) -> P {
        (x as f64 / self.cell(), (self.map.baseline() as f64 - y as f64) / self.cell())
    }

    fn pixel(&self, (gx, gy): P) -> (i32, i32) {
        ((self.cell() * gx + 0.5).floor() as i32, (self.map.baseline() as f64 - self.cell() * gy + 0.5).floor() as i32)
    }

    fn area_of(&self, (gx, gy): P) -> i8 {
        self.map.area_cell(gx.trunc() as i32, gy.trunc() as i32)
    }

    fn walkable(&self, (gx, gy): P) -> i32 {
        self.map.walkable(gx.floor() as i32, gy.floor() as i32)
    }

    fn line_of_sight(&self, a: P, b: P) -> bool {
        let (fx, fy) = (b.0.floor() - a.0.floor(), b.1.floor() - a.1.floor());
        let n = fx.abs().max(fy.abs());
        if n < 1.0 {
            return true;
        }
        let (sx, sy) = (fx / n, fy / n);
        (0..n as i64).all(|i| self.walkable((a.0 + i as f64 * sx, a.1 + i as f64 * sy)) != 0)
    }

    /// FUN_100033E0: can p1 reach p2 with one or two straight/45° legs?
    /// 0 = no, 1 = yes (t = p2), 2 = yes via corner t.
    fn elbow(&self, p1: P, p2: P) -> (i32, P) {
        let (x1, y1) = p1;
        let (x2, y2) = p2;
        let d = (x2 - x1).abs();
        let mut ty = if y2 < y1 { (y1 - d).max(y2) } else { (y1 + d).min(y2) };
        if self.line_of_sight(p1, (x2, ty)) {
            if ty == y2 {
                return (1, (x2, y2));
            }
        } else if self.line_of_sight(p1, (x2, y1)) {
            ty = y1;
        } else {
            return (0, p2);
        }
        let d = (y2 - y1).abs();
        let mut tx = if x2 < x1 { (x2 + d).min(x1) } else { (x2 - d).max(x1) };
        if self.line_of_sight(p2, (tx, y1)) {
            if tx == x1 {
                return (1, p2);
            }
        } else if self.line_of_sight(p2, (x2, y1)) {
            tx = x2;
        } else {
            return (0, p2);
        }
        let u = (x2 - x1, ty - y1);
        let v = (tx - x2, y1 - y2);
        let w = (x1 - x2, y1 - y2);
        let dot = |a: P, b: P| a.0 * b.0 + a.1 * b.1;
        let (a, b) = (dot(u, u), dot(v, u));
        let det = dot(v, v) * a - b * b;
        if det == 0.0 {
            return (1, p2);
        }
        let k = (dot(w, v) * a - dot(w, u) * b) / det;
        (2, (x2 + k * v.0, y2 + k * v.1))
    }

    // ---- node emission ----------------------------------------------------

    fn node(&self, (x, y): (i32, i32), code: i32, step: i32) -> Node {
        let slot = code_index(code).map(|i| self.slots[i]).unwrap_or_default();
        Node {
            anim_x: x - slot.off.0,
            anim_y: y - slot.off.1,
            x,
            y,
            code,
            anim: if slot.count != 0 { slot.anim } else { 0 },
            step,
        }
    }

    /// FUN_100029B0: the transition `from → to` as count nodes in place.
    fn emit(&self, out: &mut Vec<Node>, pos: (i32, i32), from: i32, to: i32) {
        if from == to {
            return;
        }
        let mult = if to >= 16 { 256 } else { 16 };
        let code = from.signum() * (from.abs() * mult + to);
        let count = code_index(code).map_or(0, |i| self.slots[i].count);
        for step in 1..=count.max(1) {
            out.push(self.node(pos, code, step));
        }
    }

    /// FUN_10004530. Returns whether anything was emitted.
    fn turn_in_place(&mut self, out: &mut Vec<Node>, pos: (i32, i32), from: i32, to: i32) -> bool {
        if to == 0 || from == to {
            return false;
        }
        let mut s = if from < 0 { -1 } else { 1 };
        let mut from = from.abs();
        if from > 16 || !(0..=16).contains(&to) {
            return false;
        }
        if from == 0 {
            from = self.pose;
            if from == to {
                return false;
            }
        }
        self.pose = to;
        if from % 2 == 0 {
            if is_walk(from) {
                self.emit(out, pos, from * s, wrap_s(from));
                from = wrap_s(from);
                s = 1;
            }
        } else {
            let near = (1..=4).any(|d| to == wrap_w(from + d) || to == wrap_s(from + d));
            let k = if near { from + 1 } else { from - 1 };
            self.emit(out, pos, from * s, wrap_s(k));
            from = wrap_s(k);
            s = 1;
        }
        if from != to {
            if to % 2 == 1 && to != wrap_w(from + 1) && to != wrap_w(from - 1) {
                let m = if to == wrap_w(from + 3) { from + 2 } else { from - 2 };
                self.emit(out, pos, from * s, wrap_s(m));
                self.emit(out, pos, wrap_s(m), to);
                return true;
            }
            if to > 8 && to % 2 == 0 {
                self.emit(out, pos, from * s, wrap_s(to));
                self.emit(out, pos, wrap_s(to), wrap_w(to));
                return true;
            }
            self.emit(out, pos, from * s, to);
        }
        true
    }

    // ---- planning ---------------------------------------------------------

    /// FWWalkTo from the current position. Returns false (after an FWDone)
    /// if there is nothing to do.
    pub fn walk_to(&mut self, tx: i32, ty: i32, beg: i32, end: i32, out: &mut Vec<Command>) -> bool {
        let (sx, sy) = self.pos;
        self.plan(sx, sy, tx, ty, beg, end, out)
    }

    #[allow(clippy::too_many_arguments)]
    fn plan(&mut self, sx: i32, sy: i32, tx: i32, ty: i32, beg: i32, end: i32, out: &mut Vec<Command>) -> bool {
        self.path.clear();
        self.smooth_flag = true;
        let cell = self.map.cell;
        let mut nodes = Vec::new();
        if (sx - tx).abs() < cell && (sy - ty).abs() < cell {
            self.turn_in_place(&mut nodes, (sx, sy), beg, end);
        } else {
            let g1 = self.grid((sx, sy));
            let g2 = self.grid((tx, ty));
            if self.area_of(g1) == self.area_of(g2) {
                nodes = self.segment(g1, g2, beg, end);
            } else {
                let (chain, adj) = self.cross_area(g1, g2);
                if (adj.0 - g1.0).trunc().abs() < 1.0 && (adj.1 - g1.1).trunc().abs() < 1.0 {
                    self.turn_in_place(&mut nodes, (sx, sy), beg, end);
                } else {
                    nodes = self.through_portals(g1, adj, chain, beg, end);
                }
            }
        }
        if nodes.is_empty() {
            self.walking = false;
            out.push(Command::Done {
                x: sx,
                y: sy,
                ax: 0,
                ay: 0,
                pose: self.pose,
                scale: self.scale_at(sy),
                z: self.zlayer_at(sy),
            });
            return false;
        }
        self.path = nodes.into();
        true
    }

    /// Walk via a portal chain (stopping at the first animation-less one),
    /// then to `adj`.
    fn through_portals(&mut self, g1: P, adj: P, chain: Vec<(usize, u8)>, beg: i32, end: i32) -> Vec<Node> {
        let mut out = Vec::new();
        let mut cur = g1;
        let mut pose = beg;
        let mut fallback = 0;
        for (pi, dir) in chain {
            let p = self.map.portals[pi];
            if p.anim_ab == 0 && p.anim_ba == 0 {
                break;
            }
            let (entry, entry_pose, exit, exit_pose, anim_pos, anim) = if dir == 0 {
                (p.a, p.pose_ab.0, p.b, p.pose_ab.1, p.anim_pos_ab, p.anim_ab)
            } else {
                (p.b, p.pose_ba.0, p.a, p.pose_ba.1, p.anim_pos_ba, p.anim_ba)
            };
            let saved = self.pose;
            let seg = self.segment(cur, self.grid(entry), pose, entry_pose);
            self.pose = saved;
            if seg.is_empty() {
                let mut turn = Vec::new();
                if self.turn_in_place(&mut turn, entry, pose, entry_pose) {
                    out.extend(turn);
                } else {
                    out.push(self.node(entry, if pose != 0 { pose } else { saved }, 1));
                }
            } else {
                out.extend(seg);
            }
            let at = self.pixel(self.grid(entry));
            out.push(Node { anim_x: anim_pos.0, anim_y: anim_pos.1, x: at.0, y: at.1, code: PORTAL, anim: anim as u16, step: 1 });
            cur = self.grid(exit);
            pose = exit_pose;
            fallback = wrap_s((exit_pose + 1) & !1);
        }
        let seg = self.segment(cur, adj, pose, end);
        if seg.is_empty() {
            let at = self.pixel(cur);
            let to = if end != 0 { end } else { fallback };
            let mut turn = Vec::new();
            if self.turn_in_place(&mut turn, at, pose, to) {
                out.extend(turn);
            } else if to != 0 {
                let mut n = self.node(at, to, 1);
                n.anim = 0;
                out.push(n);
            }
        } else {
            out.extend(seg);
        }
        out
    }

    /// FUN_10004800: the portal chain to the target area and the adjusted
    /// target (sliding back towards the start if the target is blocked).
    fn cross_area(&mut self, g1: P, g2: P) -> (Vec<(usize, u8)>, P) {
        let c1 = self.area_of(g1);
        if self.walkable(g1) == 0 {
            return (Vec::new(), g2);
        }
        let floor = |p: P| (p.0.floor(), p.1.floor());
        if self.walkable(g2) != 0 {
            if self.area_of(g2) == c1 {
                return (Vec::new(), g2);
            }
            let mut visited = vec![false; self.map.portals.len()];
            if let Some(c) = self.search(self.pixel(floor(g1)), self.pixel(floor(g2)), &mut visited) {
                return (c.0, g2);
            }
        }
        let n = (g1.0 - g2.0).trunc().abs().max((g1.1 - g2.1).trunc().abs()) as i64;
        for k in 1..n {
            let f = k as f64 / n as f64;
            let p = (g2.0 + f * (g1.0 - g2.0), g2.1 + f * (g1.1 - g2.1));
            let cell = (p.0.trunc(), p.1.trunc());
            if self.walkable(cell) != 0 {
                let adj = (cell.0 + 0.5, cell.1 + 0.5);
                if self.area_of(cell) == c1 {
                    return (Vec::new(), adj);
                }
                let mut visited = vec![false; self.map.portals.len()];
                if let Some(c) = self.search(self.pixel(floor(g1)), self.pixel(p), &mut visited) {
                    return (c.0, adj);
                }
            }
        }
        (Vec::new(), g1)
    }

    /// FUN_10004C80: depth-first search over portals from pixel `p` to the
    /// area of pixel `q`. Returns (chain of (portal, direction), distance).
    fn search(&self, p: (i32, i32), q: (i32, i32), visited: &mut Vec<bool>) -> Option<(Vec<(usize, u8)>, f64)> {
        let c2 = self.map.area_char(p.0 as f32, p.1 as f32);
        let c3 = self.map.area_char(q.0 as f32, q.1 as f32);
        let dist = |a: (i32, i32), b: (i32, i32)| (((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt();
        let mut best: Option<(Vec<(usize, u8)>, f64)> = None;
        for i in 0..self.map.portals.len() {
            if visited[i] {
                continue;
            }
            let pt = self.map.portals[i];
            let dir = if c2 == pt.area_a && pt.allows_ab() {
                0
            } else if c2 == pt.area_b && pt.allows_ba() {
                1
            } else {
                continue;
            };
            let (entry, exit, exit_area) = if dir == 0 { (pt.a, pt.b, pt.area_b) } else { (pt.b, pt.a, pt.area_a) };
            visited[i] = true;
            let mut d = dist(p, entry) + dist(pt.a, pt.b);
            let mut chain = vec![(i, dir)];
            if exit_area == c3 {
                d += dist(q, exit);
            } else {
                match self.search(exit, q, visited) {
                    None => {
                        visited[i] = false;
                        continue;
                    }
                    Some((sub, sd)) => {
                        chain.extend(sub);
                        if pt.anim_ab == 0 && pt.anim_ba == 0 {
                            visited[i] = false;
                            return Some((chain, dist(p, q)));
                        }
                        d += sd;
                    }
                }
            }
            visited[i] = false;
            if best.as_ref().is_none_or(|b| d < b.1) {
                best = Some((chain, d));
            }
        }
        best
    }

    /// FUN_10004B20 → FUN_10003680: one same-area walk g1 → g2.
    fn segment(&mut self, g1: P, g2: P, beg: i32, end: i32) -> Vec<Node> {
        self.off_map_ok = self.area_of(g1) == 0 || self.area_of(g2) == 0;
        let (p1, p2) = (self.pixel(g1), self.pixel(g2));
        let mut out = Vec::new();
        let cell = self.map.cell;
        if (p1.0 - p2.0).abs() < cell && (p1.1 - p2.1).abs() < cell {
            self.turn_in_place(&mut out, p1, beg, end);
            return out;
        }
        let Some(points) = self.find_path(g1, g2) else { return out };
        self.steps(&points, beg, end, p1, p2)
    }

    /// Greedy best-first search plus smoothing; returns pixel waypoints
    /// from start to target.
    fn find_path(&mut self, g1: P, g2: P) -> Option<Vec<(i32, i32)>> {
        #[derive(Clone, Copy)]
        struct N {
            pos: P,
            parent: Option<usize>,
        }
        let key = |p: P| (p.0.floor() as i64, p.1.floor() as i64);
        let target = key(g2);
        let h = |p: P| ((p.0.floor() - g2.0.floor()).abs() + (p.1.floor() - g2.1.floor()).abs()) as i64;
        let mut nodes = vec![N { pos: g1, parent: None }];
        let mut open: Vec<usize> = vec![0];
        let mut seen = std::collections::HashSet::new();
        seen.insert(key(g1));
        let goal = loop {
            if open.is_empty() {
                return None;
            }
            let cur = open.remove(0);
            let pos = nodes[cur].pos;
            if key(pos) == target {
                break cur;
            }
            for (dx, dy) in [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
                let np = (pos.0 + dx, pos.1 + dy);
                let w = self.walkable(np);
                if !(w > 0 || (w == -1 && self.off_map_ok)) || !seen.insert(key(np)) {
                    continue;
                }
                nodes.push(N { pos: np, parent: Some(cur) });
                let id = nodes.len() - 1;
                let f = h(np);
                let at = open.iter().position(|&o| h(nodes[o].pos) >= f).unwrap_or(open.len());
                open.insert(at, id);
            }
            if nodes.len() > 200_000 {
                return None;
            }
        };

        // Smoothing from the target back to the start.
        let ancestors = |n: usize| {
            let mut v = Vec::new();
            let mut p = nodes[n].parent;
            while let Some(a) = p {
                v.push(a);
                p = nodes[a].parent;
            }
            v
        };
        let mut way = Vec::new();
        let mut n = goal;
        loop {
            way.push(self.pixel(nodes[n].pos));
            if nodes[n].parent.is_none() {
                break;
            }
            // FUN_10003150: the farthest ancestor reachable by an elbow.
            let incoming = self.smooth_flag;
            let mut res = incoming;
            let mut best: Option<(usize, P)> = None;
            for a in ancestors(n) {
                let (r, t) = self.elbow(nodes[n].pos, nodes[a].pos);
                if r != 0 {
                    let mut out = t;
                    res = r == 1;
                    if !incoming {
                        let (r2, t2) = self.elbow(nodes[a].pos, nodes[n].pos);
                        if r2 == 1 {
                            out = nodes[a].pos;
                            res = false;
                        } else if r2 != 0 {
                            out = t2;
                            res = true;
                        }
                    }
                    best = Some((a, out));
                } else {
                    let (r2, t2) = self.elbow(nodes[a].pos, nodes[n].pos);
                    if r2 != 0 {
                        let out = if r2 == 1 {
                            res = false;
                            nodes[a].pos
                        } else {
                            res = true;
                            t2
                        };
                        best = Some((a, out));
                    }
                }
            }
            self.smooth_flag = res;
            match best {
                Some((a, out)) => {
                    if out != nodes[a].pos {
                        way.push(self.pixel(out));
                    }
                    n = a;
                }
                None => n = nodes[n].parent.unwrap(),
            }
        }
        // Drop collinear points, reverse to start → target.
        let mut clean: Vec<(i32, i32)> = Vec::new();
        for p in way {
            while clean.len() >= 2 {
                let (a, b) = (clean[clean.len() - 2], clean[clean.len() - 1]);
                if (b.1 - a.1) * (p.0 - b.0) == (b.0 - a.0) * (p.1 - b.1) {
                    clean.pop();
                } else {
                    break;
                }
            }
            if clean.last() != Some(&p) {
                clean.push(p);
            }
        }
        clean.reverse();
        Some(clean)
    }

    fn direction(dx: f64, dy: f64) -> i32 {
        if dx.abs() < 0.01 {
            return if dy > 0.0 { 13 } else { 9 };
        }
        let r = (dy / dx).abs();
        if r < 0.4142 {
            if dx > 0.0 { 11 } else { 15 }
        } else if r >= 2.4142 {
            if dy > 0.0 { 13 } else { 9 }
        } else {
            match (dx > 0.0, dy > 0.0) {
                (true, false) => 10,
                (true, true) => 12,
                (false, true) => 14,
                (false, false) => 16,
            }
        }
    }

    /// FUN_10003DD0: walk nodes along pixel waypoints.
    fn steps(&mut self, way: &[(i32, i32)], beg: i32, end: i32, first: (i32, i32), last: (i32, i32)) -> Vec<Node> {
        let mut pts = way.to_vec();
        if let Some(p) = pts.first_mut() {
            *p = first;
        }
        if let Some(p) = pts.last_mut() {
            *p = last;
        }
        if (1..=16).contains(&beg) {
            self.pose = beg;
        }
        let mut out = Vec::new();
        let mut p = self.pose;
        let mut sign = -1;
        let mut last_ddx = 0.0;
        for w in pts.windows(2) {
            let (cur, nxt) = (w[0], w[1]);
            let (dx, dy) = ((nxt.0 - cur.0) as f64, (nxt.1 - cur.1) as f64);
            let d = Self::direction(dx, dy);
            if d != p {
                if is_walk(p) && (d == wrap_w(p + 1) || d == wrap_w(p - 1)) {
                    p = d;
                } else {
                    if is_walk(p) {
                        let k = if p % 2 == 0 { p } else if d == wrap_w(p + 2) { p + 1 } else { p - 1 };
                        self.emit(&mut out, cur, p * sign, wrap_s(k));
                        p = wrap_s(k);
                    }
                    if p % 2 == 0 && d != wrap_w(p + 1) && d != wrap_w(p - 1) {
                        let turn = if d == wrap_w(p + 2) || d == wrap_w(p + 3) {
                            Some(2)
                        } else if d == wrap_w(p - 2) || d == wrap_w(p - 3) {
                            Some(-2)
                        } else if d == wrap_w(p + 4) {
                            Some(4)
                        } else {
                            None
                        };
                        if let Some(t) = turn {
                            self.emit(&mut out, cur, p, wrap_s(p + t));
                            p = wrap_s(p + t);
                        }
                    }
                    if p % 2 == 0 {
                        self.emit(&mut out, cur, wrap_s(p), d);
                    }
                    sign = -1;
                    p = d;
                }
            }
            let (sc, sn) = (self.scale_at(cur.1) as f64, self.scale_at(nxt.1) as f64);
            let (h, v, dg) = (self.step_size.0 as f64, self.step_size.1 as f64, self.step_size.2 as f64);
            let step = match p {
                11 | 15 => h * sc * 0.01,
                9 | 13 => v * (sc + sn) * 0.005,
                _ => dg * (sc + sn) * 0.005,
            };
            let dist = (dx * dx + dy * dy).sqrt();
            let len = step.min(dist);
            if len <= 0.0 {
                continue;
            }
            let count = code_index(p).map_or(0, |i| self.slots[i].count).max(0);
            let n = ((dist / len + 0.5).floor() as i32) * count;
            if n <= 0 {
                continue;
            }
            let nf = n as f64;
            let c = 0.005 * (sn - sc);
            let k0 = (1.0 - c) * dy / nf;
            let k1 = c * dy / (nf * nf);
            for i in 1..=n {
                let fi = i as f64;
                let pos = (cur.0 + (fi * dx / nf).trunc() as i32, cur.1 + (fi * k0 + fi * fi * k1).trunc() as i32);
                let st = (i - 1) % count + 1;
                out.push(self.node(pos, p * sign, st));
                if st == count {
                    sign = -sign;
                }
            }
            last_ddx = dx / nf;
        }
        let auto = match p {
            1 | 9 => {
                if last_ddx < 0.0 {
                    8
                } else {
                    2
                }
            }
            2 | 10 => 2,
            3 | 4 | 11 | 12 => 4,
            5 | 13 => {
                if last_ddx < 0.0 {
                    6
                } else {
                    4
                }
            }
            6 | 7 | 14 | 15 => 6,
            _ => 8,
        };
        let final_pose = if end != 0 { end } else { auto };
        self.turn_in_place(&mut out, last, p * sign, final_pose);
        out
    }

    // ---- execution ----------------------------------------------------------

    /// xAnimationTick: play the next animated node (FUN_100020C0).
    pub fn tick(&mut self, out: &mut Vec<Command>) {
        if self.suspended {
            return;
        }
        if self.area_pending {
            self.area_pending = false;
            out.push(Command::AreaChanged { area: self.area });
        }
        if self.path.is_empty() && !self.walking {
            return;
        }
        loop {
            let Some(n) = self.advance(out) else { return };
            let z = self.zlayer_at(n.y);
            if n.anim == 0 {
                self.prev = (n.anim_x, n.anim_y, z);
                if self.path.is_empty() && !self.walking {
                    return;
                }
                continue;
            }
            if n.step == 1 {
                if n.code == PORTAL {
                    out.push(Command::Start { anim: n.anim, x: n.anim_x, y: n.anim_y, z: 0 });
                    self.waiting = n.anim;
                } else {
                    out.push(Command::Start { anim: n.anim, x: n.anim_x, y: n.anim_y, z });
                }
            } else {
                out.push(Command::Move { anim: n.anim, dx: n.anim_x - self.prev.0, dy: n.anim_y - self.prev.1, dz: z - self.prev.2 });
            }
            if n.code != PORTAL {
                let slot = code_index(n.code).map(|i| self.slots[i]).unwrap_or_default();
                out.push(Command::Scale { anim: n.anim, scale: self.scale_at(n.y), px: slot.off.0, py: slot.off.1 });
            }
            self.prev = (n.anim_x, n.anim_y, z);
            return;
        }
    }

    /// FUN_10001F90: take the next node, or finish the walk.
    fn advance(&mut self, out: &mut Vec<Command>) -> Option<Node> {
        if self.waiting != 0 {
            return None;
        }
        let Some(n) = self.path.pop_front() else {
            self.finish(out);
            return None;
        };
        self.pos = (n.x, n.y);
        self.anim_pos = (n.anim_x, n.anim_y);
        self.cur_anim = n.anim;
        let area = self.map.area(n.x, n.y);
        if area != self.area {
            self.area = area;
            self.area_pending = true;
        }
        self.pose = if n.code == PORTAL {
            n.anim as i32
        } else {
            let p = n.code.abs();
            if p > 0x800 {
                p & 0xFF
            } else if p > 16 {
                p & 0xF
            } else {
                p
            }
        };
        self.walking = true;
        Some(n)
    }

    /// FWStopWalk / end of walk (FUN_10001780).
    pub fn finish(&mut self, out: &mut Vec<Command>) {
        self.path.clear();
        if self.cur_anim != 0 {
            out.push(Command::Stop { anim: self.cur_anim });
        }
        if self.walking {
            self.walking = false;
            out.push(self.done_event(self.pos, self.anim_pos, self.pose));
        }
        self.cur_anim = 0;
        self.waiting = 0;
    }

    fn done_event(&self, pos: (i32, i32), anim_pos: (i32, i32), pose: i32) -> Command {
        Command::Done {
            x: pos.0,
            y: pos.1,
            ax: anim_pos.0,
            ay: anim_pos.1,
            pose,
            scale: self.scale_at(pos.1),
            z: self.zlayer_at(pos.1),
        }
    }

    /// xAnimationEnd: true if it released the portal animation being
    /// waited for (the caller then runs a tick, as FreeWalk does).
    pub fn animation_ended(&mut self, anim: u16) -> bool {
        if anim != 0 && anim == self.waiting {
            self.waiting = 0;
            return true;
        }
        false
    }

    /// FWSkipToEnd (FUN_100023F0).
    pub fn skip_to_end(&mut self, out: &mut Vec<Command>) {
        if self.waiting != 0 {
            out.push(Command::SkipCustom { anim: self.waiting });
        }
        for n in self.path.iter().filter(|n| n.code == PORTAL) {
            out.push(Command::SkipCustom { anim: n.anim });
        }
        if self.cur_anim != 0 {
            out.push(Command::Stop { anim: self.cur_anim });
        }
        match self.path.back().copied() {
            None => out.push(self.done_event(self.pos, self.anim_pos, self.pose)),
            Some(last) => {
                if last.code != PORTAL {
                    let p = last.code.abs();
                    self.pose = if p > 0x800 { p & 0xFF } else { p & 0xF };
                }
                self.pos = (last.x, last.y);
                self.area = self.map.area(last.x, last.y);
                out.push(self.done_event((last.x, last.y), (last.anim_x, last.anim_y), self.pose));
            }
        }
        self.cur_anim = 0;
        self.waiting = 0;
        self.walking = false;
        self.path.clear();
    }

    /// Nodes left in the current walk.
    pub fn remaining(&self) -> usize {
        self.path.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An open 64×48-cell map (640×480 px, cell 10, flat scale 100).
    fn open_map() -> WalkMap {
        let mut m = WalkMap::empty();
        m.width = 64;
        m.height = 40;
        m.depth = vec![(480, 520, 100), (80, 920, 100)];
        m.cells = vec![1; 64 * 40];
        m
    }

    fn walker() -> Walker {
        let mut w = Walker::default();
        w.set_map(open_map());
        // Walk cycles of 4 ticks (anims 100 + dir, alternate 200 + dir);
        // turns of 1 tick.
        for &c in CODES.iter() {
            let base = if c < 0 { 200 } else { 100 };
            let count = if is_walk(c.abs()) { 4 } else { 1 };
            w.set_anim(c, (base + c.abs() % 100) as u16, 300, 300, count);
        }
        w.set_step_size(80, 32, 52);
        w.set_start_point(100, 400);
        w
    }

    fn run(w: &mut Walker) -> Vec<Command> {
        let mut out = Vec::new();
        for _ in 0..2000 {
            w.tick(&mut out);
            if !w.walking && w.remaining() == 0 {
                break;
            }
        }
        out
    }

    #[test]
    fn walks_east_and_reports_done_at_target() {
        let mut w = walker();
        let mut out = Vec::new();
        assert!(w.walk_to(400, 400, 0, 0, &mut out));
        let cmds = run(&mut w);
        let done = cmds.iter().rev().find_map(|c| if let Command::Done { x, y, pose, .. } = c { Some((*x, *y, *pose)) } else { None });
        let (x, y, pose) = done.expect("FWDone");
        assert_eq!((x, y), (400, 400));
        assert_eq!(pose, 4, "walking east ends facing SE (pose 4)");
        assert!(cmds.iter().any(|c| matches!(c, Command::Start { anim: 111 | 211, .. })), "east walk animation");
        assert!(cmds.iter().any(|c| matches!(c, Command::Move { .. })));
    }

    #[test]
    fn walks_around_a_wall() {
        let mut m = open_map();
        // A vertical wall at gx = 20, rows 0..30, gap above.
        for gy in 0..30 {
            m.cells[gy * 64 + 20] = 0;
        }
        let mut w = walker();
        w.set_map(m);
        let mut out = Vec::new();
        assert!(w.walk_to(400, 400, 0, 0, &mut out));
        let cmds = run(&mut w);
        let done = cmds.iter().rev().find_map(|c| if let Command::Done { x, y, .. } = c { Some((*x, *y)) } else { None });
        assert_eq!(done, Some((400, 400)));
        // It must have gone north past the wall's top (y ≤ 480 − 300 = 180).
        let min_y = w_min_y(&cmds);
        assert!(min_y <= 180 + 300, "detour north, min anim y {min_y}");
    }

    fn w_min_y(cmds: &[Command]) -> i32 {
        let mut y = None::<i32>;
        let mut cur = 0;
        for c in cmds {
            match c {
                Command::Start { y: sy, .. } => cur = *sy,
                Command::Move { dy, .. } => cur += dy,
                _ => continue,
            }
            y = Some(y.map_or(cur, |m: i32| m.min(cur)));
        }
        y.unwrap_or(i32::MAX)
    }

    #[test]
    fn nothing_to_do_posts_done_immediately() {
        let mut w = walker();
        let mut out = Vec::new();
        assert!(!w.walk_to(102, 401, 0, 0, &mut out));
        assert!(matches!(out[..], [Command::Done { x: 100, y: 400, .. }]));
    }

    #[test]
    fn direction_sectors() {
        assert_eq!(Walker::direction(10.0, 0.0), 11);
        assert_eq!(Walker::direction(-10.0, 1.0), 15);
        assert_eq!(Walker::direction(0.0, 5.0), 13);
        assert_eq!(Walker::direction(1.0, -10.0), 9);
        assert_eq!(Walker::direction(10.0, 10.0), 12);
        assert_eq!(Walker::direction(-10.0, -10.0), 16);
    }

    #[test]
    fn transition_codes() {
        assert_eq!(wrap_w(3), 11);
        assert_eq!(wrap_w(0), 16);
        assert_eq!(wrap_s(9), 1);
        let w = walker();
        let mut out = Vec::new();
        w.emit(&mut out, (0, 0), 8, 16);
        assert_eq!(out[0].code, 0x810);
        out.clear();
        w.emit(&mut out, (0, 0), -9, 2);
        assert_eq!(out[0].code, -0x92);
    }
}
