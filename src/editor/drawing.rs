//! All marks are evaluated on native image pixels, independent of window size.
use crate::{
    area::{Area, Point},
    image::Image,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Arrow,
    Highlight,
    Blur,
}

#[derive(Clone, Copy)]
pub struct Mark {
    pub tool: Tool,
    pub start: Point,
    pub end: Point,
    pub radius: i32,
}

impl Mark {
    pub fn bounds(self) -> Area {
        // Both the first and last pixel touched by the pointer are included.
        let mut rect = Area::between(self.start, self.end);
        rect.right += 1;
        rect.bottom += 1;
        rect
    }

    fn apply(self, image: &mut Image) {
        let rect = self.bounds();
        match self.tool {
            Tool::Arrow => arrow(image, self),
            Tool::Highlight => {
                for y in rect.y..rect.bottom {
                    let row = y as usize * image.width;
                    for pixel in &mut image.pixels[row + rect.x as usize..row + rect.right as usize]
                    {
                        *pixel = mix(*pixel, 0xffda25, 106);
                    }
                }
            }
            Tool::Blur => blur(image, rect, (self.radius * 5).clamp(8, 40) as usize),
        }
    }
}

// Record compact, replayable operations. Pins and unmodified documents only
// own one image. Undo history never stores additional full screen snapshots.
pub struct Document {
    original: Image,
    modified: Option<Image>,
    edits: Vec<Option<Mark>>, // None restores the original.
    cursor: usize,
}
impl Document {
    pub fn new(image: Image) -> Self {
        Self {
            original: image,
            modified: None,
            edits: vec![],
            cursor: 0,
        }
    }
    pub fn image(&self) -> &Image {
        self.modified.as_ref().unwrap_or(&self.original)
    }
    pub fn can_undo(&self) -> bool {
        self.cursor != 0
    }
    pub fn can_redo(&self) -> bool {
        self.cursor < self.edits.len()
    }
    pub fn can_reset(&self) -> bool {
        self.modified.is_some()
    }
    pub fn commit(&mut self, edit: Option<Mark>) {
        if let Some(m) = edit {
            let valid = |(x, y): Point| {
                x >= 0
                    && y >= 0
                    && (x as usize) < self.original.width
                    && (y as usize) < self.original.height
            };
            if m.start == m.end || !valid(m.start) || !valid(m.end) {
                return;
            }
        } else if !self.can_reset() {
            return;
        }
        self.edits.truncate(self.cursor);
        self.edits.push(edit);
        self.redo();
    }
    pub fn undo(&mut self) {
        if !self.can_undo() {
            return;
        }
        self.cursor -= 1;
        let prior = &self.edits[..self.cursor];
        let start = prior.iter().rposition(Option::is_none).map_or(0, |i| i + 1);
        if start == prior.len() {
            self.modified = None;
            return;
        }
        if let Some(image) = &mut self.modified {
            image.pixels.copy_from_slice(&self.original.pixels);
        }
        let image = self.modified.get_or_insert_with(|| self.original.clone());
        for mark in prior[start..].iter().flatten() {
            mark.apply(image);
        }
    }
    pub fn redo(&mut self) {
        if !self.can_redo() {
            return;
        }
        match self.edits[self.cursor] {
            Some(m) => m.apply(self.modified.get_or_insert_with(|| self.original.clone())),
            None => self.modified = None,
        }
        self.cursor += 1;
    }
}

fn mix(a: u32, b: u32, opacity: u32) -> u32 {
    let channel = |shift: u32| {
        let x = (a >> shift) & 255;
        let y = (b >> shift) & 255;
        ((x * (255 - opacity) + y * opacity + 127) / 255) << shift
    };
    0xff000000 | channel(16) | channel(8) | channel(0)
}

type Vertex = (f32, f32);
pub fn segments(mark: Mark) -> [(Vertex, Vertex); 3] {
    let a = (mark.start.0 as f32, mark.start.1 as f32);
    let b = (mark.end.0 as f32, mark.end.1 as f32);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let reach = ((mark.radius * 7) as f32 / dx.hypot(dy).max(1.0)).min(0.48);
    let wing = |k: f32| (b.0 - (dx + k * dy) * reach, b.1 - (dy - k * dx) * reach);
    [(a, b), (b, wing(0.56)), (b, wing(-0.56))]
}

// Rasterize a stroke with round caps, a thin contrast halo and subpixel
// coverage. Traverse the longer axis so a diagonal costs about as much as
// a horizontal arrow, even on a large scrolling capture.
fn arrow(image: &mut Image, mark: Mark) {
    let segments = segments(mark);
    let width = mark.radius as f32;
    for (radius, color) in [
        (width + (width * 0.4).max(1.0), 0xffffff),
        (width, 0xf2314a),
    ] {
        for ((ax, ay), (bx, by)) in segments {
            let swap = (by - ay).abs() > (bx - ax).abs();
            let (x, y, u, v, w, h) = if swap {
                (ay, ax, by, bx, image.height, image.width)
            } else {
                (ax, ay, bx, by, image.width, image.height)
            };
            let (dx, dy) = (u - x, v - y);
            let squared = dx * dx + dy * dy;
            if squared < 0.01 {
                continue;
            }
            let r = radius + 0.5;
            for i in ((x.min(u) - r).floor() as i32).max(0)
                ..=((x.max(u) + r).ceil() as i32).min(w as i32 - 1)
            {
                let center = y + dy * ((i as f32 - x) / dx).clamp(0.0, 1.0);
                let limit = 1.42 * r;
                for j in ((center - limit).floor() as i32).max(0)
                    ..=((center + limit).ceil() as i32).min(h as i32 - 1)
                {
                    let (fx, fy) = (i as f32 - x, j as f32 - y);
                    let t = ((fx * dx + fy * dy) / squared).clamp(0.0, 1.0);
                    let distance = ((fx - t * dx).powi(2) + (fy - t * dy).powi(2)).sqrt();
                    if distance < r {
                        let (col, row) = if swap { (j, i) } else { (i, j) };
                        let dest = &mut image.pixels[row as usize * image.width + col as usize];
                        *dest = mix(
                            *dest,
                            color,
                            ((r - distance).min(1.0) * 255.0).round() as u32,
                        );
                    }
                }
            }
        }
    }
}

// Three separable box passes approximate Gaussian blur. A rolling sum keeps
// runtime linear in the marked area. No sample comes from outside the mark.
fn blur(image: &mut Image, rect: Area, radius: usize) {
    fn line(
        src: &mut [u32],
        begin: usize,
        stride: usize,
        len: usize,
        radius: usize,
        scratch: &mut [u32],
    ) {
        let mut sum = [0u32; 3];
        let channels = |p: u32| [p & 255, (p >> 8) & 255, (p >> 16) & 255];
        let mut end = 0;
        for (i, pixel) in scratch[..len].iter_mut().enumerate() {
            while end < len.min(i + radius + 1) {
                let rgb = channels(src[begin + stride * end]);
                for k in 0..3 {
                    sum[k] += rgb[k];
                }
                end += 1;
            }
            let start = i.saturating_sub(radius);
            if start != 0 {
                let rgb = channels(src[begin + stride * (start - 1)]);
                for k in 0..3 {
                    sum[k] -= rgb[k];
                }
            }
            let n = (end - start) as u32;
            let [b, g, r] = sum.map(|c| (c + n / 2) / n);
            *pixel = 0xff000000 | (r << 16) | (g << 8) | b;
        }
        for (i, &p) in scratch[..len].iter().enumerate() {
            src[begin + i * stride] = p;
        }
    }
    let w = rect.width() as usize;
    let h = rect.height() as usize;
    let first = rect.y as usize * image.width + rect.x as usize;
    let mut scratch = vec![0; w.max(h)];
    for _ in 0..3 {
        for row in 0..h {
            line(
                &mut image.pixels,
                first + row * image.width,
                1,
                w,
                radius,
                &mut scratch,
            );
        }
        for col in 0..w {
            line(
                &mut image.pixels,
                first + col,
                image.width,
                h,
                radius,
                &mut scratch,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image() -> Image {
        Image {
            width: 64,
            height: 48,
            pixels: (0..64 * 48)
                .map(|i| if i % 2 == 0 { 0xff000000 } else { 0xffffffff })
                .collect(),
        }
    }
    fn mark(tool: Tool) -> Mark {
        Mark {
            tool,
            start: (45, 37),
            end: (5, 7),
            radius: 2,
        }
    }

    #[test]
    fn highlight_is_translucent_and_inclusive_in_reverse() {
        let original = image();
        let mut d = Document::new(original.clone());
        d.commit(Some(mark(Tool::Highlight)));
        for y in 0..48 {
            for x in 0..64 {
                let i = y * 64 + x;
                let changed = (5..=45).contains(&x) && (7..=37).contains(&y);
                assert_eq!(original.pixels[i] != d.image().pixels[i], changed);
            }
        }
        assert_ne!(d.image().pixels[7 * 64 + 5], d.image().pixels[7 * 64 + 6]);
    }
    #[test]
    fn blur_smooths_the_region_without_bleeding() {
        let mut img = image();
        let src = img.clone();
        mark(Tool::Blur).apply(&mut img);
        for y in 0..48 {
            for x in 0..64 {
                let p = img.pixels[y * 64 + x];
                if (5..=45).contains(&x) && (7..=37).contains(&y) {
                    assert!((106..=150).contains(&(p & 255)));
                } else {
                    assert_eq!(p, src.pixels[y * 64 + x]);
                }
            }
        }
        let mut solid = Image {
            width: 5,
            height: 4,
            pixels: vec![0xffea8941; 20],
        };
        let original = solid.clone();
        blur(&mut solid, Area::between((1, 2), (2, 4)), 20);
        assert_eq!(solid, original);
    }
    #[test]
    fn arrows_cover_endpoints_and_clip_in_all_directions() {
        for start in [(0, 0), (0, 47), (63, 0), (63, 47), (30, 0)] {
            let mut img = image();
            let end = (30, 47);
            Mark {
                tool: Tool::Arrow,
                start,
                end,
                radius: 2,
            }
            .apply(&mut img);
            for pt in [start, end] {
                assert_eq!(img.pixels[pt.1 as usize * 64 + pt.0 as usize], 0xfff2314a);
            }
        }
    }
    #[test]
    fn undo_redo_reset_and_branch_preserve_pixels() {
        let original = image();
        let mut d = Document::new(original.clone());
        d.commit(Some(mark(Tool::Arrow)));
        let first = d.image().clone();
        d.commit(Some(mark(Tool::Blur)));
        let both = d.image().clone();
        assert_ne!(first, both);
        d.undo();
        assert_eq!(d.image(), &first);
        d.redo();
        assert_eq!(d.image(), &both);
        d.commit(None);
        assert_eq!(d.image(), &original);
        d.undo();
        assert_eq!(d.image(), &both);
        d.undo();
        d.commit(Some(mark(Tool::Highlight)));
        assert!(!d.can_redo());
        d.commit(Some(Mark {
            end: (64, 48),
            ..mark(Tool::Arrow)
        }));
        d.undo();
        assert_eq!(d.image(), &first);
    }
}
