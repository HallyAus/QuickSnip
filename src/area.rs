use windows_sys::Win32::Foundation::RECT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub right: i32,
    pub bottom: i32,
}
pub type Point = (i32, i32);
impl Area {
    pub fn between((a, b): Point, (c, d): Point) -> Self {
        Self {
            x: a.min(c),
            y: b.min(d),
            right: a.max(c),
            bottom: b.max(d),
        }
    }
    pub fn width(self) -> i32 {
        self.right - self.x
    }
    pub fn height(self) -> i32 {
        self.bottom - self.y
    }
    pub fn empty(self) -> bool {
        self.x >= self.right || self.y >= self.bottom
    }
    pub fn contains(self, (x, y): Point) -> bool {
        self.x <= x && x < self.right && self.y <= y && y < self.bottom
    }
    pub fn intersection(self, b: Self) -> Option<Self> {
        let a = Self {
            x: self.x.max(b.x),
            y: self.y.max(b.y),
            right: self.right.min(b.right),
            bottom: self.bottom.min(b.bottom),
        };
        (!a.empty()).then_some(a)
    }
    pub fn translated(self, dx: i32, dy: i32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            right: self.right + dx,
            bottom: self.bottom + dy,
        }
    }
    pub fn grow(self, n: i32) -> Self {
        Self {
            x: self.x - n,
            y: self.y - n,
            right: self.right + n,
            bottom: self.bottom + n,
        }
    }
    pub fn rect(self) -> RECT {
        RECT {
            left: self.x,
            top: self.y,
            right: self.right,
            bottom: self.bottom,
        }
    }
    // Nonoverlapping parts of self outside other. Used for incremental repaint.
    pub fn outside(self, other: Self, mut draw: impl FnMut(Self)) {
        if self.empty() {
            return;
        }
        let Some(i) = self.intersection(other) else {
            draw(self);
            return;
        };
        for a in [
            Self {
                bottom: i.y,
                ..self
            },
            Self {
                y: i.bottom,
                ..self
            },
            Self {
                x: self.x,
                right: i.x,
                ..i
            },
            Self {
                x: i.right,
                right: self.right,
                ..i
            },
        ] {
            if !a.empty() {
                draw(a)
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_drag_across_monitors() {
        let a = Area::between((150, 200), (-300, 100));
        assert_eq!((a.width(), a.height()), (450, 100));
        let monitor = Area::between((-2560, 117), (0, 1557));
        let inside = a.intersection(monitor).unwrap().translated(2560, -117);
        assert_eq!(inside, Area::between((2260, 0), (2560, 83)));
        assert!(!monitor.contains((0, 117)));
    }
    #[test]
    fn repaint_preserves_exact_interior() {
        let a = Area::between((-4, -2), (5, 7));
        for b in [
            a,
            a.grow(-1),
            a.translated(3, 4),
            a.translated(-25, 8),
            a.grow(3),
        ] {
            let mut parts = Vec::new();
            a.outside(b, |r| parts.push(r));
            for x in -6..9 {
                for y in -6..10 {
                    let n = parts.iter().filter(|p| p.contains((x, y))).count();
                    assert_eq!(n, usize::from(a.contains((x, y)) && !b.contains((x, y))));
                }
            }
        }
    }
}

// A drag normally ends at an exclusive coordinate. Reach the final physical
// pixel only when the endpoint itself is on an exposed display edge.
pub fn snap_edges(start: Point, end: Point, displays: impl Iterator<Item = Area> + Clone) -> Area {
    let mut a = Area::between(start, end);
    if a.empty() {
        return a;
    }
    let right = if start.0 > end.0 { start } else { end };
    let bottom = if start.1 > end.1 { start } else { end };
    let inside = |pt| displays.clone().any(|d| d.contains(pt));
    if inside(right) && !inside((right.0 + 1, right.1)) {
        a.right += 1;
    }
    if inside(bottom) && !inside((bottom.0, bottom.1 + 1)) {
        a.bottom += 1;
    }
    a
}

#[cfg(test)]
mod edges {
    use super::*;
    #[test]
    fn snap_only_at_the_endpoint_monitor() {
        let displays = [
            Area::between((-2560, 117), (0, 1557)),
            Area::between((0, 0), (3840, 2160)),
            Area::between((3840, 0), (5280, 2560)),
        ];
        for (start, end, expected) in [
            ((10, 10), (200, 1556), (200, 1556)),
            ((3839, 2159), (0, 0), (3839, 2160)),
            ((-500, 500), (-1, 1556), (-1, 1557)),
            ((4100, 500), (5279, 2559), (5280, 2560)),
            ((5279, 2559), (5279, 2559), (5279, 2559)),
        ] {
            let r = snap_edges(start, end, displays.into_iter());
            assert_eq!((r.right, r.bottom), expected);
        }
    }
}
