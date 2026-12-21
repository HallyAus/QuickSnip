use super::*;

#[test]
fn placement_fits_negative_portrait_and_high_dpi_work_areas() {
    for (work, dpi) in [
        (Area::between((-2560, 116), (0, 1488)), 96),
        (Area::between((3840, -40), (5280, 2440)), 144),
        (Area::between((-600, -900), (0, -20)), 192),
    ] {
        let layout = Layout::new(work, dpi);
        let first = layout.place(None);
        assert!((first.x + first.right - work.x - work.right).abs() <= 1);
        assert_eq!(first.y, work.y + layout.px(18));
        let near = layout.place(Some((-32768, -32768)));
        let far = layout.place(Some((32767, 32767)));
        assert_eq!((near.x, near.y), (work.x, work.y));
        assert_eq!((far.right, far.bottom), (work.right, work.bottom));
        for r in [first, near, far] {
            assert_eq!(work.intersection(r), Some(r));
        }
    }
}

#[test]
fn icons_and_labels_share_a_hit_region_at_every_scale() {
    for dpi in [96, 120, 144, 168, 192, 240] {
        let layout = Layout::new(Area::between((0, 0), (2560, 1440)), dpi);
        let y = layout.px(26);
        assert_eq!(layout.hit((layout.px(15), y)), Some(Target::Grip));
        assert_eq!(layout.hit((layout.px(455), y)), None);
        for (target, left, right, ..) in BUTTONS {
            let r = layout.button(left, right);
            assert_eq!(layout.hit((r.x, y)), Some(target));
            assert_eq!(layout.hit((r.right - 1, y)), Some(target));
            assert_ne!(layout.hit((r.right, y)), Some(target));
            assert_ne!(layout.hit((r.x, 0)), Some(target));
        }
    }
}

#[test]
#[ignore = "Creates a hidden native capture bar and renders into a memory bitmap"]
fn hidden_toolbar() {
    unsafe {
        assert!(register() || GetLastError() == ERROR_CLASS_ALREADY_EXISTS);
        let layout = Layout::new(Area::between((0, 0), (2560, 1440)), 192);
        let r = layout.place(None);
        let hwnd = window(r).unwrap();
        assert_eq!(IsWindowVisible(hwnd), 0);
        assert_ne!(
            GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE,
            0
        );
        assert_eq!(
            SendMessageW(hwnd, WM_MOUSEACTIVATE, 0, 0),
            MA_NOACTIVATE as isize
        );
        ACTIVE.set(Some(Bar {
            owner: hwnd,
            layout,
            mode: Mode::Edit,
            hot: None,
            pressed: None,
        }));
        select(Mode::Copy);
        assert_eq!(ACTIVE.get().unwrap().mode, Mode::Copy);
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
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        assert!(!bitmap.is_null() && !bits.is_null());
        let old = SelectObject(dc, bitmap);
        SendMessageW(hwnd, WM_PRINTCLIENT, dc as usize, 0);
        assert_ne!(GdiFlush(), 0);
        assert_eq!(GetPixel(dc, layout.px(34), layout.px(26)), 0xd0ea61);
        assert_eq!(GetPixel(dc, layout.px(124), layout.px(26)), 0x302718);
        if std::env::var_os("QUICKSNIP_RENDER_TOOLBAR").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        {
            let pixels =
                std::slice::from_raw_parts(bits.cast::<u32>(), (r.width() * r.height()) as usize);
            let rgb: Vec<_> = pixels
                .iter()
                .flat_map(|pixel| {
                    let [b, g, r, _] = pixel.to_le_bytes();
                    [r, g, b]
                })
                .collect();
            let file = std::fs::File::create("target/toolbar-test.png").unwrap();
            let mut encoder = png::Encoder::new(file, r.width() as u32, r.height() as u32);
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&rgb).unwrap();
            writer.finish().unwrap();
        }
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        SendMessageW(hwnd, WM_CLOSE, 0, 0);
        let mut msg = MSG::default();
        assert_ne!(
            PeekMessageW(&mut msg, hwnd, crate::CANCEL, crate::CANCEL, PM_REMOVE),
            0
        );
        hide();
        assert!(ACTIVE.get().is_none());
        destroy();
        assert_eq!(IsWindow(hwnd), 0);
        assert!(WINDOW.get().is_null());
    }
}
