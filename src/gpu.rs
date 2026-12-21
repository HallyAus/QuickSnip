//! Direct3D devices are prepared off the UI thread. A duplication session is
//! scoped to one drag or one frozen snapshot. No capture loop runs at idle.
use crate::{area::Area, clipboard::Dib, image::Image};
use std::{
    cell::RefCell,
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::Interface,
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
};

struct Output {
    area: Area,
    rotation: i32,
    handle: IDXGIOutput1,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}

// Keep all DXGI and immediate context calls, including releases, on the
// same thread. A zero capacity channel rejects work when the device is busy.
struct Live {
    dib: mpsc::Sender<Dib>,
    preview: Option<mpsc::Sender<Image>>,
}
pub struct Readback {
    pub dib: Receiver<Dib>,
    pub preview: Option<Receiver<Image>>,
}
enum Target {
    Live(Live),
    Frozen(mpsc::Sender<Vec<u32>>),
}
pub struct Pending {
    area: Area,
    finish: SyncSender<(Area, Live)>,
}
enum Request {
    Drag(Area, Receiver<(Area, Live)>),
    Freeze(Vec<(Area, mpsc::Sender<Vec<u32>>)>),
}
thread_local! {static DEVICE: RefCell<Option<SyncSender<Request>>>=const{RefCell::new(None)};}

pub fn prepare() {
    let (tx, rx) = mpsc::sync_channel(0);
    DEVICE.replace(Some(tx));
    let _ = thread::Builder::new()
        .name("desktop capture".into())
        .spawn(move || {
            let outputs = unsafe { enumerate() };
            if outputs.is_empty() {
                return;
            }
            let start = |area| outputs.iter().find(|o| o.area == area)?.open();
            // A sleeping or inaccessible display may not present any desktop
            // frames. Avoid paying another timeout on each rapid retry.
            let mut next_freeze = Instant::now();
            while let Ok(request) = rx.recv() {
                match request {
                    Request::Drag(area, end) => {
                        // Give the compositor a chance to apply the overlay's
                        // capture exclusion without blocking the input thread.
                        if unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() } < 0 {
                            continue;
                        }
                        let Some(grab) = start(area) else { continue };
                        if let Ok((selection, tx)) = end.recv() {
                            grab.send(selection, Target::Live(tx), 0);
                        }
                    }
                    Request::Freeze(items) => {
                        if Instant::now() < next_freeze {
                            continue;
                        }
                        // Start every output first so the waits for first
                        // presentation overlap, then read them in order.
                        let jobs = items
                            .into_iter()
                            .filter_map(|(a, tx)| Some((start(a)?, a, tx)))
                            .collect::<Vec<_>>();
                        let deadline = Instant::now() + Duration::from_millis(40);
                        let mut any = false;
                        for (grab, area, tx) in jobs {
                            let ms = deadline
                                .saturating_duration_since(Instant::now())
                                .as_millis() as u32;
                            any |= grab.send(area, Target::Frozen(tx), ms);
                        }
                        if !any {
                            next_freeze = Instant::now() + Duration::from_secs(5);
                        }
                    }
                }
            }
        });
}
fn submit(req: Request) -> Option<()> {
    DEVICE.with_borrow(|s| s.as_ref()?.try_send(req).ok())
}
pub fn start(area: Area) -> Option<Pending> {
    let (finish, rx) = mpsc::sync_channel(0);
    submit(Request::Drag(area, rx))?;
    Some(Pending { area, finish })
}
impl Pending {
    pub fn request(self, selection: Area, preview: bool) -> Option<Readback> {
        if self.area.intersection(selection) != Some(selection) {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        let (sender, preview) = if preview {
            let (sender, preview) = mpsc::channel();
            (Some(sender), Some(preview))
        } else {
            (None, None)
        };
        self.finish
            .try_send((
                selection,
                Live {
                    dib: tx,
                    preview: sender,
                },
            ))
            .ok()?;
        Some(Readback { dib: rx, preview })
    }
}
pub fn freeze(areas: &[Area]) -> Vec<Receiver<Vec<u32>>> {
    let (jobs, receivers) = areas
        .iter()
        .map(|&area| {
            let (tx, rx) = mpsc::channel();
            ((area, tx), rx)
        })
        .unzip();
    submit(Request::Freeze(jobs));
    receivers
}

unsafe fn enumerate() -> Vec<Output> {
    use windows_sys::Win32::UI::HiDpi::*;
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let mut list = Vec::new();
    let Ok(factory): windows::core::Result<IDXGIFactory1> = CreateDXGIFactory1() else {
        return list;
    };
    for i in 0.. {
        let Ok(adapter) = factory.EnumAdapters1(i) else {
            break;
        };
        if adapter.EnumOutputs(0).is_err() {
            continue;
        }
        let (mut dev, mut ctx) = (None, None);
        if D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )
        .is_err()
        {
            continue;
        }
        let (Some(device), Some(context)) = (dev, ctx) else {
            continue;
        };

        for j in 0.. {
            let Ok(base) = adapter.EnumOutputs(j) else {
                break;
            };
            let Ok(desc) = base.GetDesc() else { continue };
            if !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            let Ok(handle) = base.cast::<IDXGIOutput1>() else {
                continue;
            };
            let r = desc.DesktopCoordinates;
            let area = Area::between((r.left, r.top), (r.right, r.bottom));
            list.push(Output {
                area,
                rotation: desc.Rotation.0,
                handle,
                device: device.clone(),
                context: context.clone(),
            });
        }
    }
    list
}

struct Grab<'a> {
    output: &'a Output,
    since: i64,
    duplication: IDXGIOutputDuplication,
}
impl Output {
    fn open(&self) -> Option<Grab<'_>> {
        let mut since = 0;
        unsafe { windows::Win32::System::Performance::QueryPerformanceCounter(&mut since) }.ok()?;
        let duplication = unsafe { self.handle.DuplicateOutput(&self.device) }.ok()?;
        Some(Grab {
            output: self,
            since,
            duplication,
        })
    }
}

// DXGI returns the original unrotated texture on portrait displays.
fn source_box(area: Area, selection: Area, rotation: i32) -> Option<Area> {
    if selection.empty() || area.intersection(selection) != Some(selection) {
        return None;
    }
    let a = selection.translated(-area.x, -area.y);
    let (w, h) = (area.width(), area.height());
    Some(match rotation {
        1 => a,
        2 => Area::between((a.y, w - a.right), (a.bottom, w - a.x)),
        3 => Area::between((w - a.right, h - a.bottom), (w - a.x, h - a.y)),
        4 => Area::between((h - a.bottom, a.x), (h - a.y, a.right)),
        _ => return None,
    })
}

struct Held<'a>(&'a IDXGIOutputDuplication);
impl Drop for Held<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

impl Grab<'_> {
    fn send(&self, area: Area, target: Target, wait_ms: u32) -> bool {
        let len = area.width() as usize * area.height() as usize;
        if len > 128 * 1024 * 1024 {
            return false;
        }
        unsafe { self.read_inner(area, target, wait_ms) }.is_some()
    }
    unsafe fn read_inner(&self, selection: Area, target: Target, wait_ms: u32) -> Option<()> {
        let out = &self.output;
        let rot = out.rotation;
        let src = source_box(out.area, selection, rot)?;
        let (w, h) = (src.width() as usize, src.height() as usize);
        let deadline = Instant::now() + Duration::from_millis(wait_ms.into());
        for _ in 0..4 {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource = None;
            let ms = deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u32;
            self.duplication
                .AcquireNextFrame(ms, &mut info, &mut resource)
                .ok()?;
            let _held = Held(&self.duplication);
            // Reject pointer-only notifications and any desktop image
            // predating this request. A still desktop may have no later presents.
            if info.LastPresentTime == 0 || info.LastPresentTime < self.since {
                continue;
            }
            let tex: ID3D11Texture2D = resource?.cast().ok()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let (sw, sh) = if rot == 2 || rot == 4 {
                (out.area.height(), out.area.width())
            } else {
                (out.area.width(), out.area.height())
            };
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                || desc.Width != sw as u32
                || desc.Height != sh as u32
                || desc.SampleDesc.Count != 1
            {
                return None;
            }
            let region = D3D11_BOX {
                left: src.x as u32,
                top: src.y as u32,
                right: src.right as u32,
                bottom: src.bottom as u32,
                front: 0,
                back: 1,
            };
            desc.Width = w as u32;
            desc.Height = h as u32;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            let mut stage = None;
            out.device
                .CreateTexture2D(&desc, None, Some(&mut stage))
                .ok()?;
            let stage = stage?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            {
                let ctx = &out.context;
                ctx.CopySubresourceRegion(&stage, 0, 0, 0, 0, &tex, 0, Some(&region));
                ctx.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .ok()?;
            }
            let valid = !mapped.pData.is_null()
                && mapped.RowPitch as usize >= w * 4
                && mapped.RowPitch % 4 == 0;
            let sent = valid && {
                // Do not read uninitialised driver padding at the end of rows.
                let row = |row: usize| {
                    let start = mapped
                        .pData
                        .cast::<u8>()
                        .add(row * mapped.RowPitch as usize);
                    std::slice::from_raw_parts(start.cast::<u32>(), w)
                };
                match target {
                    // Build the final bottom up clipboard allocation directly from
                    // the mapped rows while the UI thread hides the overlay.
                    Target::Live(tx) if rot == 1 => {
                        let sent =
                            Dib::scanlines(w, h, row).is_ok_and(|dib| tx.dib.send(dib).is_ok());
                        // Publish the DIB immediately. While it is being used by
                        // the UI thread, copy just the selected texels for our
                        // own view. No clipboard reopening or polling required.
                        if sent {
                            if let Some(view) = tx.preview {
                                let mut pixels = Vec::new();
                                if pixels.try_reserve_exact(w * h).is_ok() {
                                    for y in 0..h {
                                        pixels.extend_from_slice(row(y));
                                    }
                                    let _ = view.send(opaque(w, h, pixels));
                                }
                            }
                        }
                        sent
                    }
                    other => {
                        let mut pixels = vec![0; w * h];
                        transfer(&mut pixels, w, h, rot, row);
                        match other {
                            Target::Frozen(tx) => tx.send(pixels).is_ok(),
                            Target::Live(tx) => {
                                let (w, h) =
                                    (selection.width() as usize, selection.height() as usize);
                                let sent = Dib::prepare(&pixels, w, 0, 0, w, h)
                                    .is_ok_and(|dib| tx.dib.send(dib).is_ok());
                                if sent {
                                    if let Some(view) = tx.preview {
                                        let _ = view.send(opaque(w, h, pixels));
                                    }
                                }
                                sent
                            }
                        }
                    }
                }
            };
            out.context.Unmap(&stage, 0);
            return sent.then_some(());
        }
        None
    }
}

pub(crate) fn opaque(width: usize, height: usize, mut pixels: Vec<u32>) -> Image {
    for p in &mut pixels {
        *p |= 0xff000000;
    }
    Image {
        width,
        height,
        pixels,
    }
}

fn transfer<'a>(
    dst: &mut [u32],
    width: usize,
    height: usize,
    rotation: i32,
    source: impl Fn(usize) -> &'a [u32],
) {
    match rotation {
        1 => {
            for (y, row) in dst.chunks_exact_mut(width).enumerate() {
                row.copy_from_slice(source(y))
            }
        }
        3 => {
            for (y, row) in dst.chunks_exact_mut(width).rev().enumerate() {
                for (p, &s) in row.iter_mut().rev().zip(source(y)) {
                    *p = s;
                }
            }
        }
        _ => {
            // Tile across rows to keep the destination cache lines hot.
            for first in (0..height).step_by(32) {
                for col in (0..width).step_by(32) {
                    for y in first..(first + 32).min(height) {
                        let src = source(y);
                        for (x, &s) in src.iter().enumerate().skip(col).take(32) {
                            let pos = if rotation == 2 {
                                x * height + (height - 1 - y)
                            } else {
                                (width - 1 - x) * height + y
                            };
                            dst[pos] = s;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rotated_rect_and_padded_rows() {
        let bounds = Area::between((-3, 5), (0, 9));
        let rect = Area::between((-3, 6), (-1, 9));
        assert_eq!(
            source_box(bounds, rect, 2),
            Some(Area::between((1, 1), (4, 3)))
        );
        assert_eq!(
            source_box(bounds, rect, 4),
            Some(Area::between((0, 0), (3, 2)))
        );
        assert_eq!(
            source_box(bounds, rect, 3),
            Some(Area::between((1, 0), (3, 3)))
        );
        assert!(source_box(bounds, rect.grow(1), 1).is_none());
        let rows = [[1, 2, 3, 99], [4, 5, 6, 99]];
        for (rotation, expected) in [
            (1, [1, 2, 3, 4, 5, 6]),
            (2, [4, 1, 5, 2, 6, 3]),
            (3, [6, 5, 4, 3, 2, 1]),
            (4, [3, 6, 2, 5, 1, 4]),
        ] {
            let mut dst = [0; 6];
            transfer(&mut dst, 3, 2, rotation, |i| &rows[i][..3]);
            assert_eq!(dst, expected)
        }
    }
}
