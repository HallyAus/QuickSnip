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

pub fn load_history() -> bool {
    let mut enabled = 0u32;
    let mut len = 4;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            SETTINGS,
            HISTORY,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut enabled as *mut u32).cast(),
            &mut len,
        )
    };
    status == ERROR_SUCCESS && enabled == 1
}

pub fn toggle_history() -> Result<(), &'static str> {
    let enable = !crate::history::enabled();
    if enable {
        crate::history::folder()?;
    }
    let value = u32::from(enable);
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            SETTINGS,
            HISTORY,
            REG_DWORD,
            (&value as *const u32).cast(),
            4,
        )
    };
    if status != ERROR_SUCCESS {
        return Err("Could not save the history preference.");
    }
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
