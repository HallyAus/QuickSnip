#![windows_subsystem = "windows"]
mod actions;
mod after_copy;
mod area;
mod capture;
mod clipboard;
mod editor;
mod gallery;
mod gpu;
mod history;
mod home;
mod image;
mod live;
mod ocr;
mod overlay;
mod preferences;
mod preview;
mod protocol;
mod save;
mod scroll;
mod toolbar;
mod tray;

use actions::Mode;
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
const HOME: u32 = WM_APP + 11;
const NEW: u32 = WM_APP + 12;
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
        HOME => {
            after_copy::suppress_card();
            scroll::cancel();
            overlay::end(hwnd, false);
            preview::dismiss();
            if let Err(e) = home::show(hwnd) {
                alert(e)
            }
        }
        after_copy::READY => after_copy::receive(hwnd),
        WM_TIMER if wp == tray::RETRY => tray::retry(hwnd),
        WM_TIMER if wp == after_copy::RETRY => after_copy::receive(hwnd),
        WM_HOTKEY | BEGIN | NEW | FREEZE | PIN | EDIT | TEXT | SCROLL => {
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
                // A second launcher request or key repeat must not cancel
                // a selection that is already in progress.
                return 0;
            }
            let fast = instant(msg, wp);
            let freeze = msg == FREEZE || (msg == WM_HOTKEY && wp == 2);
            after_copy::cancel(hwnd);
            preview::dismiss();
            if let Err(e) = overlay::begin_mode(hwnd, freeze, mode, !fast) {
                home::resume();
                alert(e);
            }
        }
        CANCEL | COPY if overlay::current(wp) => overlay::end(hwnd, msg == COPY),
        overlay::CHECK_FOCUS => overlay::check_focus(hwnd, wp),
        actions::OCR_READY => actions::finish_text(hwnd),
        history::SAVED => home::history_saved(),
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
        tray::TRAY_EVENT => {
            let action = match lp as u32 {
                WM_LBUTTONUP => tray::HOME,
                WM_RBUTTONUP => tray::menu(hwnd),
                _ => 0,
            };
            let result = match action {
                tray::STARTUP => preferences::toggle_startup(),
                tray::HISTORY => preferences::toggle_history(),
                tray::FOLDER | tray::DEFAULTS => tray::open(hwnd, action == tray::FOLDER),
                _ => {
                    let message = match action {
                        tray::HOME => HOME,
                        tray::SNIP => NEW,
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
            home::refresh();
            if let Err(error) = result {
                alert(error);
            }
        }
        WM_CLOSE => {
            scroll::cancel();
            overlay::end(hwnd, false);
            overlay::clear();
            after_copy::cancel(hwnd);
            toolbar::destroy();
            preview::destroy();
            home::destroy();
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
            tray::ensure(hwnd);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

// A launcher can pass SW_HIDE in STARTUPINFO for a tray start. The first
// ShowWindow would then ignore our requested state, even much later on.
// Show explicit requests in place. Only interactive callers request focus.
unsafe fn show_in_place(hwnd: HWND) {
    if SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        0,
        0,
        SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE,
    ) == 0
    {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

unsafe fn hide_in_place(hwnd: HWND) {
    if SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        0,
        0,
        SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE,
    ) == 0
    {
        ShowWindow(hwnd, SW_HIDE);
    }
}

fn instant(msg: u32, id: usize) -> bool {
    msg == BEGIN || (msg == WM_HOTKEY && id == 1)
}
fn launch_message(arg: Option<&str>) -> u32 {
    match arg {
        Some("--instant") => BEGIN,
        Some("--snip" | "--screenclip") => NEW,
        Some("--freeze") => FREEZE,
        Some("--pin") => PIN,
        Some("--edit") => EDIT,
        Some("--text") => TEXT,
        Some("--scroll") => SCROLL,
        _ => HOME,
    }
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
    let launch = launch_message(mode.to_str());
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
        || !home::register()
        || !toolbar::register()
        || !preview::register()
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
    preferences::load();
    tray::ensure(hwnd);
    if !SNIP_HOTKEY.get() || !FREEZE_HOTKEY.get() || !OCR_HOTKEY.get() {
        tray::notify(hwnd,"Some shortcuts are in use. The tray menu lists available shortcuts and all capture modes.");
    }
    if mode != "--tray" {
        PostMessageW(hwnd, launch, 0, 0);
    }
    if mode == "--tray" || launch == HOME {
        overlay::warm();
    }
    gpu::prepare();
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        if home::translate(&msg) {
            continue;
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn start_opens_home_while_capture_routes_stay_distinct() {
        assert_eq!(launch_message(Some("")), HOME);
        assert_eq!(launch_message(Some("--screenclip")), NEW);
        assert_eq!(launch_message(Some("--snip")), NEW);
        assert!(instant(launch_message(Some("--instant")), 0));
        assert!(instant(WM_HOTKEY, 1));
        for msg in [NEW, FREEZE, EDIT, TEXT, SCROLL, PIN] {
            assert!(!instant(msg, 0));
        }
        for id in [2, 3] {
            assert!(!instant(WM_HOTKEY, id));
        }
    }
}
