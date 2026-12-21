//! Current user preferences. Never replace another application's startup command.
use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::*,
    },
};

const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APP: *const u16 = w!("QuickSnip");
const SETTINGS: *const u16 = w!("Software\\QuickSnip\\Preferences");
const HISTORY: *const u16 = w!("History");

const PREVIEW: *const u16 = w!("Preview");
const RECENTS: *const u16 = w!("Recents");
thread_local! {
    static SHOW_PREVIEW: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static KEEP_RECENT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

fn flag(name: *const u16, default: bool) -> bool {
    let mut value = 0u32;
    let mut len = 4;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            SETTINGS,
            name,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut len,
        )
    };
    if status == ERROR_SUCCESS {
        value == 1
    } else {
        default
    }
}

fn save(name: *const u16, enabled: bool) -> Result<(), &'static str> {
    let value = u32::from(enabled);
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            SETTINGS,
            name,
            REG_DWORD,
            (&value as *const u32).cast(),
            4,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err("Windows could not save this preference.")
    }
}

pub fn load() {
    crate::history::set_enabled(flag(HISTORY, false));
    SHOW_PREVIEW.set(flag(PREVIEW, true));
    KEEP_RECENT.set(flag(RECENTS, true));
}
pub fn preview() -> bool {
    SHOW_PREVIEW.get()
}
pub fn recents() -> bool {
    KEEP_RECENT.get()
}
pub fn toggle_preview() -> Result<(), &'static str> {
    let value = !preview();
    save(PREVIEW, value)?;
    SHOW_PREVIEW.set(value);
    Ok(())
}
pub fn toggle_recents() -> Result<(), &'static str> {
    let value = !recents();
    save(RECENTS, value)?;
    KEEP_RECENT.set(value);
    Ok(())
}
pub fn toggle_history() -> Result<(), &'static str> {
    let enable = !crate::history::enabled();
    if enable {
        crate::history::folder()?;
    }
    save(HISTORY, enable)?;
    crate::history::set_enabled(enable);
    Ok(())
}

fn command() -> Result<Vec<u16>, &'static str> {
    let exe = std::env::current_exe().map_err(|_| "Could not find this copy of QuickSnip.")?;
    let command = "\""
        .encode_utf16()
        .chain(exe.as_os_str().encode_wide())
        .chain("\" --tray\0".encode_utf16())
        .collect::<Vec<_>>();
    if command.len() > 260 {
        return Err("Move QuickSnip to a shorter path to start it with Windows.");
    }
    Ok(command)
}

pub fn starts_at_login() -> Result<bool, &'static str> {
    let mut value = [0u16; 260];
    let mut len = size_of_val(&value) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            APP,
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut len,
        )
    };
    match status {
        ERROR_FILE_NOT_FOUND => Ok(false),
        ERROR_SUCCESS if value.get(..len as usize / 2) == Some(command()?.as_slice()) => Ok(true),
        _ => Err("A different QuickSnip startup entry is already registered."),
    }
}

pub fn toggle_startup() -> Result<(), &'static str> {
    let status = if starts_at_login()? {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, APP) }
    } else {
        let cmd = command()?;
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                APP,
                REG_SZ,
                cmd.as_ptr().cast(),
                size_of_val(cmd.as_slice()) as u32,
            )
        }
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err("Windows could not update the startup entry.")
    }
}
