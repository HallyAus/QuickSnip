//! Prepare the entire image before taking ownership of the clipboard.
use crate::area::Area;
use std::mem::{forget, size_of, MaybeUninit};
use std::thread::{sleep, yield_now};
use std::time::{Duration, Instant};
use std::{slice, sync::Arc};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HGLOBAL, HWND},
    Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard,
            SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT},
        Ole::{CF_DIB, CF_UNICODETEXT},
    },
};

pub(crate) struct Dib(HGLOBAL);

// A DIB owns its process allocation exclusively. Locks are scoped to &self
// and released before the buffer is moved to the window thread for publishing.
unsafe impl Send for Dib {}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe { GlobalFree(self.0) };
    }
}

struct Lock<'a> {
    dib: &'a Dib,
    header: *mut BITMAPINFOHEADER,
}

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        unsafe { GlobalUnlock(self.dib.0) };
    }
}

impl Dib {
    fn lock(&self) -> Result<Lock<'_>, &'static str> {
        let header = unsafe { GlobalLock(self.0) }.cast::<BITMAPINFOHEADER>();
        if header.is_null() {
            return Err("Could not lock the screenshot buffer.");
        }
        Ok(Lock { dib: self, header })
    }

    // Copy only active texels, excluding any driver padding between rows.
    pub(crate) fn scanlines<'a>(
        width: usize,
        height: usize,
        source: impl Fn(usize) -> &'a [u32],
    ) -> Result<Self, &'static str> {
        Self::from_rows(width, height, |row, dst| {
            dst.write(0, &source(row)[..width])
        })
    }
    pub(crate) fn prepare(
        pixels: &[u32],
        stride: usize,
        x: usize,
        y: usize,
        width: usize,
        height: usize,
    ) -> Result<Self, &'static str> {
        if stride == 0
            || x.saturating_add(width) > stride
            || y.saturating_add(height) > pixels.len() / stride
        {
            return Err("The selection is outside the captured screen.");
        }
        Self::from_rows(width, height, |row, dst| {
            let start = (row + y) * stride + x;
            dst.write(0, &pixels[start..start + width]);
        })
    }

    pub(crate) fn regions<'a>(
        selection: Area,
        sources: impl IntoIterator<Item = (Area, &'a [u32])>,
    ) -> Result<Self, &'static str> {
        let (width, height) = dimensions(selection)?;
        let mut clips = Vec::new();
        for (area, src) in sources {
            let Some(clip) = area.intersection(selection) else {
                continue;
            };
            let (stride, rows) = dimensions(area)?;
            if rows > src.len() / stride {
                return Err("A display returned an incomplete image.");
            }
            clips.push((clip, area, stride, src));
        }
        if clips.is_empty() {
            return Err("The selected area is outside the displays.");
        }
        // Visit adjacent displays from left to right, avoiding a redundant black
        // fill. For mirrored or overlapping outputs preserve last source wins.
        if clips
            .iter()
            .enumerate()
            .all(|(i, a)| clips[..i].iter().all(|b| a.0.intersection(b.0).is_none()))
        {
            clips.sort_unstable_by_key(|c| c.0.x);
        }
        Self::from_rows(width, height, |row, dst| {
            let y = selection.y + row as i32;
            for &(clip, area, stride, src) in &clips {
                if y >= clip.y && y < clip.bottom {
                    let start = (y - area.y) as usize * stride + (clip.x - area.x) as usize;
                    dst.write(
                        (clip.x - selection.x) as usize,
                        &src[start..start + clip.width() as usize],
                    );
                }
            }
        })
    }

    // There is no second desktop-sized allocation. Initialise every output
    // pixel in place and only clear actual gaps and any allocator padding.
    fn from_rows(
        width: usize,
        height: usize,
        mut render: impl FnMut(usize, &mut Row<'_>),
    ) -> Result<Self, &'static str> {
        let bytes = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(size_of::<u32>()))
            .filter(|&n| n > 0 && n <= u32::MAX as usize)
            .ok_or("Invalid clipboard image dimensions.")?;
        let size = bytes
            .checked_add(size_of::<BITMAPINFOHEADER>())
            .filter(|&n| n <= isize::MAX as usize)
            .ok_or("The selection is too large for the clipboard.")?;
        let mem = unsafe { GlobalAlloc(GMEM_MOVEABLE, size) };
        if mem.is_null() {
            return Err("There is not enough memory to copy this snip.");
        }
        let dib = Self(mem);
        let lock = dib.lock()?;
        let allocated = unsafe { GlobalSize(dib.0) };
        if allocated < size || allocated > isize::MAX as usize {
            return Err("Invalid clipboard allocation.");
        }
        // GlobalLock gives an aligned address and the 40 byte header has no padding.
        // The positive height describes the bottom up rows emitted below.
        let out = unsafe {
            lock.header.write(BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: height as i32,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: bytes as u32,
                ..Default::default()
            });
            lock.header
                .cast::<u8>()
                .add(size)
                .write_bytes(0, allocated - size);
            slice::from_raw_parts_mut(
                lock.header.add(1).cast::<MaybeUninit<u32>>(),
                width * height,
            )
        };
        for (index, pixels) in (0..height).rev().zip(out.chunks_exact_mut(width)) {
            let mut row = Row { pixels, written: 0 };
            render(index, &mut row);
            row.fill_until(width);
        }
        drop(lock);
        Ok(dib)
    }

    // Only from_rows creates DIBs. Its positive height means bottom row first.
    pub(crate) fn to_image(&self) -> Result<crate::image::Image, &'static str> {
        Self::image_from_lock(&self.lock()?)
    }

    fn image_from_lock(lock: &Lock<'_>) -> Result<crate::image::Image, &'static str> {
        let (width, height, rows) = unsafe {
            let h = &*lock.header;
            let rows =
                slice::from_raw_parts(lock.header.add(1).cast::<u32>(), h.biSizeImage as usize / 4);
            (h.biWidth as usize, h.biHeight as usize, rows)
        };
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(rows.len())
            .map_err(|_| "Not enough memory for this image.")?;
        for line in rows.rchunks_exact(width) {
            pixels.extend_from_slice(line);
        }
        Ok(crate::image::Image {
            width,
            height,
            pixels,
        })
    }

    pub(crate) unsafe fn publish(
        self,
        hwnd: HWND,
    ) -> Result<Option<Arc<crate::image::Image>>, &'static str> {
        if hwnd.is_null() {
            return Err("The clipboard owner window is unavailable.");
        }
        #[cfg(test)]
        if crate::overlay::background::ACTIVE.get() {
            crate::overlay::background::store(self);
            return Ok(None);
        }
        #[cfg(test)]
        {
            let locked = self.lock()?;
            let header = &*locked.header;
            let words = slice::from_raw_parts(
                locked.header.add(1).cast::<u32>(),
                header.biSizeImage as usize / 4,
            );
            crate::overlay::workflow::check_fixture(
                words,
                header.biWidth as usize,
                header.biHeight as usize,
            );
            drop(locked);
            if crate::overlay::workflow::memory_only() {
                crate::overlay::workflow::store(self);
                return Ok(None);
            }
        }
        let save = crate::history::enabled().then(|| self.to_image().map(Arc::new));
        let clipboard = Clipboard::open(hwnd)?;
        #[cfg(test)]
        {
            let expected = EXPECTED_SEQUENCE.load(std::sync::atomic::Ordering::SeqCst);
            if windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() != expected {
                return Err("The clipboard changed during the test.");
            }
        }
        if EmptyClipboard() == 0 {
            return Err("Could not clear the clipboard.");
        }
        if SetClipboardData(CF_DIB.into(), self.0).is_null() {
            return Err("Windows could not put the snip on the clipboard.");
        }
        forget(self);
        clipboard.close()?;
        match save {
            Some(Ok(image)) => {
                crate::history::enqueue(image.clone());
                return Ok(Some(image));
            }
            Some(Err(_)) => crate::tray::history_failure(),
            None => {}
        }
        Ok(None)
    }
}

fn dimensions(area: Area) -> Result<(usize, usize), &'static str> {
    match (
        area.right.checked_sub(area.x),
        area.bottom.checked_sub(area.y),
    ) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Ok((w as usize, h as usize)),
        _ => Err("Invalid display dimensions."),
    }
}

struct Row<'a> {
    pixels: &'a mut [MaybeUninit<u32>],
    written: usize,
}
impl Row<'_> {
    fn fill_until(&mut self, end: usize) {
        if end > self.written {
            self.pixels[self.written..end].fill(MaybeUninit::new(0xff00_0000));
            self.written = end;
        }
    }
    fn write(&mut self, x: usize, src: &[u32]) {
        self.fill_until(x);
        let end = x + src.len();
        for (dst, &pixel) in self.pixels[x..end].iter_mut().zip(src) {
            dst.write(pixel | 0xff00_0000);
        }
        self.written = self.written.max(end);
    }
}

#[cfg(test)]
pub(super) static EXPECTED_SEQUENCE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
#[cfg(test)]
pub(super) static READY_TIME: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

struct Clipboard;
impl Clipboard {
    unsafe fn open(hwnd: HWND) -> Result<Self, &'static str> {
        if OpenClipboard(hwnd) != 0 {
            return Ok(Self);
        }
        // A reader often releases the clipboard within a scheduler turn. Only
        // sleep on sustained contention. Keep both attempt count and time bounded.
        let deadline = Instant::now() + Duration::from_millis(31);
        for delay in [0, 0, 1, 2, 4, 8, 16] {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            if delay == 0 {
                yield_now();
            } else {
                sleep(Duration::from_millis(delay).min(remaining));
            }
            if OpenClipboard(hwnd) != 0 {
                return Ok(Self);
            }
        }
        Err("The clipboard is busy. Try again.")
    }
    fn close(self) -> Result<(), &'static str> {
        if unsafe { CloseClipboard() } == 0 {
            return Err("Windows could not close the clipboard.");
        }
        #[cfg(test)]
        {
            let timestamp = Instant::now();
            *READY_TIME.lock().unwrap() = Some(timestamp);
        }
        forget(self);
        Ok(())
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

#[cfg(test)]
pub(crate) fn verified_image(dib: &Dib) -> Option<crate::image::Image> {
    let size = unsafe { GlobalSize(dib.0) };
    if size < size_of::<BITMAPINFOHEADER>() {
        return None;
    }
    let lock = dib.lock().ok()?;
    let header = unsafe { *lock.header };
    let width = usize::try_from(header.biWidth).ok()?;
    let height = usize::try_from(header.biHeight).ok()?;
    let count = width.checked_mul(height)?;
    if header.biSize as usize != size_of::<BITMAPINFOHEADER>()
        || !(1..=64_000_000).contains(&count)
        || header.biBitCount != 32
        || header.biPlanes != 1
        || header.biCompression != BI_RGB
        || count * 4 != header.biSizeImage as usize
        || count * 4 > size - size_of::<BITMAPINFOHEADER>()
    {
        return None;
    }
    Dib::image_from_lock(&lock).ok()
}

/// Publish a rectangular region of a top down BGRX image. All sizes and
/// coordinates, including `stride`, are in physical pixels.
///
/// # Safety
/// `hwnd` must be a live window owned by the caller on the current thread.
pub unsafe fn copy(
    hwnd: HWND,
    pixels: &[u32],
    stride: usize,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
) -> Result<(), &'static str> {
    Dib::prepare(pixels, stride, x, y, width, height)?
        .publish(hwnd)
        .map(|_| ())
}

/// Only replace the clipboard if the user has not copied something else
/// during recognition. Check the sequence while the clipboard is locked.
pub unsafe fn copy_text(owner: HWND, text: &str, sequence: u32) -> Result<(), &'static str> {
    if owner.is_null() || text.trim().is_empty() || text.contains('\0') {
        return Err("No usable text was found.");
    }
    let words = text.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let bytes = size_of_val(words.as_slice());
    let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes);
    if handle.is_null() {
        return Err("Could not allocate text for the clipboard.");
    }
    // Keep text out of the image type, whose methods assume a valid header.
    struct Text(HGLOBAL);
    impl Drop for Text {
        fn drop(&mut self) {
            unsafe {
                GlobalFree(self.0);
            }
        }
    }
    let allocation = Text(handle);
    let buffer = GlobalLock(handle).cast::<u16>();
    if buffer.is_null() {
        return Err("Could not prepare the clipboard text.");
    }
    std::ptr::copy_nonoverlapping(words.as_ptr(), buffer, words.len());
    GlobalUnlock(handle);
    let clipboard = Clipboard::open(owner)?;
    if GetClipboardSequenceNumber() != sequence {
        return Err("The clipboard changed during recognition. Your newer copy was preserved.");
    }
    if EmptyClipboard() == 0 || SetClipboardData(CF_UNICODETEXT.into(), handle).is_null() {
        return Err("Windows could not copy the text.");
    }
    forget(allocation);
    clipboard.close()
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cropped_dib_has_opaque_bottom_up_rows_and_skips_padding() {
        let src = [
            0, 0, 0, 0, 0, 0, 0x00112233, 0x80445566, 0x00778899, 0, 0, 0x01aabbcc, 0xffddeeff,
            0x00000000, 0,
        ];
        let dib = Dib::prepare(&src, 5, 1, 1, 3, 2).unwrap();
        let lock = dib.lock().unwrap();
        let h = unsafe { *lock.header };
        assert_eq!((h.biSize, h.biWidth, h.biHeight), (40, 3, 2));
        assert_eq!((h.biPlanes, h.biBitCount, h.biCompression), (1, 32, BI_RGB));
        assert_eq!(h.biSizeImage, 24);
        let words = unsafe { slice::from_raw_parts(lock.header.add(1).cast::<u32>(), 6) };
        assert_eq!(
            words,
            &[0xffaabbcc, 0xffddeeff, 0xff000000, 0xff112233, 0xff445566, 0xff778899]
        );
    }

    #[test]
    fn selections_return_to_top_down_order_for_edit_ocr_and_history() {
        let pixels = [1, 2, 3, 4, 5, 6];
        let image = Dib::prepare(&pixels, 3, 1, 0, 2, 2)
            .unwrap()
            .to_image()
            .unwrap();
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(image.pixels, [2, 3, 5, 6].map(|v| v | 0xff00_0000));
    }

    #[test]
    fn mapped_rows_cross_threads_without_padding_or_alpha_leaks() {
        let dib = std::thread::spawn(|| {
            let rows = [[1, 0x80ff2200, 55], [3, 4, 66]];
            Dib::scanlines(2, 2, |y| &rows[y]).unwrap()
        })
        .join()
        .unwrap();
        let lock = dib.lock().unwrap();
        let pixels = unsafe { slice::from_raw_parts(lock.header.add(1).cast::<u32>(), 4) };
        assert_eq!(pixels, &[0xff000003, 0xff000004, 0xff000001, 0xffff2200]);
    }

    #[test]
    fn preview_checks_bounds_and_uses_screen_order() {
        let dib = Dib::prepare(&[1, 2, 3, 4], 2, 0, 0, 2, 2).unwrap();
        assert_eq!(
            verified_image(&dib).unwrap().pixels,
            [1, 2, 3, 4].map(|x| x | 0xff00_0000)
        );
        unsafe {
            (*dib.lock().unwrap().header).biWidth = i32::MAX;
        }
        assert!(verified_image(&dib).is_none());
    }

    #[test]
    fn last_pixel_is_selectable() {
        let dib = Dib::prepare(&[0, 1, 2, 3], 2, 1, 1, 1, 1).unwrap();
        let lock = dib.lock().unwrap();
        assert_eq!(unsafe { *lock.header.add(1).cast::<u32>() }, 0xff000003);
    }

    #[test]
    fn rejects_empty_out_of_bounds_and_overflowing_regions() {
        let pixels = [0; 4];
        for (stride, x, y, w, h) in [
            (0, 0, 0, 1, 1),
            (2, 0, 0, 0, 1),
            (2, 0, 0, 1, 0),
            (2, 1, 0, 2, 1),
            (2, 0, 1, 1, 2),
            (2, usize::MAX, 0, 1, 1),
            (2, 0, 1, 1, usize::MAX),
            (usize::MAX, 0, 0, 1, 1),
        ] {
            assert!(Dib::prepare(&pixels, stride, x, y, w, h).is_err());
        }
    }

    #[test]
    fn join_with_offset_and_gap() {
        let a = Area::between((-3, 1), (0, 3));
        let b = Area::between((0, 0), (2, 3));
        let dst = Area::between((-2, 0), (1, 3));
        let dib = Dib::regions(
            dst,
            [(b, &[7, 8, 9, 10, 11, 12][..]), (a, &[1, 2, 3, 4, 5, 6])],
        )
        .unwrap();
        let lock = dib.lock().unwrap();
        let words = unsafe { slice::from_raw_parts(lock.header.add(1).cast::<u32>(), 9) };
        assert_eq!(
            words,
            &[5, 6, 11, 2, 3, 9, 0, 0, 7].map(|v| v | 0xff00_0000)
        );
    }
    #[test]
    fn gaps_and_overlaps_have_deterministic_colours() {
        let dst = Area::between((-2, -1), (4, 1));
        let a = Area::between((0, 0), (3, 1));
        let b = Area::between((-1, 0), (2, 1));
        let dib = Dib::regions(dst, [(a, &[1, 2, 3][..]), (b, &[4, 5, 6])]).unwrap();
        let lock = dib.lock().unwrap();
        let words = unsafe { slice::from_raw_parts(lock.header.add(1).cast::<u32>(), 12) };
        assert_eq!(
            words,
            &[0, 4, 5, 6, 3, 0, 0, 0, 0, 0, 0, 0].map(|v| v | 0xff00_0000)
        );
    }
    #[test]
    fn rejects_invalid_regions_before_allocation() {
        let dst = Area::between((0, 0), (2, 2));
        let huge = Area::between((i32::MIN, 0), (i32::MAX, 1));
        assert!(Dib::regions(dst, []).is_err());
        assert!(Dib::regions(dst, [(dst, &[1, 2, 3][..])]).is_err());
        assert!(Dib::regions(huge, [(dst, &[1; 4][..])]).is_err());
        assert!(Dib::regions(dst, [(huge, &[1; 4][..])]).is_err());
        assert!(Dib::regions(dst, [(dst.translated(2, 2), &[1; 4][..])]).is_err());
        assert!(Dib::from_rows(usize::MAX, usize::MAX, |_, _| {}).is_err());
    }
    #[test]
    #[ignore = "Synthetic DIB timings. Run in release mode with --nocapture."]
    fn bench_dib_prepare() {
        use std::hint::black_box;
        for (w, h) in [(800, 500), (3840, 2160)] {
            let src: Vec<_> = (0..w * h)
                .map(|p| (p as u32).wrapping_mul(2654435761))
                .collect();
            let mut single = Vec::new();
            let mut joined = Vec::new();
            let left = Area::between((0, 0), ((w / 2) as i32, h as i32));
            let right = left.translated(left.width(), 0);
            let all = Area::between((0, 0), (w as i32, h as i32));
            for i in 0..35 {
                let start = Instant::now();
                let dib = black_box(Dib::prepare(black_box(&src), w, 0, 0, w, h).unwrap());
                if i >= 4 {
                    single.push(start.elapsed())
                }
                drop(dib);
                let (l, r) = src.split_at(w * h / 2);
                let start = Instant::now();
                let dib = black_box(Dib::regions(all, black_box([(left, l), (right, r)])).unwrap());
                if i >= 4 {
                    joined.push(start.elapsed())
                }
                drop(dib);
            }
            single.sort_unstable();
            joined.sort_unstable();
            println!(
                "{w}x{h}, 31 trial median: one source {:?}, two sources {:?}",
                single[15], joined[15]
            );
        }
    }
}
