//! The Saved tab is the only consumer. A worker exists while a request is
//! pending and decodes one image at a time, even during rapid tab switches.
use crate::{history, image::Image};
use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    thread,
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

pub const LOADED: u32 = WM_APP + 50;
const COUNT: usize = 6;
const MAX_WIDTH: usize = 500;
const MAX_HEIGHT: usize = 300;

pub struct Saved {
    pub path: PathBuf,
    pub thumb: Image,
    pub width: usize,
    pub height: usize,
}

#[derive(Default)]
struct Loader {
    generation: u64,
    running: bool,
    pending: Option<usize>,
    ready: Option<Vec<Saved>>,
}

impl Loader {
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = None;
        self.ready = None;
    }

    fn publish(&mut self, generation: u64, images: Vec<Saved>) -> bool {
        if self.generation != generation {
            return false;
        }
        self.ready = Some(images);
        true
    }
}

fn state() -> MutexGuard<'static, Loader> {
    static LOADER: Mutex<Loader> = Mutex::new(Loader {
        generation: 0,
        running: false,
        pending: None,
        ready: None,
    });
    LOADER.lock().unwrap_or_else(|err| err.into_inner())
}

pub fn request(hwnd: HWND) {
    let mut loader = state();
    loader.invalidate();
    loader.pending = Some(hwnd as usize);
    if loader.running {
        return;
    }
    loader.running = true;
    if thread::Builder::new()
        .name("QuickSnip gallery".into())
        .spawn(work)
        .is_err()
    {
        loader.running = false;
        loader.pending = None;
        loader.ready = Some(Vec::new());
        notify(hwnd as usize);
    }
}

pub fn cancel() {
    state().invalidate();
}

pub fn take() -> Option<Vec<Saved>> {
    state().ready.take()
}

// The message carries no pointers. Even a queued message from a previous
// tab visit can only cause the UI thread to check the current result slot.
fn notify(owner: usize) {
    unsafe { PostMessageW(owner as HWND, LOADED, 0, 0) };
}

fn work() {
    loop {
        let (generation, owner) = {
            let mut loader = state();
            let Some(hwnd) = loader.pending.take() else {
                loader.running = false;
                return;
            };
            (loader.generation, hwnd)
        };
        let mut images = Vec::with_capacity(COUNT);
        for path in history::recent_paths().into_iter().take(COUNT) {
            if state().generation != generation {
                break;
            }
            let Ok(image) = history::load(&path) else {
                continue;
            };
            if state().generation != generation {
                break;
            }
            images.push(Saved {
                path,
                width: image.width,
                height: image.height,
                thumb: thumbnail(image),
            });
        }
        if state().publish(generation, images) {
            notify(owner);
        }
    }
}

fn thumbnail(image: Image) -> Image {
    let (w, h) = (image.width, image.height);
    if w <= MAX_WIDTH && h <= MAX_HEIGHT {
        return image;
    }
    let (width, height) = if w * MAX_HEIGHT >= h * MAX_WIDTH {
        (MAX_WIDTH, ((h * MAX_WIDTH + w / 2) / w).max(1))
    } else {
        (((w * MAX_HEIGHT + h / 2) / h).max(1), MAX_HEIGHT)
    };
    // Four evenly spaced samples reduce aliasing in text and fine lines.
    // Work per pixel stays constant for very tall stitched screenshots.
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let top = ((4 * y + 1) * h / (4 * height)) * w;
        let bottom = ((4 * y + 3) * h / (4 * height)) * w;
        for x in 0..width {
            let left = (4 * x + 1) * w / (4 * width);
            let right = (4 * x + 3) * w / (4 * width);
            let (mut r, mut g, mut b) = (2, 2, 2);
            for i in [top + left, top + right, bottom + left, bottom + right] {
                let p = image.pixels[i];
                r += (p >> 16) & 255;
                g += (p >> 8) & 255;
                b += p & 255;
            }
            pixels.push(0xff000000 | (r / 4) << 16 | (g / 4) << 8 | (b / 4));
        }
    }
    Image {
        width,
        height,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(width: usize, height: usize) -> Image {
        Image {
            width,
            height,
            pixels: vec![0xff443322; width * height],
        }
    }

    #[test]
    fn thumbnail_keeps_small_images_and_fits_wide_or_tall_images() {
        assert_eq!(thumbnail(sample(12, 9)), sample(12, 9));
        assert_eq!(thumbnail(sample(1200, 600)), sample(500, 250));
        assert_eq!(thumbnail(sample(600, 900)), sample(200, 300));
        assert_eq!(thumbnail(sample(1, 400_000)), sample(1, 300));
        assert_eq!(thumbnail(sample(8192, 1)), sample(500, 1));
    }

    #[test]
    fn averaged_pixels_preserve_screen_order_and_separate_channels() {
        let mut image = sample(1000, 600);
        image.pixels[0] = 0xffff0000;
        image.pixels[1] = 0xff00ff00;
        image.pixels[1000] = 0xff0000ff;
        image.pixels[1001] = 0xffffffff;
        let thumb = thumbnail(image);
        assert_eq!(thumb.pixels[0], 0xff808080);
        assert_eq!(thumb.pixels[1], 0xff443322);
        assert_eq!(thumb.pixels[500], 0xff443322);
    }

    #[test]
    fn invalidating_a_request_drops_queued_and_stale_results() {
        let mut loader = Loader::default();
        assert!(loader.publish(0, Vec::new()));
        loader.invalidate();
        assert!(loader.ready.is_none());
        assert!(!loader.publish(0, Vec::new()));
        assert!(loader.publish(1, Vec::new()));
        assert!(loader.ready.take().is_some());
        assert!(loader.ready.take().is_none());
    }
}
