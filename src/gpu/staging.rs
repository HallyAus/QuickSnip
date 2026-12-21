//! One scratch texture for the capture worker, across all outputs. Never
//! retain the frame supplied by DXGI, a duplication interface or a mapping.
use super::*;
use std::ptr::NonNull;

const IDLE: Duration = Duration::from_secs(5);
const MAX_PIXELS: usize = 4096 * 2160;

struct Slot {
    device: ID3D11Device,
    texture: ID3D11Texture2D,
    width: usize,
    height: usize,
    expires: Instant,
}

#[derive(Default)]
pub(super) struct Staging {
    slot: Option<Slot>,
    #[cfg(test)]
    pub(super) allocations: usize,
}

impl Staging {
    // Release the temporary storage once, then sleep indefinitely. No timer
    // runs when the worker is idle with no cached texture.
    pub(super) fn wait<T>(&mut self, rx: &Receiver<T>) -> Option<T> {
        if let Some(slot) = &self.slot {
            let remaining = slot.expires.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                match rx.recv_timeout(remaining) {
                    Ok(message) => return Some(message),
                    Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            self.slot = None;
        }
        rx.recv().ok()
    }

    #[cfg(test)]
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.slot.as_ref().map(|s| s.expires)
    }
    #[cfg(test)]
    pub(super) fn expire(&mut self) {
        self.slot.as_mut().unwrap().expires = Instant::now();
    }

    // The supplied source must belong to this device and be a single
    // sample BGRA8 texture. Check the actual dimensions before submitting
    // a copy. A failed Map drops the slot instead of exposing stale pixels.
    pub(super) unsafe fn read<R>(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        source: &ID3D11Texture2D,
        dimensions: (i32, i32),
        region: Area,
        consume: impl FnOnce(&Mapped<'_>) -> R,
    ) -> Option<R> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        source.GetDesc(&mut desc);
        if (desc.Width as i32, desc.Height as i32) != dimensions || !valid(&desc, region) {
            return None;
        }
        let (width, height) = (region.width() as usize, region.height() as usize);
        let mut slot = match self.slot.take().filter(|s| {
            s.device == *device
                && s.width >= width
                && s.height >= height
                && s.expires > Instant::now()
        }) {
            Some(s) => s,
            None => {
                let spec = D3D11_TEXTURE2D_DESC {
                    Width: width as u32,
                    Height: height as u32,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..Default::default()
                };
                let mut texture = None;
                device
                    .CreateTexture2D(&spec, None, Some(&mut texture))
                    .ok()?;
                #[cfg(test)]
                {
                    self.allocations += 1;
                }
                Slot {
                    device: device.clone(),
                    texture: texture?,
                    width,
                    height,
                    expires: Instant::now(),
                }
            }
        };
        let src = D3D11_BOX {
            left: region.x as u32,
            top: region.y as u32,
            front: 0,
            right: region.right as u32,
            bottom: region.bottom as u32,
            back: 1,
        };
        context.CopySubresourceRegion(&slot.texture, 0, 0, 0, 0, source, 0, Some(&src));
        let mut data = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&slot.texture, 0, D3D11_MAP_READ, 0, Some(&mut data))
            .ok()?;
        let guard = Unmap(context, &slot.texture);
        let pitch = data.RowPitch as usize;
        let ptr = NonNull::new(data.pData.cast::<u32>())?;
        if !ptr.as_ptr().is_aligned()
            || !pitch.is_multiple_of(4)
            || pitch < width * 4
            || pitch.checked_mul(height)? > isize::MAX as usize
        {
            return None;
        }
        let result = consume(&Mapped {
            _guard: &guard,
            ptr,
            stride: pitch / 4,
            width,
            height,
        });
        drop(guard);
        if width * height <= MAX_PIXELS {
            // A partial write must never extend the lifetime of pixels
            // left over from an earlier, larger selection.
            if (width, height) == (slot.width, slot.height) {
                slot.expires = Instant::now() + IDLE;
            }
            self.slot = Some(slot);
        }
        Some(result)
    }
}

fn valid(desc: &D3D11_TEXTURE2D_DESC, area: Area) -> bool {
    desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
        && desc.SampleDesc.Count == 1
        && area.x >= 0
        && area.y >= 0
        && !area.empty()
        && area.right as u32 <= desc.Width
        && area.bottom as u32 <= desc.Height
}

struct Unmap<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
impl Drop for Unmap<'_> {
    fn drop(&mut self) {
        unsafe {
            self.0.Unmap(self.1, 0);
        }
    }
}

pub(super) struct Mapped<'a> {
    _guard: &'a Unmap<'a>,
    ptr: NonNull<u32>,
    stride: usize,
    pub(super) width: usize,
    pub(super) height: usize,
}
impl Mapped<'_> {
    pub(super) fn row(&self, y: usize) -> &[u32] {
        assert!(y < self.height);
        // The mapped allocation outlives this borrow. Only the top-left
        // rectangle was overwritten. Never include old texels or padding.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr().add(y * self.stride), self.width) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_copy_cannot_reveal_a_previous_region() {
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: 800,
            Height: 500,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        let bounds = Area::between((0, 0), (800, 500));
        assert!(valid(&desc, bounds));
        for region in [
            bounds.grow(1),
            bounds.translated(-1, 0),
            bounds.translated(0, 1),
            Area::between((0, 0), (0, 1)),
        ] {
            assert!(!valid(&desc, region));
        }
        desc.SampleDesc.Count = 2;
        assert!(!valid(&desc, bounds));
        desc.SampleDesc.Count = 1;
        desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
        assert!(!valid(&desc, bounds));
    }
}
