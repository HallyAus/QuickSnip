//! Local Windows OCR. Called only on a dedicated worker for a requested selection.
use crate::image::Image;
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

const UNAVAILABLE: &str = "Windows text recognition is unavailable on this PC.";
const LANGUAGE: &str = "Install a Windows OCR language pack to copy text from snips.";
const TOO_LARGE: &str = "This selection is too large for Windows OCR. Select a smaller area.";
const FAILED: &str = "Windows could not recognise text in this snip.";
const EMPTY: &str = "No text found. Try a closer selection or larger text.";

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // The guard is created after a successful RoInitialize on this thread,
        // before the engine, bitmap and recognition results.
        unsafe { RoUninitialize() };
    }
}

pub fn recognize(image: &Image) -> Result<String, &'static str> {
    let Image {
        width,
        height,
        pixels,
    } = image;
    if *width == 0 || *height == 0 || width.checked_mul(*height) != Some(pixels.len()) {
        return Err("Invalid image dimensions for text recognition.");
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| UNAVAILABLE)?;
    let _apartment = Apartment;
    let limit = OcrEngine::MaxImageDimension().map_err(|_| UNAVAILABLE)? as usize;
    if *width > limit || *height > limit || pixels.len() > u32::MAX as usize {
        return Err(TOO_LARGE);
    }

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .or_else(|_| {
            let first = OcrEngine::AvailableRecognizerLanguages()?.GetAt(0)?;
            OcrEngine::TryCreateFromLanguage(&first)
        })
        .map_err(|_| LANGUAGE)?;
    let bitmap = bitmap(image).map_err(|_| FAILED)?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .and_then(|operation| operation.join())
        .map_err(|_| FAILED)?;

    // OcrResult.Text collapses line boundaries. Preserve them for pasting
    // addresses, code, and multiple lines into native Windows applications.
    let lines = result.Lines().map_err(|_| FAILED)?;
    let mut text = String::new();
    for i in 0..lines.Size().map_err(|_| FAILED)? {
        let line = lines
            .GetAt(i)
            .and_then(|line| line.Text())
            .map_err(|_| FAILED)?
            .to_string_lossy();
        if line.trim().is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push_str("\r\n");
        }
        text.push_str(line.trim());
    }
    if text.is_empty() {
        return Err(EMPTY);
    }
    Ok(text)
}

// The 32 bit desktop pixels can have either zero or opaque alpha. Ignore it
// and pass one byte per pixel through the WinRT buffer instead of four.
fn gray(pixel: u32) -> u8 {
    let r = (pixel >> 16) & 255;
    let g = (pixel >> 8) & 255;
    let b = pixel & 255;
    ((77 * r + 150 * g + 29 * b + 128) >> 8) as u8
}

fn bitmap(image: &Image) -> windows::core::Result<SoftwareBitmap> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(&image.pixels.iter().copied().map(gray).collect::<Vec<_>>())?;
    SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Gray8,
        image.width as i32,
        image.height as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::{core::w, Win32::Graphics::Gdi::*};

    #[test]
    fn desktop_alpha_does_not_change_luminance() {
        assert_eq!(gray(0), 0);
        assert_eq!(gray(0x00ff_ffff), 255);
        assert_eq!(gray(0x80ff_0000), 77);
        assert_eq!(gray(0x1234_5678), gray(0xff34_5678));
    }

    #[test]
    fn rejects_missing_or_overflowing_pixels() {
        for (width, height) in [(0, 5), (4, 2), (usize::MAX, 2)] {
            let image = Image {
                width,
                height,
                pixels: Vec::new(),
            };
            assert!(recognize(&image).is_err());
        }
    }

    // A memory DC only. The test never reads the screen, system clipboard or files.
    fn fixture() -> Image {
        let (width, height) = (563, 180);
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
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bmp.is_null() && !bits.is_null());
            let old = SelectObject(dc, bmp);
            let font = CreateFontW(
                -40,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                w!("Segoe UI"),
            );
            assert!(!font.is_null());
            let old_font = SelectObject(dc, font);
            assert_ne!(PatBlt(dc, 0, 0, width, height, WHITENESS), 0);
            for (y, line) in [(20, "Blue mountain"), (92, "River valley")] {
                let words: Vec<_> = line.encode_utf16().collect();
                assert_ne!(TextOutW(dc, 25, y, words.as_ptr(), words.len() as i32), 0);
            }
            assert_ne!(GdiFlush(), 0);
            let pixels =
                std::slice::from_raw_parts(bits.cast::<u32>(), (width * height) as usize).to_vec();
            SelectObject(dc, old_font);
            SelectObject(dc, old);
            DeleteObject(font);
            DeleteObject(bmp);
            DeleteDC(dc);
            Image {
                width: width as usize,
                height: height as usize,
                pixels,
            }
        }
    }

    #[test]
    #[ignore = "Uses the installed Windows OCR engine and an English OCR language pack"]
    fn windows_engine_reads_two_lines_from_memory() {
        let mut image = fixture();
        let start = std::time::Instant::now();
        let text = recognize(&image).expect("Windows OCR");
        println!("Windows OCR took {:?}", start.elapsed());
        assert_eq!(text.to_lowercase(), "blue mountain\r\nriver valley");
        image.pixels.fill(0xff_ff_ff_ff);
        assert_eq!(recognize(&image), Err(EMPTY));
    }
}
