//! A single, transient preview. The owner emits it only after the image is
//! on the clipboard. Nothing here registers a keyboard hook or takes focus.
mod paint;

use crate::{
    area::{Area, Point},
    image::Image,
};
use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    ptr::{null, null_mut},
    rc::Rc,
    sync::Arc,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
};

const CLASS: *const u16 = w!("QuickSnip.Preview.1");
const TIMEOUT: u32 = 8000;
const CANNOT_OPEN: &str = "Could not display the preview. Your snip is still on the clipboard.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Image,
    Edit,
    Pin,
    Save,
    Close,
}

#[derive(Clone, Copy)]
struct Layout {
    dpi: i32,
    frame: Area,
    image: Area,
    close: Area,
    buttons: [Area; 3],
}

impl Layout {
    fn new(work: Area, dpi: i32) -> Self {
        // Preserve the proportions on a small monitor or a large scale factor.
        let dpi = dpi
            .min(work.width() * 96 / 384)
            .min(work.height() * 96 / 310)
            .max(1);
        let px = |n: i32| (n * dpi + 48) / 96;
        let corner = (work.right - px(16), work.bottom - px(16));
        let frame = Area::between((corner.0 - px(352), corner.1 - px(278)), corner);
        let region = |x, y, w, h| Area::between((px(x), px(y)), (px(x + w), px(y + h)));
        Self {
            dpi,
            frame,
            image: region(14, 48, 324, 168),
            close: region(310, 8, 32, 32),
            buttons: [
                region(14, 228, 114, 36),
                region(136, 228, 96, 36),
                region(240, 228, 98, 36),
            ],
        }
    }
    fn px(self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }
    fn hit(self, p: Point) -> Option<Action> {
        [
            (self.image, Action::Image),
            (self.close, Action::Close),
            (self.buttons[0], Action::Edit),
            (self.buttons[1], Action::Pin),
            (self.buttons[2], Action::Save),
        ]
        .into_iter()
        .find(|(r, _)| r.contains(p))
        .map(|(_, a)| a)
    }
}

struct Card {
    hwnd: HWND,
    layout: Layout,
    image: Arc<Image>,
    hover: Cell<Option<Action>>,
    pressed: Cell<Option<Action>>,
    tracking: Cell<bool>,
}

thread_local! {static CURRENT: RefCell<Option<Rc<Card>>> = const { RefCell::new(None) };}

pub unsafe fn register() -> bool {
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        lpszClassName: CLASS,
        hInstance: GetModuleHandleW(null()),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..Default::default()
    }) != 0
}

#[cfg(test)]
pub(crate) fn visible_image() -> Option<Arc<Image>> {
    CURRENT.with_borrow(|p| p.as_ref().map(|c| c.image.clone()))
}

pub unsafe fn dismiss() {
    // Release the thread-local borrow before entering any reentrant window calls.
    if let Some(card) = CURRENT.take() {
        KillTimer(card.hwnd, 1);
        DestroyWindow(card.hwnd);
    }
}

pub unsafe fn destroy() {
    dismiss();
}

pub unsafe fn show(image: Arc<Image>) -> Result<(), &'static str> {
    dismiss();
    if image.width == 0
        || image.height == 0
        || image.width.max(image.height) > i32::MAX as usize
        || image.width.checked_mul(image.height) != Some(image.pixels.len())
    {
        return Err(CANNOT_OPEN);
    }
    let mut point = POINT::default();
    GetCursorPos(&mut point);
    let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return Err(CANNOT_OPEN);
    }
    let r = info.rcWork;
    let (mut x, mut y) = (96, 96);
    let dpi = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) == 0 {
        x as i32
    } else {
        96
    };
    let layout = Layout::new(Area::between((r.left, r.top), (r.right, r.bottom)), dpi);
    let frame = layout.frame;
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        CLASS,
        w!("QuickSnip preview"),
        WS_POPUP,
        frame.x,
        frame.y,
        frame.width(),
        frame.height(),
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hwnd.is_null() {
        return Err(CANNOT_OPEN);
    }
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE as u32,
        (&DWMWCP_ROUND as *const i32).cast(),
        4,
    );
    // The next capture dismisses us even if the compositor rejects exclusion.
    SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    let card = Rc::new(Card {
        hwnd,
        layout,
        image,
        hover: Cell::new(None),
        pressed: Cell::new(None),
        tracking: Cell::new(false),
    });
    CURRENT.replace(Some(card));
    if SetTimer(hwnd, 1, TIMEOUT, None) == 0 {
        dismiss();
        return Err(CANNOT_OPEN);
    }
    #[cfg(not(test))]
    crate::show_in_place(hwnd);
    Ok(())
}

unsafe fn invoke(card: &Card, action: Action) {
    // Hold a reference to the pixels across dismissal and any modal dialog.
    // Only the explicit Edit and Pin commands need a writable image.
    dismiss();
    let result = match action {
        Action::Close => return,
        Action::Save => crate::save::as_png(null_mut(), &card.image),
        Action::Image | Action::Edit | Action::Pin => {
            crate::editor::open((*card.image).clone(), action != Action::Pin)
        }
    };
    if let Err(error) = result {
        crate::alert(error);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(card) = CURRENT.with_borrow(Clone::clone).filter(|v| v.hwnd == hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    let point = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            if !dc.is_null() {
                paint::render(dc, &card, ps.rcPaint);
            }
            EndPaint(hwnd, &ps);
        }
        WM_MOUSEMOVE => {
            if !card.tracking.get() {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    ..Default::default()
                };
                if TrackMouseEvent(&mut track) != 0 {
                    card.tracking.set(true);
                    KillTimer(hwnd, 1);
                }
            }
            let hover = card.layout.hit(point);
            SetCursor(LoadCursorW(
                null_mut(),
                if hover.is_some() { IDC_HAND } else { IDC_ARROW },
            ));
            if card.hover.replace(hover) != hover {
                paint::refresh_actions(&card);
            }
        }
        WM_MOUSELEAVE => {
            card.tracking.set(false);
            card.hover.set(None);
            card.pressed.set(None);
            paint::refresh_actions(&card);
            if SetTimer(hwnd, 1, TIMEOUT, None) == 0 {
                dismiss();
            }
        }
        WM_LBUTTONDOWN => {
            card.pressed.set(card.layout.hit(point));
            paint::refresh_actions(&card);
        }
        WM_LBUTTONUP => {
            paint::refresh_actions(&card);
            if let Some(action) = card
                .pressed
                .take()
                .filter(|&a| card.layout.hit(point) == Some(a))
            {
                invoke(&card, action);
            }
        }
        WM_TIMER if wp == 1 && !card.tracking.get() => dismiss(),
        WM_CLOSE | WM_DISPLAYCHANGE | WM_DPICHANGED | WM_RBUTTONUP => dismiss(),
        WM_NCDESTROY => {
            CURRENT.take();
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests;
