//! Interactive PNG export. This path runs only for an explicit Save action.
use crate::{history, image::Image};
use std::{
    ffi::OsString,
    fs::{self, File},
    io,
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, SYSTEMTIME},
        Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
        System::SystemInformation::GetLocalTime,
        UI::Controls::Dialogs::*,
    },
};

fn filename(t: SYSTEMTIME) -> String {
    format!(
        "QuickSnip {:04}-{:02}-{:02} {:02}.{:02}.{:02}.{:03}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

/// Windows remembers the most recent save folder. Never change the working
/// directory or hand the encoder a path until the user has accepted it.
pub unsafe fn as_png(owner: HWND, image: &Image) -> Result<(), &'static str> {
    let mut now = SYSTEMTIME::default();
    GetLocalTime(&mut now);
    let mut buffer = vec![0u16; 32768];
    for (dst, src) in buffer.iter_mut().zip(filename(now).encode_utf16()) {
        *dst = src;
    }
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: w!("Save screenshot"),
        lpstrFilter: w!("PNG image (*.png)\0*.png\0"),
        lpstrDefExt: w!("png"),
        nFilterIndex: 1,
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_EXPLORER
            | OFN_PATHMUSTEXIST
            | OFN_OVERWRITEPROMPT
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY
            | OFN_NOREADONLYRETURN,
        ..Default::default()
    };
    if GetSaveFileNameW(&mut dialog) == 0 {
        return if CommDlgExtendedError() == 0 {
            Ok(()) // Cancel
        } else {
            Err("Windows could not open the Save dialog.")
        };
    }
    let len = buffer
        .iter()
        .position(|&c| c == 0)
        .ok_or("Invalid file name.")?;
    let path = PathBuf::from(OsString::from_wide(&buffer[..len]));
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("Choose a file name ending in .png.");
    }
    write_png(&path, image)
        .map_err(|_| "Could not save the PNG. Check the location or use a new name.")
}

// Avoid replacing a destination that changed while the PNG was being encoded.
fn destination(path: &Path) -> io::Result<Option<(u64, u64, u64)>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !m.permissions().readonly() => Ok(Some((
            m.creation_time(),
            m.last_write_time(),
            m.file_size(),
        ))),
        Ok(_) => Err(io::ErrorKind::PermissionDenied.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn write_png(path: &Path, image: &Image) -> io::Result<()> {
    let confirmed = destination(path)?;
    // Keep the staging file on the target volume. create_new protects any
    // existing file even if two requests happen to pick the same name.
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = path.with_file_name(format!(".quicksnip-{}-{nonce}.tmp", std::process::id()));
    let file = File::create_new(&temp)?;
    let result = (|| {
        history::encode(&file, None, image)?;
        file.sync_all()?;
        drop(file);
        if destination(path)? != confirmed {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let flags = if confirmed.is_some() {
            MOVEFILE_WRITE_THROUGH | MOVEFILE_REPLACE_EXISTING
        } else {
            MOVEFILE_WRITE_THROUGH
        };
        let wide = |p: &Path| {
            p.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        if unsafe { MoveFileExW(wide(&temp).as_ptr(), wide(path).as_ptr(), flags) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filename_uses_local_date_and_milliseconds() {
        let time = SYSTEMTIME {
            wYear: 2026,
            wMonth: 2,
            wDay: 9,
            wHour: 8,
            wMinute: 1,
            wSecond: 42,
            wMilliseconds: 7,
            ..Default::default()
        };
        assert_eq!(filename(time), "QuickSnip 2026-02-09 08.01.42.007.png");
    }

    #[test]
    fn export_omits_history_metadata_and_preserves_original_on_failure() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("quicksnip-save-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("saved image 画像.png");
        let mut image = Image {
            width: 1,
            height: 1,
            pixels: vec![0xff123456],
        };
        write_png(&path, &image).unwrap();
        let original = fs::read(&path).unwrap();
        let mut reader = png::Decoder::new(io::Cursor::new(&original))
            .read_info()
            .unwrap();
        assert!(reader.info().uncompressed_latin1_text.is_empty());
        let mut bytes = [0u8; 3];
        reader.next_frame(&mut bytes).unwrap();
        assert_eq!(bytes, [0x12, 0x34, 0x56]);
        image.pixels.clear();
        assert!(write_png(&path, &image).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        image.pixels.push(0xffccbbaa);
        write_png(&path, &image).unwrap();
        assert_ne!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
