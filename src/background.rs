//! Windows integration tests on a private, noninteractive desktop.
//! The test thread never attaches to the input desktop or sends system input.
use super::*;
use std::{mem::size_of_val, time::Instant};
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

thread_local! { pub(crate) static ACTIVE:Cell<bool>=const{Cell::new(false)}; }
struct Desktop(HDESK);
impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            CloseDesktop(self.0);
        }
    }
}

fn isolated(test: unsafe fn()) {
    let name = format!(
        "QuickSnipTest.{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let desktop = Desktop(CreateDesktopW(
            wide.as_ptr(),
            null(),
            null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            null(),
        ));
        assert!(!desktop.0.is_null(), "CreateDesktop {}", GetLastError());
        let handle = desktop.0 as usize;
        std::thread::spawn(move || {
            let id = GetCurrentThreadId();
            let private = handle as HDESK;
            assert_ne!(GetThreadDesktop(id), private);
            assert_ne!(
                SetThreadDesktop(private),
                0,
                "SetThreadDesktop {}",
                GetLastError()
            );
            let mut label = [0u16; 128];
            assert_ne!(
                GetUserObjectInformationW(
                    GetThreadDesktop(id),
                    UOI_NAME,
                    label.as_mut_ptr().cast(),
                    size_of_val(&label) as u32,
                    null_mut()
                ),
                0
            );
            assert_eq!(&label[..wide.len()], wide.as_slice());
            windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
                windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            );
            ACTIVE.set(true);
            test();
        })
        .join()
        .unwrap();
        drop(desktop);
    }
}

unsafe fn pump() {
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}
unsafe fn prepare() -> (HWND, HWND) {
    live::prepare().expect("test desktop has no compositor");
    // Window classes belong to the process. Each test creates its own
    // windows on a separate private desktop, even when tests run in parallel.
    static REGISTER: std::sync::Once = std::sync::Once::new();
    REGISTER.call_once(|| assert!(register()));
    let instance = GetModuleHandleW(null());
    let owner = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        w!("STATIC"),
        w!("Test owner"),
        WS_POPUP,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    let target = CreateWindowExW(
        0,
        w!("STATIC"),
        w!("Paste target"),
        WS_OVERLAPPEDWINDOW,
        20,
        20,
        400,
        300,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    assert!(!owner.is_null() && !target.is_null());
    ShowWindow(target, SW_SHOW);
    SetActiveWindow(target);
    warm();
    pump();
    (owner, target)
}
unsafe fn measure() {
    let (owner, target) = prepare();
    let mut times = Vec::new();
    let mut stuck = 0;
    let mut start_ok = 0;
    let mut held = 0;
    let mut hidden = 0;
    let mut panels = 0;
    for i in 0..104 {
        SetActiveWindow(target);
        pump();
        start_ok += usize::from(GetActiveWindow() == target);
        let start = Instant::now();
        begin_mode(owner, false, crate::actions::Mode::Copy, false).unwrap();
        let elapsed = start.elapsed();
        assert!(STATE.with_borrow(|s| s
            .as_ref()
            .unwrap()
            .panels
            .iter()
            .all(|p| p.layer.is_some() && IsWindowVisible(p.hwnd) != 0)));
        let panel = GetActiveWindow();
        panels = STATE.with_borrow(|s| s.as_ref().unwrap().panels.len());
        held += usize::from(
            STATE.with_borrow(|s| s.as_ref().unwrap().panels.iter().any(|p| p.hwnd == panel)),
        );
        if i >= 4 {
            times.push(elapsed.as_nanos());
        }
        end(owner, false);
        pump();
        if GetActiveWindow() != target {
            stuck += 1;
            hidden += usize::from(GetActiveWindow() == panel);
        }
    }
    println!("focus misses {stuck}/104, initial {start_ok}, held {held}, hidden {hidden}, panels {panels}");
    assert_eq!((start_ok, held), (104, 104));
    assert_eq!(stuck, 0, "paste target lost focus");
    println!("SETUP_NS {times:?}");
    clear();
    DestroyWindow(owner);
    DestroyWindow(target);
}

#[test]
#[ignore = "Measure selection setup on an isolated Windows desktop"]
fn background_selection_setup() {
    isolated(measure);
}

// Integration path. The generated pattern and in-memory clipboard never
// leave this private desktop's test thread.
thread_local! {static PUBLISHED:Cell<Option<crate::clipboard::Dib>>=const {Cell::new(None)};}
pub fn store(dib: crate::clipboard::Dib) {
    assert!(PUBLISHED.replace(Some(dib)).is_none());
}
pub fn pixel(area: Area, index: usize) -> u32 {
    let x = area.x + (index % area.width() as usize) as i32;
    let y = area.y + (index / area.width() as usize) as i32;
    0xff000000 | ((x as u32 & 0xfff) << 12) | (y as u32 & 0xfff)
}

unsafe extern "system" fn test_controller(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        crate::NEW
        | crate::BEGIN
        | WM_HOTKEY
        | crate::HOME
        | COPY
        | CANCEL
        | CHECK_FOCUS
        | crate::after_copy::READY
        | WM_TIMER => crate::controller(hwnd, msg, wp, lp),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn controller_windows() -> (HWND, HWND) {
    let (dummy, target) = prepare();
    DestroyWindow(dummy);

    let class = WNDCLASSW {
        lpfnWndProc: Some(test_controller),
        lpszClassName: w!("QuickSnip.PrivateTest"),
        hInstance: GetModuleHandleW(null()),
        ..Default::default()
    };
    static REGISTER: std::sync::Once = std::sync::Once::new();
    REGISTER.call_once(|| {
        assert!(
            crate::home::register() && crate::preview::register() && crate::toolbar::register()
        );
        assert_ne!(RegisterClassW(&class), 0);
    });
    let owner = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        class.lpszClassName,
        w!("Test controller"),
        WS_POPUP,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        class.hInstance,
        null(),
    );
    assert!(!owner.is_null());
    (owner, target)
}

#[test]
fn gpu_preview_wakes_controller() {
    unsafe fn check() {
        use crate::after_copy::{self, preview_channel, Source, READY};
        let (owner, target) = controller_windows();
        let (tx, rx) = preview_channel(owner);
        after_copy::schedule(owner, Source::Gpu(rx));
        let mut msg = MSG::default();
        assert_ne!(PeekMessageW(&mut msg, owner, READY, READY, PM_REMOVE), 0);
        DispatchMessageW(&msg);
        assert!(crate::home::latest().is_none());
        // Isolate the second wakeup from the watchdog timer.
        KillTimer(owner, after_copy::RETRY);
        let image = crate::image::Image {
            width: 96,
            height: 48,
            pixels: vec![0xff123456; 96 * 48],
        };
        std::thread::spawn(move || tx.send(image)).join().unwrap();
        assert_ne!(PeekMessageW(&mut msg, owner, READY, READY, PM_REMOVE), 0);
        DispatchMessageW(&msg);
        let recent = crate::home::latest().expect("preview notification not delivered");
        assert_eq!(recent.pixels, vec![0xff123456; 96 * 48]);
        assert_eq!(GetActiveWindow(), target);
        let (cancelled, rx) = preview_channel(owner);
        after_copy::schedule(owner, Source::Gpu(rx));
        after_copy::cancel(owner);
        assert_ne!(PeekMessageW(&mut msg, owner, READY, READY, PM_REMOVE), 0);
        cancelled.send((*recent).clone());
        assert_eq!(PeekMessageW(&mut msg, owner, READY, READY, PM_REMOVE), 0);
        clear();
        crate::home::destroy();
        crate::preview::destroy();
        crate::toolbar::destroy();
        DestroyWindow(owner);
        DestroyWindow(target);
    }
    isolated(check);
}

unsafe fn workflow() {
    let (owner, target) = controller_windows();
    let displays = capture::displays().unwrap();
    let mut samples = displays
        .iter()
        .map(|d| Area::between((d.x + 28, d.y + 75), (d.x + 151, d.y + 173)))
        .collect::<Vec<_>>();
    for a in &displays {
        if let Some(b) = displays
            .iter()
            .find(|b| a.right == b.x && a.y.max(b.y) + 160 < a.bottom.min(b.bottom))
        {
            let y = a.y.max(b.y) + 55;
            samples.push(Area::between((a.right - 89, y), (b.x + 91, y + 99)));
        }
    }
    let mut saved = 0;
    for (i, r) in samples
        .iter()
        .copied()
        .cycle()
        .take(samples.len() * 2)
        .enumerate()
    {
        let guided = i >= samples.len();
        let original = if guided {
            SendMessageW(owner, crate::HOME, 0, 0);
            let home = FindWindowW(w!("QuickSnip.Home.1"), null());
            assert!(!home.is_null());
            crate::show_in_place(home);
            SetActiveWindow(home);
            SendMessageW(GetDlgItem(home, 1), BM_CLICK, 0, 0);
            home
        } else {
            SetActiveWindow(target);
            PostMessageW(owner, WM_HOTKEY, 1, 0);
            target
        };
        pump();
        let (panel, area, id) = STATE.with_borrow(|state| {
            let s = state.as_ref().expect("selection did not stay open");
            assert_eq!(s.toolbar, guided);
            let panel = s
                .panels
                .iter()
                .find(|p| p.area.contains((r.x, r.y)))
                .unwrap();
            (panel.hwnd, panel.area, s.id)
        });
        assert_eq!(
            IsWindowVisible(FindWindowW(w!("QuickSnip.Toolbar.1"), null())) != 0,
            guided
        );
        SendMessageW(owner, crate::NEW, 0, 0);
        SendMessageW(owner, CANCEL, id + 15, 0);
        assert!(current(id));
        let point = |x, y| ((x - area.x) as u16 as isize) | (((y - area.y) as u16 as isize) << 16);
        let (mut a, mut b) = (point(r.x, r.y), point(r.right, r.bottom));
        if i % 2 != 0 {
            std::mem::swap(&mut a, &mut b);
        }
        SendMessageW(panel, WM_LBUTTONDOWN, 1, a);
        assert_eq!(GetCapture(), panel);
        assert_eq!(
            IsWindowVisible(FindWindowW(w!("QuickSnip.Toolbar.1"), null())),
            0
        );
        SendMessageW(panel, WM_MOUSEMOVE, 1, b);
        SendMessageW(panel, WM_LBUTTONUP, 0, b);
        pump();
        assert!(!active());
        assert_eq!(GetActiveWindow(), original);
        assert_ne!(IsWindowVisible(original), 0);
        let dib = PUBLISHED.take().expect("no snip published");
        let img = crate::clipboard::verified_image(&dib).unwrap();
        assert_eq!(
            (img.width, img.height),
            (r.width() as usize, r.height() as usize)
        );
        assert!(img
            .pixels
            .iter()
            .enumerate()
            .all(|(i, &p)| p == pixel(r, i)));
        let card = crate::preview::visible_image().expect("no preview");
        let recent = crate::home::latest().expect("no recent entry");
        assert!(std::sync::Arc::ptr_eq(&card, &recent) && *card == img);
        saved += 1;
        // A delayed mouse event on the cached panel must not steal capture.
        SendMessageW(panel, WM_LBUTTONDOWN, 1, a);
        assert_ne!(GetCapture(), panel);
    }
    SendMessageW(owner, crate::BEGIN, 0, 0);
    let panel = GetActiveWindow();
    SendMessageW(panel, WM_KEYDOWN, VK_ESCAPE as usize, 0);
    pump();
    assert!(!active() && PUBLISHED.take().is_none());
    println!(
        "Checked {saved} copy and preview paths on {} isolated outputs",
        displays.len()
    );
    clear();
    crate::home::destroy();
    crate::preview::destroy();
    crate::toolbar::destroy();
    DestroyWindow(owner);
    DestroyWindow(target);
}

#[test]
fn background_capture_and_paste_focus() {
    isolated(workflow);
}

#[test]
fn synthetic_capture_fills_monitor_gaps_with_black() {
    unsafe fn check() {
        assert!(ACTIVE.get());
        let left = Area::between((-17, 2), (-4, 11));
        let right = Area::between((5, -4), (15, 8));
        let selection = Area::between((-12, 0), (10, 10));
        let (dib, _) =
            capture::live_dib(selection, None, false, [right, left].into_iter()).unwrap();
        let image = crate::clipboard::verified_image(&dib).unwrap();
        assert_eq!((image.width, image.height), (22, 10));
        for (i, &actual) in image.pixels.iter().enumerate() {
            let x = selection.x + (i % image.width) as i32;
            let y = selection.y + (i / image.width) as i32;
            let expected = if left.contains((x, y)) || right.contains((x, y)) {
                pixel(selection, i)
            } else {
                0xff00_0000
            };
            assert_eq!(actual, expected, "pixel at ({x}, {y})");
        }
    }
    isolated(check);
}

#[test]
fn bounding_box_supports_negative_origins_and_limits_extreme_layouts() {
    let left = Area::between((-2560, 0), (0, 1440));
    let right = Area::between((0, -240), (3840, 1920));
    assert_eq!(
        combined(&[left, right]),
        Some(Area::between((-2560, -240), (3840, 1920)))
    );
    assert_eq!(combined(&[]), None);
    assert_eq!(combined(&[left, right.translated(18000, 0)]), None);
    assert_eq!(combined(&[Area::between((0, 0), (16000, 16000))]), None);
}
