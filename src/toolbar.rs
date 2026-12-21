//! The guided selection toolbar is a separate popup. It takes mouse capture
//! only for its own clicks and leaves keyboard focus on the selection panel.
use crate::{
    actions::Mode,
    area::{Area, Point},
};
use std::{
    cell::Cell,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
};

const CLASS: *const u16 = w!("QuickSnip.Toolbar.1");
const UNAVAILABLE: &str = "Could not open the capture toolbar.";
const WIDTH: i32 = 508;
const HEIGHT: i32 = 52;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Mode(Mode),
    Grip,
    Close,
}

// Left and right edges in DIPs, Segoe Fluent Icons glyph and visible name.
const BUTTONS: [(Target, i32, i32, u16, &str); 6] = [
    (Target::Mode(Mode::Copy), 30, 116, 0xe8c8, "Copy"),
    (Target::Mode(Mode::Edit), 119, 197, 0xe70f, "Edit"),
    (Target::Mode(Mode::Pin), 200, 272, 0xe718, "Pin"),
    (Target::Mode(Mode::Text), 275, 355, 0xe8d2, "Text"),
    (Target::Mode(Mode::Scroll), 358, 448, 0xe74b, "Scroll"),
    (Target::Close, 463, 499, 0xe711, ""),
];

#[derive(Clone, Copy)]
struct Layout {
    work: Area,
    dpi: i32,
}
impl Layout {
    fn new(work: Area, dpi: i32) -> Self {
        // Fit the whole bar even on narrow portrait screens at high scaling.
        let fit = (work.width() * 96 / WIDTH).min(work.height() * 96 / HEIGHT);
        Self {
            work,
            dpi: dpi.min(fit).max(1),
        }
    }
    fn px(self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }
    fn client(self) -> Area {
        Area::between((0, 0), (self.px(WIDTH), self.px(HEIGHT)))
    }
    fn place(self, origin: Option<Point>) -> Area {
        let area = self.client();
        let (x, y) = origin.unwrap_or((
            self.work.x + (self.work.width() - area.width()) / 2,
            self.work.y + self.px(18),
        ));
        let x = x.max(self.work.x).min(self.work.right - area.width());
        let y = y.max(self.work.y).min(self.work.bottom - area.height());
        area.translated(x, y)
    }
    fn button(self, left: i32, right: i32) -> Area {
        Area::between((self.px(left), self.px(8)), (self.px(right), self.px(44)))
    }
    fn hit(self, point: Point) -> Option<Target> {
        if self.button(1, 29).contains(point) {
            return Some(Target::Grip);
        }
        BUTTONS.iter().find_map(|&(target, left, right, ..)| {
            self.button(left, right).contains(point).then_some(target)
        })
    }
}

#[derive(Clone, Copy)]
struct Bar {
    owner: HWND,
    layout: Layout,
    mode: Mode,
    hot: Option<Target>,
    pressed: Option<(Target, Point)>,
}

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(null_mut()) };
    static ACTIVE: Cell<Option<Bar>> = const { Cell::new(None) };
}

pub unsafe fn register() -> bool {
    RegisterClassW(&WNDCLASSW {
        hInstance: GetModuleHandleW(null()),
        lpfnWndProc: Some(window_proc),
        lpszClassName: CLASS,
        ..Default::default()
    }) != 0
}

unsafe fn window(r: Area) -> Result<HWND, &'static str> {
    if !WINDOW.get().is_null() {
        return Ok(WINDOW.get());
    }
    let hwnd = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        CLASS,
        w!("QuickSnip capture modes"),
        WS_POPUP,
        r.x,
        r.y,
        r.width(),
        r.height(),
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hwnd.is_null() {
        return Err(UNAVAILABLE);
    }
    // Also hide the entire popup at drag start, before requesting any pixels.
    SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    WINDOW.set(hwnd);
    Ok(hwnd)
}

pub unsafe fn show(owner: HWND, mode: Mode) -> Result<(), &'static str> {
    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return Err(UNAVAILABLE);
    }
    let (mut dx, mut dy) = (96, 96);
    if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 {
        dx = 96;
    }
    let w = info.rcWork;
    let layout = Layout::new(
        Area::between((w.left, w.top), (w.right, w.bottom)),
        dx as i32,
    );
    let r = layout.place(None);
    let hwnd = window(r)?;
    let diameter = layout.px(24);
    let region = CreateRoundRectRgn(0, 0, r.width() + 1, r.height() + 1, diameter, diameter);
    if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
        // Only a successful call transfers ownership to the window.
        DeleteObject(region);
    }
    ACTIVE.set(Some(Bar {
        owner,
        layout,
        mode,
        hot: None,
        pressed: None,
    }));
    if SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        r.x,
        r.y,
        r.width(),
        r.height(),
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    ) == 0
    {
        hide();
        return Err(UNAVAILABLE);
    }
    InvalidateRect(hwnd, null(), 0);
    Ok(())
}

pub unsafe fn select(mode: Mode) {
    if let Some(mut bar) = ACTIVE.get() {
        if bar.mode != mode {
            bar.mode = mode;
            ACTIVE.set(Some(bar));
            InvalidateRect(WINDOW.get(), null(), 0);
        }
    }
}

pub unsafe fn hide() {
    if ACTIVE.take().is_some() {
        let hwnd = WINDOW.get();
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        crate::hide_in_place(hwnd);
    }
}

pub unsafe fn destroy() {
    hide();
    let hwnd = WINDOW.take();
    if !hwnd.is_null() {
        DestroyWindow(hwnd);
    }
}

unsafe fn pointer(hwnd: HWND, mut bar: Bar, msg: u32, lp: LPARAM) {
    let point = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    let hit = bar.layout.hit(point);
    let old_hot = bar.hot;
    bar.hot = hit;
    match msg {
        WM_LBUTTONDOWN if hit.is_some() => {
            bar.pressed = hit.map(|target| (target, point));
            ACTIVE.set(Some(bar));
            SetCapture(hwnd);
        }
        WM_LBUTTONUP => {
            let pressed = bar.pressed.take().map(|(target, _)| target);
            ACTIVE.set(Some(bar));
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if hit == pressed {
                match hit {
                    Some(Target::Mode(mode)) => crate::overlay::choose(mode),
                    Some(Target::Close) => {
                        PostMessageW(bar.owner, crate::CANCEL, 0, 0);
                    }
                    _ => {}
                }
            }
        }
        WM_MOUSEMOVE => {
            let moving = matches!(bar.pressed, Some((Target::Grip, _)));
            let cursor = match hit {
                _ if moving => IDC_SIZEALL,
                Some(Target::Grip) => IDC_SIZEALL,
                Some(_) => IDC_HAND,
                _ => IDC_ARROW,
            };
            SetCursor(LoadCursorW(null_mut(), cursor));
            if let Some((Target::Grip, (dx, dy))) = bar.pressed {
                let mut p = POINT {
                    x: point.0,
                    y: point.1,
                };
                if ClientToScreen(hwnd, &mut p) != 0 {
                    let r = bar.layout.place(Some((p.x - dx, p.y - dy)));
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        r.x,
                        r.y,
                        0,
                        0,
                        SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                return;
            }
            if old_hot == hit {
                return;
            }
            if old_hot.is_none() {
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
            ACTIVE.set(Some(bar));
        }
        WM_MOUSELEAVE | WM_CAPTURECHANGED | WM_CANCELMODE => {
            // Releasing our own click sends WM_CAPTURECHANGED synchronously.
            // Retain hover while the pointer is still over the control.
            if msg == WM_CAPTURECHANGED && bar.pressed.is_none() {
                return;
            }
            bar.hot = None;
            if msg != WM_MOUSELEAVE {
                bar.pressed = None;
            }
            ACTIVE.set(Some(bar));
            if msg == WM_CANCELMODE && GetCapture() == hwnd {
                ReleaseCapture();
            }
        }
        _ => return,
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            if let Some(bar) = ACTIVE.get() {
                paint::draw(dc, bar);
            }
            EndPaint(hwnd, &ps);
        }
        WM_PRINTCLIENT => {
            if let Some(bar) = ACTIVE.get() {
                paint::draw(wp as HDC, bar);
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_CAPTURECHANGED
        | WM_CANCELMODE => {
            if let Some(bar) = ACTIVE.get() {
                pointer(hwnd, bar, msg, lp);
            }
        }
        WM_CLOSE | WM_RBUTTONDOWN => {
            if let Some(bar) = ACTIVE.get() {
                PostMessageW(bar.owner, crate::CANCEL, 0, 0);
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

mod paint;
#[cfg(test)]
mod tests;
