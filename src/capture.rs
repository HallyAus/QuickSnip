//! Only acquire pixels on demand. No screen recording and no capture timer.
use crate::{after_copy::Source, area::Area, clipboard, gpu};
use std::{
    mem::MaybeUninit,
    ptr::{null, null_mut},
    slice,
};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*};

type Result<T> = std::result::Result<T, &'static str>;

pub fn displays() -> Result<Vec<Area>> {
    unsafe extern "system" fn collect(_: HMONITOR, _: HDC, r: *mut RECT, data: LPARAM) -> i32 {
        let r = *r;
        (*(data as *mut Vec<Area>)).push(Area::between((r.left, r.top), (r.right, r.bottom)));
        1
    }
    let mut list = Vec::<Area>::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            &mut list as *mut _ as isize,
        )
    };
    if ok == 0 || list.is_empty() {
        return Err("Windows could not find an active display.");
    }
    Ok(list)
}

// The bitmap is selected into one private DC. No simultaneous GDI and CPU writes.
struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    len: usize,
}
impl Surface {
    unsafe fn new(screen: HDC, area: Area) -> Result<Self> {
        let (width, height) = (area.width(), area.height());
        if width <= 0 || height <= 0 {
            return Err("Invalid display dimensions.");
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(screen);
        if dc.is_null() {
            return Err("Windows could not create a drawing context.");
        }
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            DeleteDC(dc);
            return Err("Could not allocate the capture surface.");
        }
        let old = SelectObject(dc, bitmap);
        if old.is_null() {
            DeleteObject(bitmap);
            DeleteDC(dc);
            return Err("Could not select the capture surface.");
        }
        Ok(Self {
            dc,
            bitmap,
            old,
            bits: bits.cast(),
            len: width as usize * height as usize,
        })
    }
    unsafe fn read(area: Area) -> Result<Surface> {
        #[cfg(test)]
        if crate::overlay::background::ACTIVE.get() {
            let mut surface = Self::new(null_mut(), area)?;
            for (i, p) in surface.storage().iter_mut().enumerate() {
                p.write(crate::overlay::background::pixel(area, i));
            }
            return Ok(surface);
        }
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return Err("The desktop is unavailable.");
        }
        let result = (|| {
            let image = Self::new(screen, area)?;
            if BitBlt(
                image.dc,
                0,
                0,
                area.width(),
                area.height(),
                screen,
                area.x,
                area.y,
                SRCCOPY | CAPTUREBLT,
            ) == 0
                || GdiFlush() == 0
            {
                return Err("Windows could not capture this desktop.");
            }
            Ok(image)
        })();
        ReleaseDC(null_mut(), screen);
        result
    }
    unsafe fn read_clips(clips: &[Area]) -> Result<Vec<Self>> {
        // Background tests select synthetic pixels through thread local state.
        // A new worker would lose that state and try to read the real desktop.
        #[cfg(test)]
        if crate::overlay::background::ACTIVE.get() {
            return clips.iter().map(|&clip| Self::read(clip)).collect();
        }
        std::thread::scope(|scope| {
            let jobs = clips
                .iter()
                .map(|&clip| scope.spawn(move || Self::read(clip)))
                .collect::<Vec<_>>();
            jobs.into_iter()
                .map(|job| job.join().map_err(|_| "The capture worker stopped.")?)
                .collect()
        })
    }
    fn pixels(&self) -> &[u32] {
        unsafe { slice::from_raw_parts(self.bits, self.len) }
    }
    fn storage(&mut self) -> &mut [MaybeUninit<u32>] {
        unsafe { slice::from_raw_parts_mut(self.bits.cast(), self.len) }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

pub struct Frame {
    pub area: Area,
    image: Surface,
    shade: Surface,
}
// Workers use a non-null screen DC and flush their GDI batch before returning
// exclusive ownership to the UI. Synthetic surfaces stay on the test thread.
unsafe impl Send for Surface {}
impl Frame {
    unsafe fn grab(area: Area, rx: std::sync::mpsc::Receiver<Vec<u32>>) -> Result<Self> {
        let image = match rx.recv_timeout(std::time::Duration::from_millis(90)) {
            Ok(pixels) => {
                let dc = GetDC(null_mut());
                if dc.is_null() {
                    return Err("The desktop is unavailable.");
                }
                let surface = Surface::new(dc, area);
                ReleaseDC(null_mut(), dc);
                let surface = surface?;
                if surface.len != pixels.len() {
                    return Err("The display changed during capture.");
                }
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), surface.bits, surface.len);
                #[cfg(test)]
                GPU_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                surface
            }
            Err(_) => Surface::read(area)?,
        };
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return Err("The desktop is unavailable.");
        }
        let result = (|| {
            let mut shade = Surface::new(screen, area)?;
            for (out, &pix) in shade.storage().iter_mut().zip(image.pixels()) {
                // Keep 5/8 brightness without mixing adjacent colour channels.
                out.write(((pix >> 1) & 0x007f7f7f) + ((pix >> 3) & 0x001f1f1f));
            }
            if GdiFlush() == 0 {
                return Err("Could not finish the display bitmap.");
            }
            Ok(Self { area, image, shade })
        })();
        ReleaseDC(null_mut(), screen);
        result
    }
    pub unsafe fn paint(&self, dc: HDC, dirty: Area, selection: Option<Area>) {
        let draw = |r: Area, src: HDC| {
            BitBlt(dc, r.x, r.y, r.width(), r.height(), src, r.x, r.y, SRCCOPY);
        };
        if let Some(s) = selection.and_then(|s| s.intersection(dirty)) {
            dirty.outside(s, |area| draw(area, self.shade.dc));
            draw(s, self.image.dc);
        } else {
            draw(dirty, self.shade.dc)
        }
    }
}

pub fn grab(areas: &[Area]) -> Result<Vec<Frame>> {
    #[cfg(test)]
    if crate::overlay::background::ACTIVE.get() {
        return Err("Desktop reads are disabled in background tests.");
    }
    std::thread::scope(|scope| {
        let jobs = areas
            .iter()
            .zip(gpu::freeze(areas))
            .map(|(&area, output)| scope.spawn(move || unsafe { Frame::grab(area, output) }))
            .collect::<Vec<_>>();
        jobs.into_iter()
            .map(|job| job.join().map_err(|_| "The capture worker stopped.")?)
            .collect()
    })
}

#[cfg(test)]
pub static GPU_FRAMES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn covered(selection: Area, clips: &[Area]) -> bool {
    let count = |a: &Area| i64::from(a.width()) * i64::from(a.height());
    clips.iter().map(count).sum::<i64>() == count(&selection)
        && clips
            .iter()
            .enumerate()
            .all(|(i, a)| clips[..i].iter().all(|b| a.intersection(*b).is_none()))
}

pub unsafe fn read_image(area: Area) -> Result<crate::image::Image> {
    let surface = Surface::read(area)?;
    Ok(crate::image::Image {
        width: area.width() as usize,
        height: area.height() as usize,
        pixels: surface.pixels().to_vec(),
    })
}

pub unsafe fn live_dib(
    a: Area,
    gpu: Option<gpu::Readback>,
    retain: bool,
    displays: impl Iterator<Item = Area>,
) -> Result<(clipboard::Dib, Option<Source>)> {
    if let Some(rx) = gpu {
        let (w, h) = (a.width() as usize, a.height() as usize);
        let timeout = std::time::Duration::from_millis(if w * h <= 2_000_000 { 5 } else { 16 });
        if let Ok(dib) = rx.dib.recv_timeout(timeout) {
            #[cfg(test)]
            GPU_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Ok((dib, rx.preview.map(Source::Gpu)));
        }
    }
    // Reads from the desktop DC serialize on some drivers. Use a single
    // read across abutting displays, and stitch only if there is a gap.
    let clips = displays
        .filter_map(|display| display.intersection(a))
        .collect::<Vec<_>>();
    if !covered(a, &clips) {
        let images = Surface::read_clips(&clips)?;
        return clipboard::Dib::regions(
            a,
            clips.into_iter().zip(images.iter().map(Surface::pixels)),
        )
        .map(|dib| (dib, None));
    }
    let image = Surface::read(a)?;
    let (w, h) = (a.width() as usize, a.height() as usize);
    let dib = clipboard::Dib::prepare(image.pixels(), w, 0, 0, w, h)?;
    let view = retain.then(|| {
        Source::Bitmap(Box::new(move || crate::image::Image {
            width: w,
            height: h,
            pixels: image.pixels().iter().map(|&p| p | 0xff00_0000).collect(),
        }))
    });
    Ok((dib, view))
}
pub fn frozen_dib(frames: &[&Frame], a: Area) -> Result<clipboard::Dib> {
    let (w, h) = (a.width() as usize, a.height() as usize);
    for f in frames {
        if f.area.intersection(a) == Some(a) {
            return clipboard::Dib::prepare(
                f.image.pixels(),
                f.area.width() as usize,
                (a.x - f.area.x) as usize,
                (a.y - f.area.y) as usize,
                w,
                h,
            );
        }
    }
    clipboard::Dib::regions(a, frames.iter().map(|f| (f.area, f.image.pixels())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn use_one_screen_read_for_contiguous_regions_only() {
        let selection = Area::between((-400, 100), (400, 600));
        let left = Area::between((-400, 100), (0, 600));
        let right = Area::between((0, 100), (400, 600));
        assert!(covered(selection, &[selection]));
        assert!(covered(selection, &[left, right]));
        assert!(!covered(selection, &[left, left]));
        assert!(!covered(
            selection,
            &[left, Area::between((0, 117), (400, 600))]
        ));
    }
}
