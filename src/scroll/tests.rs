use super::*;

#[test]
fn toolbar_stays_inside_work_area_and_outside_pixels() {
    let work = Area::between((-1920, -80), (0, 1000));
    for dpi in [96, 144, 192] {
        for area in [
            Area::between((-1920, -80), (0, 700)),
            Area::between((-1800, 210), (0, 1000)),
            Area::between((-1920, -80), (-900, 1000)),
            Area::between((-900, -80), (1000, 1000)),
            Area::between((0, 0), (1920, 1080)),
        ] {
            let pos = place(area, work, dpi).unwrap();
            assert_eq!(pos.intersection(work), Some(pos));
            assert!(pos.intersection(area).is_none());
        }
    }
}

#[test]
fn no_room_to_keep_toolbar_clear() {
    let work = Area::between((0, 0), (1920, 1080));
    assert_eq!(place(work, work, 96), None);
    assert_eq!(place(work.grow(-40), work, 144), None);
}

#[test]
fn cancelled_worker_never_samples_or_sends_a_result() {
    let (request, rx) = mpsc::channel();
    let (tx, events) = mpsc::channel();
    drop(request);
    record(rx, &tx, || {
        panic!("cancelled capture should not read any pixels")
    })
    .unwrap();
    assert!(events.try_recv().is_err());
}

#[test]
fn finish_with_verified_overlap_emits_one_complete_image() {
    let (request, rx) = mpsc::channel();
    let (tx, events) = mpsc::channel();
    let mut sender = Some(request);
    let page = |start: usize, height: usize| Image {
        width: 96,
        height,
        pixels: (start * 96..(start + height) * 96)
            .map(|i| (i as u32).wrapping_mul(0x0093_671d) & 0x00ff_ffff)
            .collect(),
    };
    record(rx, &tx, || {
        if let Some(request) = sender.take() {
            request.send(()).unwrap();
            Ok(page(0, 128))
        } else {
            Ok(page(40, 128))
        }
    })
    .unwrap();
    assert!(matches!(events.try_recv(), Ok(Event::Update { .. })));
    assert!(matches!(events.try_recv(), Ok(Event::Done(image)) if image == page(0, 168)));
    assert!(events.try_recv().is_err());
}

#[test]
fn failed_finish_leaves_no_image_queued() {
    let (request, rx) = mpsc::channel();
    let (tx, events) = mpsc::channel();
    let mut sender = Some(request);
    record(rx, &tx, || {
        let colour = if let Some(tx) = sender.take() {
            tx.send(()).unwrap();
            0u32
        } else {
            0x00ff_ffff
        };
        Ok(Image {
            width: 80,
            height: 80,
            pixels: vec![colour; 6400],
        })
    })
    .unwrap();
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Update {
            rejected_finish: false,
            ..
        })
    ));
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Update {
            rejected_finish: true,
            ..
        })
    ));
    assert!(events.try_recv().is_err());
}

// The controlled popup redraws its own contents. No key, mouse or scroll events
// are injected. Only toolbar timers and paint messages are dispatched.
unsafe extern "system" fn paint_fixture(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != WM_PAINT {
        return DefWindowProcW(window, msg, wp, lp);
    }
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(window, &mut paint);
    let brush = GetStockObject(DC_BRUSH);
    let offset = GetWindowLongPtrW(window, GWLP_USERDATA) as u32;
    for y in 0..256 {
        let colour = (offset + y as u32).wrapping_mul(0x0093_671d) & 0x00ff_ffff;
        SetDCBrushColor(dc, colour);
        FillRect(
            dc,
            &RECT {
                left: 0,
                top: y,
                right: 336,
                bottom: y + 1,
            },
            brush,
        );
    }
    EndPaint(window, &paint);
    0
}

struct Fixture(HWND, DPI_AWARENESS_CONTEXT);
impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            cancel();
            DestroyWindow(self.0);
            SetThreadDpiAwarenessContext(self.1);
        }
    }
}

unsafe fn wait_for_status(expected: &str, enabled: bool) {
    let (toolbar, status, button) = SESSION.with_borrow(|session| {
        let s = session.as_ref().unwrap();
        (s.window, s.status, s.finish)
    });
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let mut msg = MSG::default();
        for message in [WM_PAINT, WM_TIMER] {
            while PeekMessageW(&mut msg, toolbar, message, message, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
        let mut text = [0u16; 160];
        let len = GetWindowTextW(status, text.as_mut_ptr(), text.len() as i32);
        let label = String::from_utf16_lossy(&text[..len as usize]);
        if label.contains(expected) && (IsWindowEnabled(button) != 0) == enabled {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Expected {expected}, saw {label}"
        );
        thread::sleep(Duration::from_millis(8));
    }
}

#[test]
#[ignore = "Shows a temporary fixture and the real scrolling toolbar on a Windows desktop"]
fn manual_scroll_window() {
    unsafe {
        let original = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let class = w!("QuickSnip.Test.Scroll");
        assert!(register() || GetLastError() == ERROR_CLASS_ALREADY_EXISTS);
        assert_ne!(
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(paint_fixture),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            }),
            0
        );
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("Scroll test"),
            WS_POPUP,
            100,
            100,
            336,
            256,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        assert!(!window.is_null());
        let _fixture = Fixture(window, original);
        ShowWindow(window, SW_SHOWNOACTIVATE);
        UpdateWindow(window);
        DwmFlush();
        let mut actual = RECT::default();
        assert_ne!(GetWindowRect(window, &mut actual), 0);
        let area = Area::between((actual.left, actual.top), (actual.right, actual.bottom)).grow(-8);
        assert_eq!((area.width(), area.height()), (320, 240));
        start(area, null_mut()).unwrap();
        wait_for_status("320 × 240 px", false);
        for (offset, expected, enabled) in [
            (54, "320 × 294 px", true),
            (800, "Scroll back", false),
            (141, "320 × 381 px", true),
        ] {
            SetWindowLongPtrW(window, GWLP_USERDATA, offset);
            InvalidateRect(window, null(), 0);
            UpdateWindow(window);
            DwmFlush();
            wait_for_status(expected, enabled);
        }
        cancel();
        assert!(!active());
    }
}
