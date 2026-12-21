//! Specialised actions run after the selection panels have disappeared.
use crate::{clipboard, editor, image::Image, ocr, tray};
use std::{
    cell::RefCell,
    sync::mpsc::{self, Receiver, TryRecvError},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::DataExchange::GetClipboardSequenceNumber,
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Copy,
    Pin,
    Edit,
    Text,
    Scroll,
}
pub const OCR_READY: u32 = WM_APP + 30;

pub unsafe fn publish(owner: HWND, image: Image) -> Result<(), &'static str> {
    clipboard::copy(
        owner,
        &image.pixels,
        image.width,
        0,
        0,
        image.width,
        image.height,
    )?;
    crate::after_copy::present(owner, image);
    Ok(())
}

struct Pending {
    receiver: Receiver<Result<String, &'static str>>,
    sequence: u32,
}
thread_local! { static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) }; }

pub unsafe fn dispatch(owner: HWND, mode: Mode, image: Image) -> Result<(), &'static str> {
    match mode {
        Mode::Edit | Mode::Pin => editor::open(image, mode == Mode::Edit),
        Mode::Text => {
            if PENDING.with_borrow(Option::is_some) {
                return Err("Still reading the previous selection. Please try again in a moment.");
            }
            let (tx, receiver) = mpsc::channel();
            let sequence = GetClipboardSequenceNumber();
            let controller = owner as usize;
            std::thread::Builder::new()
                .name("text recognition".into())
                .spawn(move || {
                    if tx.send(ocr::recognize(&image)).is_ok() {
                        PostMessageW(controller as HWND, OCR_READY, 0, 0);
                    }
                })
                .map_err(|_| "Could not start Windows text recognition.")?;
            PENDING.replace(Some(Pending { receiver, sequence }));
            Ok(())
        }
        Mode::Copy => publish(owner, image),
        Mode::Scroll => Err("Select a scrolling region to begin."),
    }
}

pub unsafe fn finish_text(owner: HWND) {
    let Some(job) = PENDING.take() else {
        return;
    };
    let result = match job.receiver.try_recv() {
        Ok(result) => result.and_then(|text| clipboard::copy_text(owner, &text, job.sequence)),
        Err(TryRecvError::Disconnected) => Err("The text recognition worker stopped."),
        Err(TryRecvError::Empty) => {
            PENDING.replace(Some(job));
            return;
        }
    };
    match result {
        Ok(()) => tray::notify(owner, "Text copied to the clipboard."),
        Err(error) => tray::notify(owner, error),
    }
}
