//! A preview is built from the capture's private pixels after publication.
//! Never reopen or inspect the Windows clipboard to render a preview.
use crate::{home, image::Image, preferences, preview, tray};
use std::{
    cell::Cell,
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, WM_APP},
};

pub const READY: u32 = WM_APP + 43;
pub const RETRY: usize = 44;
// A large preview may finish just after the first READY message. Wake
// the controller as soon as the pixels arrive, without waiting for RETRY.
// Only the channel carries pixels. A delayed message cannot supply an old
// image to a later capture, and the timer remains a fallback for a full queue.
pub(crate) struct PreviewSender {
    owner: usize,
    sender: mpsc::Sender<Image>,
}
pub(crate) fn preview_channel(owner: HWND) -> (PreviewSender, Receiver<Image>) {
    let (sender, rx) = mpsc::channel();
    (
        PreviewSender {
            owner: owner as usize,
            sender,
        },
        rx,
    )
}
impl PreviewSender {
    pub(crate) fn send(self, image: Image) {
        if self.sender.send(image).is_ok() && self.owner != 0 {
            unsafe {
                PostMessageW(self.owner as HWND, READY, 0, 0);
            }
        }
    }
}
pub enum Source {
    Ready(Arc<Image>),
    Bitmap(Box<dyn FnOnce() -> Image>),
    Gpu(Receiver<Image>),
}
struct Pending {
    source: Source,
    show: bool,
    retries: u8,
}
thread_local! {static PENDING:Cell<Option<Pending>>=const {Cell::new(None)};}

pub fn enabled() -> bool {
    preferences::preview() || preferences::recents()
}
pub unsafe fn schedule(owner: HWND, source: Source) {
    cancel(owner);
    PENDING.set(Some(Pending {
        source,
        show: preferences::preview(),
        retries: 0,
    }));
    if PostMessageW(owner, READY, 0, 0) == 0 {
        receive(owner);
    }
}

pub unsafe fn cancel(owner: HWND) {
    if PENDING.take().is_some_and(|job| job.retries != 0) {
        KillTimer(owner, RETRY);
    }
}

pub fn suppress_card() {
    if let Some(mut job) = PENDING.take() {
        job.show = false;
        PENDING.set(Some(job));
    }
}

pub unsafe fn receive(owner: HWND) {
    let Some(mut job) = PENDING.take() else {
        return;
    };
    if job.retries != 0 {
        KillTimer(owner, RETRY);
    }
    if crate::overlay::active() || crate::scroll::active() || !enabled() {
        return;
    }
    let image = match job.source {
        Source::Ready(pixels) => pixels,
        Source::Bitmap(convert) => Arc::new(convert()),
        Source::Gpu(ref pixels) => match pixels.try_recv() {
            Ok(image) => Arc::new(image),
            Err(TryRecvError::Empty) if job.retries < 12 => {
                if SetTimer(owner, RETRY, 10, None) != 0 {
                    job.retries += 1;
                    PENDING.set(Some(job));
                }
                return;
            }
            Err(_) => return,
        },
    };
    display(owner, image, job.show);
}
pub(crate) unsafe fn present(owner: HWND, image: Image) {
    display(owner, Arc::new(image), true);
}
unsafe fn display(owner: HWND, image: Arc<Image>, show: bool) {
    if preferences::recents() {
        home::remember(image.clone());
    }
    if show && preferences::preview() {
        if let Err(e) = preview::show(image) {
            tray::notify(owner, e);
        }
    }
}
