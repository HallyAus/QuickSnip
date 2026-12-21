use std::{cell::Cell, mem::size_of, ptr::null};

use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, POINT},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP,
                NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
            },
            WindowsAndMessaging::*,
        },
    },
};

pub const TRAY_EVENT: u32 = WM_APP + 10;
pub const FREEZE: u32 = 3;
pub const HOME: u32 = 12;
pub const SNIP: u32 = 1;
pub const EXIT: u32 = 2;
pub const PIN: u32 = 4;
pub const EDIT: u32 = 5;
pub const TEXT: u32 = 6;
pub const SCROLL: u32 = 7;
pub const STARTUP: u32 = 8;
pub const HISTORY: u32 = 9;
pub const FOLDER: u32 = 10;
pub const DEFAULTS: u32 = 11;
pub const HISTORY_FAILED: u32 = WM_APP + 31;
pub const RETRY: usize = 76;
thread_local! {
    static RETRIES_LEFT: Cell<u8> = const { Cell::new(0) };
}

pub fn history_failure() {
    unsafe {
        let hwnd = FindWindowW(crate::CLASS, null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, HISTORY_FAILED, 0, 0);
        }
    }
}

pub unsafe fn notify(hwnd: HWND, message: &str) {
    let mut data = notification(hwnd);
    data.uFlags = NIF_INFO;
    for (dst, src) in data.szInfoTitle.iter_mut().zip("QuickSnip".encode_utf16()) {
        *dst = src;
    }
    for (dst, src) in data.szInfo.iter_mut().take(255).zip(message.encode_utf16()) {
        *dst = src;
    }
    Shell_NotifyIconW(NIM_MODIFY, &data);
}

pub unsafe fn open(hwnd: HWND, history: bool) -> Result<(), &'static str> {
    use std::os::windows::ffi::OsStrExt;
    let target = if history {
        crate::history::folder()?.into_os_string()
    } else {
        std::ffi::OsString::from("ms-settings:defaultapps?registeredAppUser=QuickSnip")
    };
    let words = target.encode_wide().chain(Some(0)).collect::<Vec<_>>();
    if ShellExecuteW(
        hwnd,
        w!("open"),
        words.as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    ) as isize
        <= 32
    {
        return Err("Windows could not open this location.");
    }
    Ok(())
}

const ICON_ID: *const u16 = 101usize as *const u16; // MAKEINTRESOURCEW, assets/QuickSnip.rc

/// A shared window icon. Windows owns this handle.
pub unsafe fn icon() -> HICON {
    unsafe { LoadIconW(GetModuleHandleW(null()), ICON_ID) }
}

fn notification(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

/// Explorer may still be starting at sign in. Keep the controller available
/// and retry for up to 30 seconds. TaskbarCreated starts a fresh attempt.
pub unsafe fn ensure(hwnd: HWND) {
    stop_retry(hwnd);
    if !install(hwnd) && SetTimer(hwnd, RETRY, 2_000, None) != 0 {
        RETRIES_LEFT.set(15);
    }
}

pub unsafe fn retry(hwnd: HWND) {
    let left = RETRIES_LEFT.get();
    if left == 0 {
        return;
    }
    if install(hwnd) || left == 1 {
        stop_retry(hwnd);
    } else {
        RETRIES_LEFT.set(left - 1);
    }
}

unsafe fn stop_retry(hwnd: HWND) {
    if RETRIES_LEFT.replace(0) != 0 {
        KillTimer(hwnd, RETRY);
    }
}

/// The legacy callback sends the icon ID in wParam and the event in lParam.
unsafe fn install(hwnd: HWND) -> bool {
    let mut data = notification(hwnd);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = TRAY_EVENT;
    for (dst, src) in data.szTip.iter_mut().zip(
        if crate::SNIP_HOTKEY.get() {
            "QuickSnip  Ctrl+Shift+F9"
        } else {
            "QuickSnip"
        }
        .encode_utf16(),
    ) {
        *dst = src;
    }
    unsafe {
        // Load the closest small frame directly. The shell keeps its own copy.
        data.hIcon = LoadImageW(
            GetModuleHandleW(null()),
            ICON_ID,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            0,
        );
        if data.hIcon.is_null() {
            return false;
        }
        // A repeated TaskbarCreated can arrive with the same icon still present.
        let ready =
            Shell_NotifyIconW(NIM_ADD, &data) != 0 || Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
        DestroyIcon(data.hIcon);
        ready
    }
}

pub unsafe fn remove(hwnd: HWND) {
    stop_retry(hwnd);
    unsafe { Shell_NotifyIconW(NIM_DELETE, &notification(hwnd)) };
}

/// Return the chosen command, or zero on dismissal.
pub unsafe fn menu(hwnd: HWND) -> u32 {
    let mut cursor = POINT::default();
    unsafe {
        if GetCursorPos(&mut cursor) == 0 {
            return 0;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        AppendMenuW(menu, MF_STRING, HOME as usize, w!("Open &QuickSnip"));
        AppendMenuW(menu, MF_STRING, SNIP as usize, w!("&New snip"));
        AppendMenuW(
            menu,
            MF_STRING,
            FREEZE as usize,
            if crate::FREEZE_HOTKEY.get() {
                w!("&Freeze and snip\tCtrl+Shift+F10")
            } else {
                w!("&Freeze and snip")
            },
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, PIN as usize, w!("&Pin above windows"));
        AppendMenuW(menu, MF_STRING, EDIT as usize, w!("&Edit a snip"));
        let text = if crate::OCR_HOTKEY.get() {
            w!("Copy &text\tCtrl+Shift+F8")
        } else {
            w!("Copy &text")
        };
        AppendMenuW(menu, MF_STRING, TEXT as usize, text);
        AppendMenuW(menu, MF_STRING, SCROLL as usize, w!("&Scrolling snip"));
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let checked = |value| if value { MF_CHECKED } else { MF_UNCHECKED };
        AppendMenuW(
            menu,
            MF_STRING | checked(crate::history::enabled()),
            HISTORY as usize,
            w!("Save &history (last 10 images)"),
        );
        AppendMenuW(menu, MF_STRING, FOLDER as usize, w!("&Open history folder"));
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(
            menu,
            MF_STRING | checked(crate::preferences::starts_at_login().unwrap_or(false)),
            STARTUP as usize,
            w!("Start with &Windows"),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            DEFAULTS as usize,
            w!("Windows &default apps..."),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, EXIT as usize, w!("E&xit QuickSnip"));
        SetMenuDefaultItem(menu, HOME, 0);
        // Foreground ownership and a posted message let outside clicks dismiss the popup.
        SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_WORKAREA,
            cursor.x,
            cursor.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        choice as u32
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_and_notification_icons_load_from_executable() {
        unsafe {
            assert!(!icon().is_null());
            for px in [16, 20, 24, 28, 32, 40, 48, 64, 96, 128, 256] {
                let handle = LoadImageW(GetModuleHandleW(null()), ICON_ID, IMAGE_ICON, px, px, 0);
                assert!(!handle.is_null(), "{px} px resource");
                assert_ne!(DestroyIcon(handle), 0);
            }
        }
    }
}
