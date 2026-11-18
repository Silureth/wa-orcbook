//! Buttons (`BUTN`): clickable regions or sets of sprites, tested in
//! priority order. After play44's Button Manager (0x10003100).

/// The clickable shape of a button, in world coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Rect { left: i32, top: i32, right: i32, bottom: i32 },
    Ellipse { left: i32, top: i32, right: i32, bottom: i32 },
    Polygon(Vec<(i32, i32)>),
    /// Hit when the sprite/animation under the cursor is one of these ids.
    Objects(Vec<u32>),
    /// Unknown types are never hit.
    None(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub id: u16,
    pub priority: u16,
    pub active: bool,
    pub shape: Shape,
}

impl Button {
    /// Parse a BUTN resource: u16 words `type|active<<15, priority,
    /// 5 unused, count, count × data`.
    pub fn parse(id: u16, bytes: &[u8]) -> Option<Button> {
        let words: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&w| u16::from_le_bytes(w)).collect();
        let (&d0, &priority, &count) = (words.first()?, words.get(1)?, words.get(7)?);
        let data = words.get(8..8 + count as usize)?;
        let signed = |i: usize| data[i] as i16 as i32;
        let shape = match d0 & 0xFFF {
            0 | 1 if data.len() >= 4 => {
                let (l, t, r, b) = (signed(0), signed(1), signed(2), signed(3));
                let (left, right, top, bottom) = (l.min(r), l.max(r), t.min(b), t.max(b));
                if d0 & 0xFFF == 0 {
                    Shape::Rect { left, top, right, bottom }
                } else {
                    Shape::Ellipse { left, top, right, bottom }
                }
            }
            3 => Shape::Polygon((0..data.len() / 2).map(|i| (signed(2 * i), signed(2 * i + 1))).collect()),
            4 => Shape::Objects(data.iter().map(|&v| v as u32).collect()),
            t => Shape::None(t),
        };
        Some(Button { id, priority, active: d0 & 0x8000 != 0, shape })
    }

    /// Whether world point (x, y), with `object` under it, hits this button.
    pub fn hit(&self, x: i32, y: i32, object: u32) -> bool {
        match &self.shape {
            Shape::Rect { left, top, right, bottom } => (*left..*right).contains(&x) && (*top..*bottom).contains(&y),
            Shape::Ellipse { left, top, right, bottom } => {
                let (rx, ry) = ((right - left) as f64 / 2.0, (bottom - top) as f64 / 2.0);
                if rx <= 0.0 || ry <= 0.0 {
                    return false;
                }
                let dx = (x as f64 + 0.5 - (*left as f64 + rx)) / rx;
                let dy = (y as f64 + 0.5 - (*top as f64 + ry)) / ry;
                dx * dx + dy * dy <= 1.0
            }
            Shape::Polygon(points) => winding(points, x as f64 + 0.5, y as f64 + 0.5) != 0,
            Shape::Objects(ids) => object != 0 && ids.contains(&object),
            Shape::None(_) => false,
        }
    }
}

/// Non-zero winding number of `points` around (x, y).
fn winding(points: &[(i32, i32)], x: f64, y: f64) -> i32 {
    let mut w = 0;
    for i in 0..points.len() {
        let (x0, y0) = (points[i].0 as f64, points[i].1 as f64);
        let (x1, y1) = (points[(i + 1) % points.len()].0 as f64, points[(i + 1) % points.len()].1 as f64);
        let side = (x1 - x0) * (y - y0) - (x - x0) * (y1 - y0);
        if y0 <= y && y1 > y && side > 0.0 {
            w += 1;
        } else if y0 > y && y1 <= y && side < 0.0 {
            w -= 1;
        }
    }
    w
}

/// Loaded buttons in test order (priority, then load order).
#[derive(Debug, Default)]
pub struct Buttons {
    list: Vec<Button>,
    /// The button the cursor is over (0 = none).
    pub hover: u16,
    /// Hover tracking is off while the cursor is hidden.
    pub enabled: bool,
}

impl Buttons {
    pub fn new() -> Buttons {
        Buttons { list: Vec::new(), hover: 0, enabled: true }
    }

    pub fn add(&mut self, b: Button) {
        let at = self.list.iter().position(|o| o.priority > b.priority).unwrap_or(self.list.len());
        self.list.insert(at, b);
    }

    /// Resource unload: remove the first button with this id.
    pub fn remove(&mut self, id: u16) {
        if let Some(i) = self.list.iter().position(|b| b.id == id) {
            self.list.remove(i);
        }
        self.hover = 0;
    }

    pub fn set_active(&mut self, id: u16, active: bool) {
        for b in self.list.iter_mut().filter(|b| b.id == id) {
            b.active = active;
        }
    }

    /// The first active button hit at world (x, y), or 0.
    pub fn hit(&self, x: i32, y: i32, object: u32) -> u16 {
        self.list.iter().find(|b| b.active && b.hit(x, y, object)).map_or(0, |b| b.id)
    }

    /// Whether a button with this id is loaded and active (Some(active)).
    pub fn hit_id_active(&self, id: u16) -> Option<bool> {
        self.list.iter().find(|b| b.id == id).map(|b| b.active).filter(|&a| a)
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn butn(d0: u16, priority: u16, data: &[u16]) -> Vec<u8> {
        let mut w = vec![d0, priority, 0, 0, 0, 0, 0, data.len() as u16];
        w.extend(data);
        w.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn shapes() {
        // Warcr099 AdvPages: inactive rectangle (28,144)-(611,264).
        let b = Button::parse(0x753c, &butn(0x0000, 1, &[28, 144, 611, 264])).unwrap();
        assert!(!b.active);
        assert!(b.hit(28, 144, 0) && b.hit(610, 263, 0) && !b.hit(611, 200, 0));
        let e = Button::parse(1, &butn(0x8001, 1, &[0, 0, 100, 50])).unwrap();
        assert!(e.active && e.hit(50, 25, 0) && !e.hit(1, 1, 0));
        let p = Button::parse(2, &butn(0x8003, 1, &[0, 0, 100, 0, 0, 100])).unwrap();
        assert!(p.hit(10, 10, 0) && !p.hit(90, 90, 0));
        let o = Button::parse(3, &butn(0x8004, 2, &[0x3cf, 0x3d0])).unwrap();
        assert!(o.hit(0, 0, 0x3d0) && !o.hit(0, 0, 0x3d1));
    }

    #[test]
    fn priority_order_and_activation() {
        let mut bs = Buttons::new();
        bs.add(Button::parse(10, &butn(0x8000, 5, &[0, 0, 100, 100])).unwrap());
        bs.add(Button::parse(11, &butn(0x8000, 1, &[0, 0, 50, 50])).unwrap());
        assert_eq!(bs.hit(10, 10, 0), 11, "lower priority value is tested first");
        bs.set_active(11, false);
        assert_eq!(bs.hit(10, 10, 0), 10);
        bs.remove(10);
        assert_eq!(bs.hit(10, 10, 0), 0);
    }
}
