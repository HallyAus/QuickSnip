//! Offscreen D3D11 only. No output duplication, swap chain or clipboard.
use super::*;
use crate::clipboard::verified_image;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;

const SIZE: (i32, i32) = (3840, 2160);
const WARM: usize = 4;
const COUNT: usize = 32;

struct Fixture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    vendor: u32,
    id: u32,
}

fn colour(index: u32) -> u32 {
    index.wrapping_mul(2654435761) ^ 0x6789_abcd
}

impl Fixture {
    unsafe fn new() -> Self {
        let (mut dev, mut ctx) = (None, None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )
        .expect("D3D11 hardware device required");
        let (device, context) = (dev.unwrap(), ctx.unwrap());
        let adapter = device
            .cast::<IDXGIDevice>()
            .unwrap()
            .GetAdapter()
            .unwrap()
            .GetDesc()
            .unwrap();
        let (w, h) = (SIZE.0 as u32, SIZE.1 as u32);
        let pixels: Vec<_> = (0..w * h).map(colour).collect();
        let spec = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: w * 4,
            SysMemSlicePitch: 0,
        };
        let mut tex = None;
        device
            .CreateTexture2D(&spec, Some(&data), Some(&mut tex))
            .unwrap();
        Self {
            device,
            context,
            texture: tex.unwrap(),
            vendor: adapter.VendorId,
            id: adapter.DeviceId,
        }
    }

    fn read<R>(
        &self,
        stage: &mut Staging,
        area: Area,
        consume: impl FnOnce(&Mapped<'_>) -> R,
    ) -> R {
        // All resources belong to the same device and thread.
        unsafe {
            stage.read(
                &self.device,
                &self.context,
                &self.texture,
                SIZE,
                area,
                consume,
            )
        }
        .expect("D3D11 readback")
    }
}

fn check(image: &Image, area: Area, rot: i32) {
    let (w, h) = (area.width() as usize, area.height() as usize);
    let dims = if rot == 2 || rot == 4 { (h, w) } else { (w, h) };
    assert_eq!((image.width, image.height), dims);
    assert_eq!(image.pixels.len(), w * h);
    for y in 0..h {
        let base = (y + area.y as usize) * SIZE.0 as usize + area.x as usize;
        for x in 0..w {
            let pos = match rot {
                1 => y * w + x,
                2 => x * h + (h - y - 1),
                3 => (h - y - 1) * w + (w - x - 1),
                4 => (w - x - 1) * h + y,
                _ => unreachable!(),
            };
            assert_eq!(
                image.pixels[pos],
                colour((base + x) as u32) | 0xff00_0000,
                "pixel {x},{y}"
            );
        }
    }
}

#[derive(Default)]
struct Timings {
    fresh: Vec<u128>,
    reuse: Vec<u128>,
    preview: Vec<u128>,
    previous: Vec<u128>,
    allocations: usize,
    additional: usize,
}

fn samples(gpu: &Fixture, size: (i32, i32)) -> Timings {
    let mut cache = Staging::default();
    let mut times = Timings::default();
    for i in 0..WARM + COUNT {
        let delta = if size == SIZE { 0 } else { 7 + i as i32 * 13 };
        let area = Area::between((0, 0), size).translated(delta, delta / 2);
        // Alternate order so neither implementation always goes first.
        for reuse in [i % 2 == 0, i % 2 != 0] {
            let mut scratch = Staging::default();
            let stage = if reuse { &mut cache } else { &mut scratch };
            let before = stage.allocations;
            let start = Instant::now();
            let dib = gpu.read(stage, area, packed).unwrap();
            let ns = start.elapsed().as_nanos();
            if i >= WARM {
                if reuse {
                    times.reuse.push(ns);
                    times.additional += stage.allocations - before;
                } else {
                    times.fresh.push(ns);
                    times.allocations += stage.allocations - before;
                }
            }
            // Only the privately owned DIB is decoded, outside the timer.
            if i == 0 || i == WARM + COUNT - 1 {
                check(&verified_image(&dib).unwrap(), area, 1);
            }
        }
        for previous in [i % 2 == 0, i % 2 != 0] {
            let (image, ns) = gpu.read(&mut cache, area, |mapped| {
                let start = Instant::now();
                let image = if previous {
                    // 0.4.0 copied all selected rows, then set opacity.
                    let (w, h) = (mapped.width, mapped.height);
                    let mut pixels = Vec::new();
                    pixels.try_reserve_exact(w * h).unwrap();
                    for y in 0..h {
                        pixels.extend_from_slice(mapped.row(y));
                    }
                    opaque(w, h, pixels)
                } else {
                    preview(mapped).unwrap()
                };
                (image, start.elapsed().as_nanos())
            });
            if i >= WARM {
                if previous {
                    times.previous.push(ns);
                } else {
                    times.preview.push(ns);
                }
            }
            if i == 0 || i == WARM + COUNT - 1 {
                check(&image, area, 1);
            }
        }
    }
    assert_eq!(cache.allocations, 1);
    // Force odd widths and offsets after a larger image to detect stale
    // pixels, driver pitch errors and changes in rotation or channel order.
    let deadline = cache.deadline().unwrap();
    for w in [1, 7, 123, 799, 65, 31] {
        let area = Area::between((301, 205), (301 + w, 246));
        for rot in 1..=4 {
            let (dib, rx) = mpsc::channel();
            let (send, view) = crate::after_copy::preview_channel(std::ptr::null_mut());
            let target = Target::Live(Live {
                dib,
                preview: Some(send),
            });
            assert!(gpu.read(&mut cache, area, |m| deliver(m, rot, target)));
            check(&verified_image(&rx.try_recv().unwrap()).unwrap(), area, rot);
            check(&view.try_recv().unwrap(), area, rot);
        }
    }
    assert_eq!(cache.allocations, 1);
    assert_eq!(cache.deadline(), Some(deadline));
    // Advance only the cache deadline. Never sleep just to test eviction.
    cache.expire();
    let (sender, rx) = mpsc::channel();
    sender.send(7).unwrap();
    assert_eq!(cache.wait(&rx), Some(7));
    assert!(cache.deadline().is_none());
    for (i, w) in [1, 13, 101].into_iter().enumerate() {
        let region = Area::between((700, 300), (700 + w, 400));
        let image = gpu.read(&mut cache, region, preview).unwrap();
        check(&image, region, 1);
        assert_eq!(cache.allocations, i + 2);
    }
    times
}

fn portrait(gpu: &Fixture) -> Vec<u128> {
    let mut stage = Staging::default();
    let area = Area::between((23, 11), (1303, 731));
    let mut times = Vec::new();
    for i in 0..WARM + COUNT {
        let (dib, rx) = mpsc::channel();
        let target = Target::Live(Live { dib, preview: None });
        let start = Instant::now();
        assert!(gpu.read(&mut stage, area, |m| deliver(m, 2, target)));
        let result = rx.try_recv().unwrap();
        let ns = start.elapsed().as_nanos();
        if i >= WARM {
            times.push(ns);
        }
        if i == 0 || i == WARM + COUNT - 1 {
            check(&verified_image(&result).unwrap(), area, 2);
        }
    }
    assert_eq!(stage.allocations, 1);
    times
}

#[test]
#[ignore = "Run with tools/perf.py on a Windows PC with D3D11 hardware"]
fn background_gpu() {
    let gpu = unsafe { Fixture::new() };
    let small = samples(&gpu, (800, 500));
    let large = samples(&gpu, SIZE);
    let rotated = portrait(&gpu);
    println!(
        concat!(
            "\nGPU_METRICS {{\"vendor\":{},\"device\":{},\"samples_ns\":{{",
            "\"fresh_800x500\":{:?},\"reuse_800x500\":{:?},\"preview_800x500\":{:?},",
            "\"previous_preview_800x500\":{:?},\"previous_preview_4k\":{:?},",
            "\"fresh_4k\":{:?},\"reuse_4k\":{:?},\"preview_4k\":{:?},\"portrait\":{:?}}},",
            "\"allocations\":{{\"fresh\":{},\"reuse\":{}}}}}"
        ),
        gpu.vendor,
        gpu.id,
        small.fresh,
        small.reuse,
        small.preview,
        small.previous,
        large.previous,
        large.fresh,
        large.reuse,
        large.preview,
        rotated,
        small.allocations + large.allocations,
        small.additional + large.additional
    );
}
