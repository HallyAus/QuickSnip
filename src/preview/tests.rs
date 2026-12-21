use super::*;

#[test]
fn scaled_card_stays_inside_work_area_and_controls_do_not_overlap() {
    let work = Area::between((-1920, -160), (0, 864));
    for dpi in [96, 120, 144, 192, 240, 384] {
        let l = Layout::new(work, dpi);
        assert_eq!(work.intersection(l.frame), Some(l.frame));
        assert_eq!(work.right - l.frame.right, l.px(16));
        assert_eq!(work.bottom - l.frame.bottom, l.px(16));
        let controls = [
            (l.close, Action::Close),
            (l.image, Action::Image),
            (l.buttons[0], Action::Edit),
            (l.buttons[1], Action::Pin),
            (l.buttons[2], Action::Save),
        ];
        for (index, (r, action)) in controls.iter().enumerate() {
            assert_eq!(
                l.hit((r.x + r.width() / 2, r.y + r.height() / 2)),
                Some(*action)
            );
            assert!(controls[..index]
                .iter()
                .all(|(other, _)| r.intersection(*other).is_none()));
        }
        assert_eq!(l.hit((0, 0)), None);
    }
}

#[test]
fn fit_keeps_whole_portrait_panorama_and_small_images_centered() {
    let b = Area::between((14, 48), (338, 216));
    for (w, h) in [
        (1, 1),
        (3840, 2160),
        (4320, 8192),
        (80, 400_000),
        (400_000, 80),
    ] {
        let target = paint::fit(b, w, h);
        assert_eq!(b.intersection(target), Some(target));
        assert!((target.x + target.right - b.x - b.right).abs() <= 1);
        assert!((target.y + target.bottom - b.y - b.bottom).abs() <= 1);
        assert!(
            (target.width() * h as i32 - target.height() * w as i32).unsigned_abs() as usize
                <= w.max(h)
        );
    }
}

// Synthetic pixels only. Nothing is read from the desktop or the clipboard.
fn pattern() -> Arc<Image> {
    let (width, height) = (1200, 628);
    let pixels = (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            if y < 85 {
                0xff234c6c
            } else if x < 214 {
                0xffe1e9f1
            } else if y > 550 {
                0xffdee9f0
            } else if x > 270 && x < 1110 && x % 84 < 57 && y > 475 - x / 4 {
                0xff008a83
            } else {
                0xfffbfcff
            }
        })
        .collect();
    Arc::new(Image {
        width,
        height,
        pixels,
    })
}

#[test]
#[ignore = "Uses a hidden Win32 popup and synthetic image only"]
fn hidden_preview() {
    unsafe {
        assert!(register() || GetLastError() == ERROR_CLASS_ALREADY_EXISTS);
        let image = pattern();
        show(image.clone()).unwrap();
        let first = CURRENT.with_borrow(|v| v.as_ref().unwrap().hwnd);
        assert_eq!(IsWindowVisible(first), 0);
        assert_ne!(
            GetWindowLongPtrW(first, GWL_EXSTYLE) & WS_EX_NOACTIVATE as isize,
            0
        );
        assert_eq!(
            SendMessageW(first, WM_MOUSEACTIVATE, 0, 0),
            MA_NOACTIVATE as isize
        );
        show(image.clone()).unwrap();
        assert_eq!(Arc::strong_count(&image), 2);
        let card = CURRENT.with_borrow(Clone::clone).unwrap();
        let r = card.layout.frame;
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: r.width(),
                biHeight: -r.height(),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut ptr = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
        assert!(!bitmap.is_null() && !ptr.is_null());
        let old = SelectObject(dc, bitmap);
        paint::render(dc, &card, r.translated(-r.x, -r.y).rect());
        assert_ne!(GdiFlush(), 0);
        let pixels =
            std::slice::from_raw_parts(ptr.cast::<u32>(), (r.width() * r.height()) as usize);
        assert!(pixels.iter().any(|p| p & 0xffffff == 0x61ead0));
        assert!(pixels.iter().any(|p| p & 0xffffff == 0x008a83));
        if std::env::var_os("QUICKSNIP_RENDER_PREVIEW").is_some() {
            let file = std::fs::File::create("target/preview-test.png").unwrap();
            let mut encoder = png::Encoder::new(file, r.width() as u32, r.height() as u32);
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder.write_header().unwrap();
            let rgb: Vec<_> = pixels
                .iter()
                .flat_map(|p| {
                    let [b, g, r, _] = p.to_le_bytes();
                    [r, g, b]
                })
                .collect();
            writer.write_image_data(&rgb).unwrap();
        }
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        card.tracking.set(true);
        SendMessageW(card.hwnd, WM_TIMER, 1, 0);
        assert_ne!(IsWindow(card.hwnd), 0);
        SendMessageW(card.hwnd, WM_MOUSELEAVE, 0, 0);
        SendMessageW(card.hwnd, WM_TIMER, 1, 0);
        assert_eq!(IsWindow(card.hwnd), 0);
        assert!(CURRENT.with_borrow(Option::is_none));
        drop(card);
        assert_eq!(Arc::strong_count(&image), 1);
        destroy();
    }
}
