use super::*;
use std::ptr::null_mut;

#[test]
fn controls_fit_small_and_scaled_windows() {
    for dpi in [96, 120, 144, 168, 192, 240] {
        for (width, height) in [(578, 466), (718, 490), (1150, 800)] {
            let l = Layout::new(width * dpi / 96, height * dpi / 96, dpi);
            for page in [Page::Recent, Page::Saved, Page::Settings] {
                let buttons = (1..ITEM + COUNT)
                    .filter(|&id| Layout::visible(id, page, COUNT))
                    .map(|id| l.rect(id))
                    .collect::<Vec<_>>();
                let client = Area::between((0, 0), (l.width, l.height - l.px(54)));
                for (i, &button) in buttons.iter().enumerate() {
                    assert_eq!(client.intersection(button), Some(button), "{button:?}");
                    assert!(!button.empty());
                    assert!(
                        buttons[..i]
                            .iter()
                            .all(|r| r.intersection(button).is_none()),
                        "overlap {button:?}"
                    );
                }
            }
        }
    }
}

fn image(w: usize, h: usize, color: u32) -> Arc<Image> {
    let pixels = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if y < h / 7 {
                color
            } else if x < w / 5 {
                0xffe7eef5
            } else if x > w / 4
                && x < w - w / 15
                && y > h / 2
                && y < h - h / 10
                && x % (w / 10 + 1) < w / 15
            {
                color
            } else if y >= h / 4 && y < h / 3 && x > w / 4 && x < w * 2 / 3 {
                0xffb2c2d5
            } else {
                0xfff7fbfc
            }
        })
        .collect();
    Arc::new(Image {
        width: w,
        height: h,
        pixels,
    })
}

#[test]
fn newest_first_evicts_by_count_and_total_pixels() {
    let mut q = VecDeque::new();
    for i in 1..=10 {
        retain(&mut q, image(i, 1, 0xffaaaaaa), 60);
    }
    assert_eq!(q.len(), 6);
    assert_eq!((q.front().unwrap().width, q.back().unwrap().width), (10, 5));
    retain(&mut q, image(5, 10, 0xff000000), 60);
    assert_eq!(q.len(), 2);
    retain(&mut q, image(1, 61, 0xff000000), 60);
    assert_eq!(q.len(), 2);
}

unsafe fn render(name: &str) {
    let layout = Layout::new(1077, 735, 144);
    let dc = CreateCompatibleDC(null_mut());
    assert!(!dc.is_null());
    let meta = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: layout.width,
            biHeight: -layout.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut ptr = null_mut();
    let bm = CreateDIBSection(dc, &meta, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
    assert!(!bm.is_null() && !ptr.is_null());
    let old = SelectObject(dc, bm);
    paint::base(dc, layout);
    for id in 1..ITEM + COUNT {
        if Layout::visible(id, PAGE.get(), count()) {
            paint::control(dc, layout, id, layout.rect(id).rect(), 0);
        }
    }
    assert_ne!(GdiFlush(), 0);
    let pixels =
        std::slice::from_raw_parts(ptr.cast::<u32>(), (layout.width * layout.height) as usize);
    assert!(pixels.iter().any(|p| p & 0xffffff == 0x61ead0));
    if std::env::var_os("QUICKSNIP_RENDER_HOME").is_some() {
        let file = std::fs::File::create(format!("target/{name}.png")).unwrap();
        let mut encoder = png::Encoder::new(file, layout.width as u32, layout.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        let rgb = pixels
            .iter()
            .flat_map(|p| {
                let [b, g, r, _] = p.to_le_bytes();
                [r, g, b]
            })
            .collect::<Vec<_>>();
        writer.write_image_data(&rgb).unwrap();
    }
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
}

#[test]
#[ignore = "Hidden Win32 home window with synthetic images and no clipboard use"]
fn hidden_home() {
    unsafe {
        assert!(register() || GetLastError() == ERROR_CLASS_ALREADY_EXISTS);
        assert!(crate::preview::register() || GetLastError() == ERROR_CLASS_ALREADY_EXISTS);
        crate::SNIP_HOTKEY.set(true);
        show(null_mut()).unwrap();
        let hwnd = WINDOW.get();
        assert_eq!(IsWindowVisible(hwnd), 0);
        OWNER.set(hwnd);
        assert_eq!(count(), 0);
        render("home-empty");
        // Test the button through its own Win32 parent, never inject system input.
        SendMessageW(GetDlgItem(hwnd, START as i32), BM_CLICK, 0, 0);
        let mut msg = MSG::default();
        assert_ne!(
            PeekMessageW(&mut msg, hwnd, crate::NEW, crate::NEW, PM_REMOVE),
            0
        );
        assert_eq!(msg.message, crate::NEW);
        SendMessageW(hwnd, WM_COMMAND, SETTINGS, 0);
        assert_eq!(PAGE.get(), Page::Settings);
        render("home-settings");
        SendMessageW(hwnd, WM_COMMAND, SETTINGS, 0);
        let shot = image(480, 280, 0xff148e85);
        use crate::{
            after_copy,
            clipboard::{verified_image, Dib},
        };
        let original =
            Dib::prepare(&shot.pixels, shot.width, 0, 0, shot.width, shot.height).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        after_copy::schedule(hwnd, after_copy::Source::Gpu(rx));
        assert!(latest().is_none());
        assert!(crate::preview::visible_image().is_none());
        assert_ne!(
            PeekMessageW(
                &mut msg,
                hwnd,
                after_copy::READY,
                after_copy::READY,
                PM_REMOVE
            ),
            0
        );
        after_copy::receive(hwnd);
        assert!(latest().is_none());
        tx.send(verified_image(&original).unwrap()).unwrap();
        after_copy::receive(hwnd);
        let card = crate::preview::visible_image().unwrap();
        assert!(Arc::ptr_eq(&card, &latest().unwrap()));
        crate::preview::dismiss();
        after_copy::schedule(hwnd, after_copy::Source::Ready(shot.clone()));
        after_copy::suppress_card();
        after_copy::receive(hwnd);
        assert!(crate::preview::visible_image().is_none());
        after_copy::schedule(
            hwnd,
            after_copy::Source::Bitmap(Box::new(|| panic!("cancelled conversion"))),
        );
        after_copy::cancel(hwnd);
        after_copy::receive(hwnd);
        assert!(RECENTS.with_borrow_mut(|q| q.pop_front()).is_some());
        assert_eq!(*image_at(0).unwrap(), *shot);
        remember(image(620, 280, 0xff3b6990));
        remember(image(300, 460, 0xff986ba5));
        remember(image(540, 380, 0xffcf7539));
        assert_eq!(count(), 4);
        render("home-recent");
        SendMessageW(hwnd, WM_CLOSE, 0, 0);
        assert_ne!(IsWindow(hwnd), 0);
        show(hwnd).unwrap();
        assert_eq!(WINDOW.get(), hwnd);
        SendMessageW(hwnd, WM_COMMAND, MORE, 0);
        assert_eq!(count(), 0);
        destroy();
        assert_eq!(IsWindow(hwnd), 0);
    }
}
