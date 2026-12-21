//! Align consecutive viewports, retaining only a compact sample of the last one.
//! A bad overlap leaves the last good image and its reference untouched.
use crate::image::Image;
use std::collections::HashMap;

const SAMPLES: usize = 128;
const BANDS: usize = 4;
pub(super) const MAX_PIXELS: usize = 32_000_000;
pub(super) const LIMIT: &str =
    "The scrolling snip exceeded 32 megapixels. Try a narrower or shorter snip.";
const BAD_SIZE: &str = "The scrolling capture changed size. Select the area again.";

struct Row {
    samples: [u32; SAMPLES],
    hashes: [u64; BANDS],
}

fn describe(image: &Image) -> Vec<Row> {
    // Ignore the outer few percent so a narrow scrollbar cannot vote for an offset.
    let margin = image.width / 32;
    let inner = image.width - 2 * margin;
    let columns: [usize; SAMPLES] =
        std::array::from_fn(|i| margin + (2 * i + 1) * inner / (2 * SAMPLES));
    image
        .pixels
        .chunks_exact(image.width)
        .map(|line| {
            let samples = columns.map(|x| line[x] & 0x00fc_fcfc);
            let mut hashes = [0; BANDS];
            for (result, pixels) in hashes
                .iter_mut()
                .zip(samples.as_chunks::<{ SAMPLES / BANDS }>().0)
            {
                *result = pixels.iter().fold(0xcbf2_9ce4_8422_2325u64, |acc, &p| {
                    (acc ^ u64::from(p)).wrapping_mul(0x100_0000_01b3)
                });
            }
            Row { samples, hashes }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Motion {
    Still,
    Down { offset: usize, seam: usize },
    Unknown,
}

#[derive(Default, Clone)]
struct Votes {
    count: usize,
    first: usize,
    last: usize,
}

fn motion(old: &[Row], new: &[Row]) -> Motion {
    let h = old.len();
    let changed = |i: &usize| old[*i].hashes != new[*i].hashes;
    let Some(top) = (0..h).find(changed) else {
        return Motion::Still;
    };
    let end = (top..h).rfind(changed).unwrap() + 1;
    // A notification or small animated panel alone is not evidence that
    // the intended viewport scrolled.
    if end - top < h / 3 {
        return Motion::Unknown;
    }

    // Each band votes independently using three adjacent rows. Omit repeating
    // fingerprints such as blank backgrounds, gutters and recurring table rows.
    let mut offsets = vec![Votes::default(); h];
    let mut lookup = HashMap::with_capacity(h);
    let minimum_overlap = (h / 6).max(16);
    for band in 0..BANDS {
        lookup.clear();
        let key = |rows: &[Row]| {
            [
                rows[0].hashes[band],
                rows[1].hashes[band],
                rows[2].hashes[band],
            ]
        };
        for (i, rows) in old.windows(3).enumerate() {
            lookup
                .entry(key(rows))
                .and_modify(|pos| *pos = None)
                .or_insert(Some(i + 1));
        }
        for (i, rows) in new.windows(3).enumerate() {
            let Some(&Some(previous)) = lookup.get(&key(rows)) else {
                continue;
            };
            let y = i + 1;
            if previous <= y || previous - y > h - minimum_overlap {
                continue;
            }
            let votes = &mut offsets[previous - y];
            if votes.count == 0 {
                votes.first = y
            }
            votes.first = votes.first.min(y);
            votes.last = votes.last.max(y);
            votes.count += 1;
        }
    }
    let Some((offset, votes)) = offsets.iter().enumerate().max_by_key(|(_, v)| v.count) else {
        return Motion::Unknown;
    };
    if votes.count < 6
        || votes.last - votes.first < 4
        || offsets
            .iter()
            .enumerate()
            .any(|(i, v)| i != offset && v.count * 2 >= votes.count)
    {
        return Motion::Unknown;
    }

    // Compare the suggested alignment across the moving content. Ignore a
    // stationary header or footer.
    let start = top.min(votes.first);
    let stop = end.saturating_sub(offset).max(votes.last + 1);
    if stop - start < minimum_overlap {
        return Motion::Unknown;
    }
    let mut mismatch = 0;
    let mut movement = 0;
    let mut moving_rows = 0;
    let middle = (votes.first + votes.last) / 2;
    let mut best = (usize::MAX, usize::MAX, middle);
    for y in start..stop {
        let mut errors = 0;
        let mut changes = 0;
        for x in 0..SAMPLES {
            let before = old[y].samples[x];
            let aligned = old[y + offset].samples[x];
            let after = new[y].samples[x];
            changes += usize::from(before != after);
            errors += usize::from(aligned != after);
        }
        movement += changes;
        mismatch += errors;
        moving_rows += usize::from(changes > 0);
        if (votes.first..=votes.last).contains(&y) {
            best = best.min((errors, y.abs_diff(middle), y));
        }
    }
    if moving_rows < 5 || movement < 24 || mismatch * 4 > movement {
        return Motion::Unknown;
    }
    Motion::Down {
        offset,
        seam: best.2,
    }
}

pub(super) struct Strip {
    pub(super) image: Image,
    last: Vec<Row>,
}

fn validate(image: &Image) -> Result<(), &'static str> {
    if image.width < 80
        || image.height < 80
        || image.width.checked_mul(image.height) != Some(image.pixels.len())
    {
        return Err(BAD_SIZE);
    }
    if image.pixels.len() > MAX_PIXELS {
        return Err(LIMIT);
    }
    Ok(())
}

impl Strip {
    pub(super) fn new(image: Image) -> Result<Self, &'static str> {
        validate(&image)?;
        Ok(Self {
            last: describe(&image),
            image,
        })
    }

    pub(super) fn extended(&self) -> bool {
        self.image.height > self.last.len()
    }

    /// False means no reliable match. The caller can scroll back and retry.
    pub(super) fn push(&mut self, frame: Image) -> Result<bool, &'static str> {
        validate(&frame)?;
        let w = self.image.width;
        if frame.width != w || frame.height != self.last.len() {
            return Err(BAD_SIZE);
        }
        let next = describe(&frame);
        match motion(&self.last, &next) {
            Motion::Still => Ok(true),
            Motion::Unknown => Ok(false),
            Motion::Down { offset, seam } => {
                let height = self.image.height + offset;
                if height > MAX_PIXELS / w {
                    return Err(LIMIT);
                }
                // A seam within matching rows removes the previous footer and
                // the next header, retaining each fixed edge just once.
                self.image
                    .pixels
                    .try_reserve_exact(offset * w)
                    .map_err(|_| "There was not enough memory for this scrolling snip.")?;
                let cut = height - frame.height + seam;
                self.image.pixels.truncate(cut * w);
                self.image
                    .pixels
                    .extend_from_slice(&frame.pixels[seam * w..]);
                self.image.height = height;
                self.last = next;
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(start: usize, height: usize) -> Image {
        let width = 172;
        let pixels = (start * width..(start + height) * width)
            .map(|i| {
                let value = (i as u32).wrapping_mul(0x9e37_79b9);
                (value ^ (value >> 15)) & 0x00ff_ffff
            })
            .collect();
        Image {
            width,
            height,
            pixels,
        }
    }

    #[test]
    fn unequal_steps_and_a_one_pixel_scroll_are_exact() {
        let mut strip = Strip::new(page(0, 200)).unwrap();
        for y in [1, 12, 78, 90, 225, 370] {
            assert!(strip.push(page(y, 200)).unwrap());
            assert_eq!(strip.image.pixels, page(0, 200 + y).pixels);
        }
    }

    #[test]
    fn stationary_frames_and_alpha_do_not_extend_the_image() {
        let mut strip = Strip::new(page(0, 112)).unwrap();
        let mut same = page(0, 112);
        for p in &mut same.pixels {
            *p |= 0xff00_0000
        }
        assert!(strip.push(same).unwrap());
        assert!(!strip.extended());
        assert_eq!(strip.image.pixels, page(0, 112).pixels);
    }

    #[test]
    fn stationary_top_and_bottom_rows_appear_once() {
        let frame = |y, h| {
            let mut image = page(y, h);
            let w = image.width;
            image.pixels[..24 * w].copy_from_slice(&page(800, 24).pixels);
            image.pixels[(h - 17) * w..].copy_from_slice(&page(1000, 17).pixels);
            image
        };
        let mut strip = Strip::new(frame(0, 160)).unwrap();
        for y in [25, 48, 113, 171] {
            assert!(strip.push(frame(y, 160)).unwrap());
        }
        assert_eq!(strip.image.pixels, frame(0, 331).pixels);
    }

    #[test]
    fn blank_margins_and_text_rows_match() {
        let frame = |start, h| {
            let mut image = page(start, h);
            for (y, line) in image.pixels.chunks_exact_mut(image.width).enumerate() {
                if (start + y) % 24 < 13 {
                    line.fill(0xffffff)
                } else {
                    for (x, p) in line.iter_mut().enumerate() {
                        *p = if (21..120).contains(&x) && p.is_multiple_of(7) {
                            0
                        } else {
                            0xffffff
                        };
                    }
                }
            }
            image
        };
        let mut strip = Strip::new(frame(0, 200)).unwrap();
        assert!(strip.push(frame(80, 200)).unwrap());
        assert_eq!(strip.image.pixels, frame(0, 280).pixels);
    }

    #[test]
    fn missing_overlap_and_reverse_are_recoverable() {
        let mut strip = Strip::new(page(0, 160)).unwrap();
        assert!(strip.push(page(60, 160)).unwrap());
        for bad in [page(500, 160), page(30, 160), page(215, 160)] {
            assert!(!strip.push(bad).unwrap());
            assert_eq!(strip.image.pixels, page(0, 220).pixels);
        }
        assert!(strip.push(page(90, 160)).unwrap());
        assert_eq!(strip.image.pixels, page(0, 250).pixels);
    }

    #[test]
    fn ambiguous_repetition_does_not_append() {
        let mut a = page(0, 180);
        for (i, p) in a.pixels.iter_mut().enumerate() {
            *p = ((i / a.width) % 10) as u32 * 0x010101;
        }
        let mut strip = Strip::new(a).unwrap();
        let mut b = strip.image.clone();
        b.pixels.rotate_left(3 * b.width);
        assert!(!strip.push(b).unwrap());
        assert!(!strip.extended());
    }

    #[test]
    fn a_small_moving_widget_does_not_append() {
        let mut strip = Strip::new(page(0, 220)).unwrap();
        let mut next = page(0, 220);
        let w = next.width;
        next.pixels.copy_within(100 * w..150 * w, 96 * w);
        assert!(!strip.push(next).unwrap());
        assert!(!strip.extended());
    }

    #[test]
    fn two_different_scroll_speeds_are_rejected() {
        let mut strip = Strip::new(page(0, 200)).unwrap();
        let mut mixed = page(25, 200);
        let other = page(60, 200);
        for (a, b) in mixed
            .pixels
            .chunks_exact_mut(mixed.width)
            .zip(other.pixels.chunks_exact(other.width))
        {
            a[..86].copy_from_slice(&b[..86]);
        }
        assert!(!strip.push(mixed).unwrap());
        assert!(!strip.extended());
    }

    #[test]
    fn changing_dimensions_and_invalid_buffers_are_rejected() {
        let mut strip = Strip::new(page(0, 128)).unwrap();
        assert!(strip.push(page(12, 129)).is_err());
        let mut b = page(0, 128);
        b.pixels.pop();
        assert!(strip.push(b).is_err());
        assert!(!strip.extended());
    }
}
