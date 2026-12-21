use crate::area::{Area, Point};

#[derive(Clone, Copy, Default, Debug)]
pub struct Viewport {
    // Zero means fit automatically on resize.
    pub scale: f64,
    pub pan: Point,
}
#[derive(Clone, Copy)]
pub struct Layout {
    pub canvas: Area,
    pub image: Area,
    pub scale: f64,
    pub size: Point,
}
impl Layout {
    pub fn place(canvas: Area, size: Point, view: Viewport) -> Self {
        let fit = (f64::from(canvas.width().max(1)) / f64::from(size.0))
            .min(f64::from(canvas.height().max(1)) / f64::from(size.1))
            .min(1.0);
        let scale = if view.scale <= 0.0 {
            fit
        } else {
            view.scale.clamp(fit, 8.0)
        };
        let axis = |start: i32, end: i32, pixels: i32, offset: i32| {
            let span = ((pixels as f64 * scale).round() as i32).max(1);
            let middle = (start + end - span) / 2;
            let origin = if end - start >= span {
                middle
            } else {
                (middle + offset).clamp(end - span, start)
            };
            (origin, origin + span)
        };
        let (x, right) = axis(canvas.x, canvas.right, size.0, view.pan.0);
        let (y, bottom) = axis(canvas.y, canvas.bottom, size.1, view.pan.1);
        Self {
            canvas,
            image: Area {
                x,
                y,
                right,
                bottom,
            },
            scale,
            size,
        }
    }
    pub fn local(self, point: Point) -> Point {
        let map = |n: i32, x: i32, w: i32, size: i32| {
            // Preserve both edges even when one screen pixel covers
            // hundreds of rows in a long scrolling snip.
            if n <= x {
                0
            } else if n >= x + w - 1 {
                size - 1
            } else {
                (i64::from(n - x) * i64::from(size) / i64::from(w)) as i32
            }
        };
        (
            map(point.0, self.image.x, self.image.width(), self.size.0),
            map(point.1, self.image.y, self.image.height(), self.size.1),
        )
    }
    pub fn pan(self, delta: Point) -> Viewport {
        let left = (self.canvas.x + self.canvas.right - self.image.width()) / 2;
        let top = (self.canvas.y + self.canvas.bottom - self.image.height()) / 2;
        Viewport {
            scale: self.scale,
            pan: (self.image.x - left + delta.0, self.image.y - top + delta.1),
        }
    }
    pub fn center(self) -> Point {
        (
            (self.canvas.x + self.canvas.right) / 2,
            (self.canvas.y + self.canvas.bottom) / 2,
        )
    }
    pub fn zoom(self, point: Point, factor: f64) -> Viewport {
        let blank = Layout::place(
            self.canvas,
            self.size,
            Viewport {
                scale: self.scale * factor,
                pan: (0, 0),
            },
        );
        let (x, y) = if self.image.contains(point) {
            point
        } else {
            self.center()
        };
        let offset = |p: i32, src: i32, old: i32, origin: i32, new: i32| {
            p - origin - ((p - src) as f64 * new as f64 / old as f64).round() as i32
        };
        Viewport {
            scale: blank.scale,
            pan: (
                offset(
                    x,
                    self.image.x,
                    self.image.width(),
                    blank.image.x,
                    blank.image.width(),
                ),
                offset(
                    y,
                    self.image.y,
                    self.image.height(),
                    blank.image.y,
                    blank.image.height(),
                ),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_zoom_pan_and_clipping() {
        let bounds = Area::between((10, 54), (510, 304));
        let size = (1000, 500);
        let fit = Layout::place(bounds, size, Viewport::default());
        assert_eq!(fit.image, bounds);
        assert_eq!(fit.local((260, 179)), (500, 250));
        let zoom = Layout::place(bounds, size, fit.zoom((110, 104), 2.0));
        assert_eq!(zoom.local((110, 104)), (200, 100));
        assert_eq!(zoom.local((10000, 10000)), (999, 499));
        let pan = Layout::place(bounds, size, zoom.pan((-20000, -20000)));
        assert_eq!(pan.image.right, bounds.right);
        assert_eq!(pan.image.bottom, bounds.bottom);
        let tall = Layout::place(bounds, (1, 50000), Viewport::default());
        assert_eq!(tall.image.width(), 1);
        assert_eq!(tall.image.height(), 250);
        assert_eq!(tall.local((tall.image.x, bounds.bottom - 1)), (0, 49999));
    }
    #[test]
    fn scrolling_with_odd_dimensions_does_not_drift_sideways() {
        let bounds = Area::between((8, 52), (512, 351));
        let size = (1023, 1299);
        let mut layout = Layout::place(
            bounds,
            size,
            Viewport {
                scale: 1.0,
                pan: (12, 25),
            },
        );
        let initial = layout.image;
        for _ in 0..45 {
            layout = Layout::place(bounds, size, layout.pan((0, -1)));
        }
        assert_eq!(layout.image, initial.translated(0, -45));
    }
}
