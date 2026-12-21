#![windows_subsystem = "windows"]
mod actions;
mod area;
mod editor;
mod history;
mod image;
mod ocr;
mod preferences;
mod scroll;
use actions::Mode;
mod capture;
mod clipboard;
mod gpu;
mod live;
mod overlay;
mod protocol;
mod tray;
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
const CLASS: *const u16 = w!("QuickSnip.Controller.1");
const PIN: u32 = WM_APP + 5;
const EDIT: u32 = WM_APP + 6;
const TEXT: u32 = WM_APP + 7;
const SCROLL: u32 = WM_APP + 8;
thread_local! {static SNIP_HOTKEY: Cell<bool>=const{Cell::new(false)};}
thread_local! {static FREEZE_HOTKEY: Cell<bool>=const{Cell::new(false)};}
thread_local! {static OCR_HOTKEY: Cell<bool>=const{Cell::new(false)};}
const BEGIN: u32 = WM_APP + 1;
const CANCEL: u32 = WM_APP + 2;
const FREEZE: u32 = WM_APP + 4;
const COPY: u32 = WM_APP + 3;
thread_local! {static TASKBAR: Cell<u32>=const{Cell::new(0)};}

unsafe fn alert(text: &str) {
    let words = text.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    MessageBoxW(
        null_mut(),
        words.as_ptr(),
        w!("QuickSnip"),
        MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
    );
}
unsafe extern "system" fn controller(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY | BEGIN | FREEZE | PIN | EDIT | TEXT | SCROLL => {
            let mode = match (msg, wp) {
                (PIN, _) => Mode::Pin,
                (EDIT, _) => Mode::Edit,
                (SCROLL, _) => Mode::Scroll,
                (TEXT, _) | (WM_HOTKEY, 3) => Mode::Text,
                _ => Mode::Copy,
            };
            if scroll::active() {
                scroll::cancel();
            }
            if overlay::active() {
                overlay::end(hwnd, false)
            } else if let Err(e) =
                overlay::begin_mode(hwnd, msg == FREEZE || (msg == WM_HOTKEY && wp == 2), mode)
            {
                alert(e)
            }
        }
        CANCEL => overlay::end(hwnd, false),
        actions::OCR_READY => actions::finish_text(hwnd),
        tray::HISTORY_FAILED => tray::notify(
            hwnd,
            "The snip was copied, but QuickSnip could not save it to local history.",
        ),
        WM_DISPLAYCHANGE => {
            scroll::cancel();
            overlay::end(hwnd, false);
            overlay::clear();
            gpu::prepare();
        }
        COPY => overlay::end(hwnd, true),
        tray::TRAY_EVENT => {
            let action = match lp as u32 {
                WM_LBUTTONUP => tray::SNIP,
                WM_RBUTTONUP => tray::menu(hwnd),
                _ => 0,
            };
            let result = match action {
                tray::STARTUP => preferences::toggle_startup(),
                tray::HISTORY => preferences::toggle_history(),
                tray::FOLDER | tray::DEFAULTS => tray::open(hwnd, action == tray::FOLDER),
                _ => {
                    let message = match action {
                        tray::SNIP => BEGIN,
                        tray::FREEZE => FREEZE,
                        tray::PIN => PIN,
                        tray::EDIT => EDIT,
                        tray::TEXT => TEXT,
                        tray::SCROLL => SCROLL,
                        tray::EXIT => WM_CLOSE,
                        _ => return 0,
                    };
                    PostMessageW(hwnd, message, 0, 0);
                    Ok(())
                }
            };
            if let Err(error) = result {
                alert(error);
            }
        }
        WM_CLOSE => {
            scroll::cancel();
            overlay::end(hwnd, false);
            overlay::clear();
            DestroyWindow(hwnd);
        }
        WM_DESTROY => {
            UnregisterHotKey(hwnd, 1);
            UnregisterHotKey(hwnd, 2);
            UnregisterHotKey(hwnd, 3);
            tray::remove(hwnd);
            PostQuitMessage(0);
        }
        m if m >= 0xc000 && m == TASKBAR.get() => {
            tray::install(hwnd);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

unsafe fn run() -> Result<(), &'static str> {
    if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
        return Err("Could not enable physical pixel coordinates.");
    }
    let mut args = std::env::args_os().skip(1);
    let mode = args.next().unwrap_or_default();
    if mode == "--screenclip" {
        let Some(input) = args.next() else {
            return Ok(());
        };
        let Some(uri) = input.to_str() else {
            return Ok(());
        };
        if args.next().is_some() || !protocol::select(uri)? {
            return Ok(());
        }
    }
    let launch = match mode.to_str() {
        Some("--freeze") => FREEZE,
        Some("--pin") => PIN,
        Some("--edit") => EDIT,
        Some("--text") => TEXT,
        Some("--scroll") => SCROLL,
        _ => BEGIN,
    };
    let existing = FindWindowW(CLASS, null());
    if !existing.is_null() {
        if mode == "--quit" {
            PostMessageW(existing, WM_CLOSE, 0, 0);
        } else if mode != "--tray" {
            let mut pid = 0;
            GetWindowThreadProcessId(existing, &mut pid);
            if pid != 0 {
                AllowSetForegroundWindow(pid);
            }
            PostMessageW(existing, launch, 0, 0);
        }
        return Ok(());
    }
    if mode == "--quit" {
        return Ok(());
    }
    let _ = live::prepare();
    let class = WNDCLASSW {
        lpfnWndProc: Some(controller),
        lpszClassName: CLASS,
        hInstance: GetModuleHandleW(null()),
        hIcon: tray::icon(),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0
        || !overlay::register()
        || !editor::register()
        || !scroll::register()
    {
        return Err("Could not initialise QuickSnip.");
    }
    TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        CLASS,
        w!("QuickSnip"),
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
    if hwnd.is_null() {
        return Err("Could not create the QuickSnip controller.");
    }
    let register = |id, key: u16| {
        RegisterHotKey(hwnd, id, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, key as u32) != 0
    };
    SNIP_HOTKEY.set(register(1, VK_F9));
    FREEZE_HOTKEY.set(register(2, VK_F10));
    OCR_HOTKEY.set(register(3, VK_F8));
    history::set_enabled(preferences::load_history());
    if !tray::install(hwnd) {
        return Err("The Windows notification area is unavailable.");
    }
    if !SNIP_HOTKEY.get() || !FREEZE_HOTKEY.get() || !OCR_HOTKEY.get() {
        tray::notify(hwnd,"Some shortcuts are in use. The tray menu lists available shortcuts and all capture modes.");
    }
    if mode != "--tray" {
        PostMessageW(hwnd, launch, 0, 0);
    } else {
        overlay::warm();
    }
    gpu::prepare();
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    history::shutdown();
    Ok(())
}
fn main() {
    unsafe {
        if let Err(e) = run() {
            alert(e)
        }
    }
}
