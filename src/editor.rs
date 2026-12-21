//! Independent windows for pins and editing. They never enter the usual
//! drag to clipboard path and have no interaction with the tray message loop.
mod drawing;
mod layout;
mod paint;

use crate::{
    alert,
    area::{Area, Point},
    clipboard,
    image::Image,
    tray,
};
use drawing::{Document, Mark, Tool};
use layout::{Layout, Viewport};
use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const CLASS: *const u16 = w!("QuickSnip.Editor.1");
#[cfg(test)]
thread_local! { static TEST_WINDOW: Cell<HWND> = const { Cell::new(null_mut()) }; }
const STYLE: u32 = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
const ARROW: usize = 1;
const HIGHLIGHT: usize = 2;
const BLUR: usize = 3;
const UNDO: usize = 4;
const REDO: usize = 5;
const RESET: usize = 6;
const PIN: usize = 7;
const COPY: usize = 8;
const CLOSE: usize = 9;
const SAVE: usize = 10;
const BUTTONS: [(&str, i32); 8] = [
    ("Arrow", 88),
    ("Highlight", 106),
    ("Blur", 74),
    ("Undo", 63),
    ("Redo", 63),
    ("Reset", 63),
    ("Pin", 60),
    ("Copy", 88),
];

#[derive(Clone, Copy)]
enum Drag {
    Mark(Mark),
    Pan(Layout, Point),
}

struct View {
    doc: RefCell<Document>,
    size: Point,
    edit: Cell<bool>,
    copied: Cell<bool>,
    tool: Cell<Tool>,
    view: Cell<Viewport>,
    drag: Cell<Option<Drag>>,
    dpi: Cell<i32>,
}

pub unsafe fn register() -> bool {
    let class = WNDCLASSW {
        lpfnWndProc: Some(proc),
        lpszClassName: CLASS,
        hInstance: GetModuleHandleW(null()),
        hIcon: tray::icon(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..Default::default()
    };
    RegisterClassW(&class) != 0
}

pub unsafe fn open(image: Image, edit: bool) -> Result<(), &'static str> {
    if image.width == 0
        || image.height == 0
        || image.width.max(image.height) > 1 << 26
        || image.width.checked_mul(image.height) != Some(image.pixels.len())
    {
        return Err("The image dimensions are invalid.");
    }
    let mut pt = POINT::default();
    if !cfg!(test) {
        GetCursorPos(&mut pt);
    }
    let hwnd = CreateWindowExW(
        0,
        CLASS,
        w!("QuickSnip"),
        STYLE,
        pt.x,
        pt.y,
        1,
        1,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hwnd.is_null() {
        return Err("Could not open the image window.");
    }
    let view = Rc::new(View {
        size: (image.width as i32, image.height as i32),
        doc: RefCell::new(Document::new(image)),
        edit: Cell::new(edit),
        copied: Cell::new(false),
        tool: Cell::new(Tool::Arrow),
        view: Cell::new(Viewport::default()),
        drag: Cell::new(None),
        dpi: Cell::new(GetDpiForWindow(hwnd).max(96) as i32),
    });
    // The window owns one strong reference until WM_NCDESTROY. Message
    // handlers keep a separate reference when calling reentrant Win32 APIs.
    let raw = Rc::into_raw(view.clone());
    SetLastError(0);
    if SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize) == 0 && GetLastError() != 0 {
        drop(Rc::from_raw(raw));
        DestroyWindow(hwnd);
        return Err("Could not attach the image to the window.");
    }
    let dark = 1u32;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const u32).cast(),
        4,
    );
    for (i, (label, _)) in BUTTONS.iter().enumerate() {
        let label = label.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let btn = CreateWindowExW(
            0,
            w!("BUTTON"),
            label.as_ptr(),
            WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
            0,
            0,
            1,
            1,
            hwnd,
            (i + 1) as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        if btn.is_null() {
            DestroyWindow(hwnd);
            return Err("Could not create the editor controls.");
        }
    }
    if !view.show_mode(hwnd, edit) {
        DestroyWindow(hwnd);
        return Err("Could not position the image window.");
    }
    #[cfg(test)]
    TEST_WINDOW.set(hwnd);
    #[cfg(not(test))]
    {
        crate::show_in_place(hwnd);
        SetForegroundWindow(hwnd);
    }
    Ok(())
}

impl View {
    fn px(&self, n: i32) -> i32 {
        (n * self.dpi.get() + 48) / 96
    }
    fn toolbar(&self, width: i32) -> i32 {
        if !self.edit.get() {
            0
        } else if width < self.px(705) {
            self.px(90)
        } else {
            self.px(50)
        }
    }
    unsafe fn layout(&self, hwnd: HWND) -> Layout {
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        let margin = if self.edit.get() { self.px(14) } else { 0 };
        let top = self.toolbar(r.right) + margin;
        let bottom = r.bottom - margin - if self.edit.get() { self.px(32) } else { 0 };
        let canvas = Area::between(
            (margin, top),
            ((r.right - margin).max(margin + 1), bottom.max(top + 1)),
        );
        Layout::place(canvas, self.size, self.view.get())
    }

    unsafe fn show_mode(&self, hwnd: HWND, edit: bool) -> bool {
        let mut mon = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mon) == 0 {
            return false;
        }
        let r = mon.rcWork;
        let work_width = r.right - r.left;
        let work_height = r.bottom - r.top;
        let mut frame = RECT::default();
        AdjustWindowRectExForDpi(&mut frame, STYLE, 0, 0, self.dpi.get() as u32);
        let frame_width = frame.right - frame.left;
        let frame_height = frame.bottom - frame.top;
        let max_width = (work_width * 9 / 10 - frame_width).max(1);
        let max_height = (work_height * 9 / 10 - frame_height).max(1);
        let (w, h) = if edit {
            (
                (self.size.0 + self.px(28)).max(self.px(810)),
                (self.size.1 + self.px(110)).max(self.px(460)),
            )
        } else {
            let fit = Layout::place(
                Area::between((0, 0), (max_width, max_height)),
                self.size,
                Viewport::default(),
            );
            (
                fit.image.width().max(self.px(180)),
                fit.image.height().max(self.px(50)),
            )
        };
        let width = w.min(max_width) + frame_width;
        let height = h.min(max_height) + frame_height;
        if IsZoomed(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        // WM_GETMINMAXINFO runs inside SetWindowPos. Apply the new minimum
        // before shrinking an editor to a small pinned image.
        let previous = self.edit.replace(edit);
        if SetWindowPos(
            hwnd,
            if edit { HWND_NOTOPMOST } else { HWND_TOPMOST },
            r.left + (work_width - width) / 2,
            r.top + (work_height - height) / 2,
            width,
            height,
            SWP_NOACTIVATE,
        ) == 0
        {
            self.edit.set(previous);
            return false;
        }
        self.view.set(Viewport::default());
        if edit {
            SetWindowTextW(hwnd, w!("QuickSnip   •   Edit snip"));
        }
        self.arrange(hwnd);
        self.refresh(hwnd);
        true
    }

    unsafe fn arrange(&self, hwnd: HWND) {
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        let mut x = self.px(12);
        let mut y = self.px(8);
        let split = r.right < self.px(705);
        for (i, &(_, w)) in BUTTONS.iter().enumerate() {
            let id = i + 1;
            let button = GetDlgItem(hwnd, id as i32);
            if button.is_null() {
                continue;
            }
            if self.edit.get() {
                if id == UNDO {
                    if split {
                        x = self.px(12);
                        y += self.px(40);
                    } else {
                        x += self.px(10);
                    }
                }
                if id == PIN {
                    x = (r.right - self.px(12 + 60 + 6 + 88)).max(x);
                }
                SetWindowPos(
                    button,
                    null_mut(),
                    x,
                    y,
                    self.px(w),
                    self.px(34),
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                x += self.px(w + 6);
            } else {
                ShowWindow(button, SW_HIDE);
            }
        }
    }
    unsafe fn refresh(&self, hwnd: HWND) {
        if self.edit.get() {
            let (undo, redo, reset) = {
                let d = self.doc.borrow();
                (d.can_undo(), d.can_redo(), d.can_reset())
            };
            for (id, on) in [(UNDO, undo), (REDO, redo), (RESET, reset)] {
                let button = GetDlgItem(hwnd, id as i32);
                if !button.is_null() {
                    EnableWindow(button, i32::from(on));
                }
            }
            for id in 1..=BUTTONS.len() {
                let button = GetDlgItem(hwnd, id as i32);
                if !button.is_null() {
                    InvalidateRect(button, null(), 0);
                }
            }
        } else {
            SetWindowTextW(
                hwnd,
                if self.copied.get() {
                    w!("QuickSnip   •   Copied")
                } else {
                    w!("QuickSnip   •   Pinned   •   E to edit")
                },
            );
        }
        InvalidateRect(hwnd, null(), 0);
    }
    unsafe fn command(&self, hwnd: HWND, id: usize) {
        if self.drag.get().is_some() {
            return;
        }
        self.copied.set(false);
        match id {
            ARROW => self.tool.set(Tool::Arrow),
            HIGHLIGHT => self.tool.set(Tool::Highlight),
            BLUR => self.tool.set(Tool::Blur),
            UNDO => self.doc.borrow_mut().undo(),
            REDO => self.doc.borrow_mut().redo(),
            RESET => self.doc.borrow_mut().commit(None),
            PIN => {
                if !self.show_mode(hwnd, !self.edit.get()) {
                    alert("Could not switch window mode.")
                }
            }
            COPY => {
                let result = {
                    let d = self.doc.borrow();
                    let img = d.image();
                    clipboard::copy(hwnd, &img.pixels, img.width, 0, 0, img.width, img.height)
                };
                if let Err(e) = result {
                    alert(e)
                } else {
                    self.copied.set(true);
                    SetTimer(hwnd, 1, 1600, None);
                }
            }
            SAVE => {
                let image = self.doc.borrow().image().clone();
                if let Err(message) = crate::save::as_png(hwnd, &image) {
                    alert(message)
                }
            }
            CLOSE => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                return;
            }
            _ => return,
        }
        if IsWindowVisible(hwnd) != 0 {
            SetFocus(hwnd);
        }
        self.refresh(hwnd);
    }

    unsafe fn key(&self, hwnd: HWND, key: u16) {
        let control = down(VK_CONTROL);
        let edit = self.edit.get();
        let id = match key {
            VK_ESCAPE if self.drag.take().is_some() => {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                InvalidateRect(hwnd, null(), 0);
                return;
            }
            VK_ESCAPE => CLOSE,
            VK_C if control => COPY,
            VK_S if control => SAVE,
            VK_E if !edit => PIN,
            VK_P => PIN,
            VK_Z if edit && control && down(VK_SHIFT) => REDO,
            VK_Z if edit && control => UNDO,
            VK_Y if edit && control => REDO,
            VK_A if edit && !control => ARROW,
            VK_H if edit && !control => HIGHLIGHT,
            VK_B if edit && !control => BLUR,
            VK_0 | VK_NUMPAD0 | VK_OEM_PLUS | VK_OEM_MINUS | VK_ADD | VK_SUBTRACT
                if edit && self.drag.get().is_none() =>
            {
                let layout = self.layout(hwnd);
                self.view.set(match key {
                    VK_0 | VK_NUMPAD0 => Viewport::default(),
                    VK_OEM_PLUS | VK_ADD => layout.zoom(layout.center(), 1.25),
                    _ => layout.zoom(layout.center(), 0.8),
                });
                InvalidateRect(hwnd, null(), 0);
                return;
            }
            _ => return,
        };
        self.command(hwnd, id);
    }

    unsafe fn start(&self, hwnd: HWND, p: Point, pan: bool) {
        if !self.edit.get() {
            let mut pos = POINT::default();
            if GetCursorPos(&mut pos) != 0 {
                let packed = (pos.x as u16 as isize) | ((pos.y as u16 as isize) << 16);
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, packed);
            }
            return;
        }
        let layout = self.layout(hwnd);
        if !layout.canvas.contains(p) || self.drag.get().is_some() {
            return;
        }
        let drag = if pan {
            Drag::Pan(layout, p)
        } else {
            if !layout.image.contains(p) {
                return;
            }
            let start = layout.local(p);
            let radius = (self.px(2) as f64 / layout.scale).round().clamp(1.0, 16.0) as i32;
            Drag::Mark(Mark {
                start,
                end: start,
                tool: self.tool.get(),
                radius,
            })
        };
        SetFocus(hwnd);
        SetCapture(hwnd);
        if GetCapture() == hwnd {
            self.drag.set(Some(drag));
        }
    }
    unsafe fn motion(&self, hwnd: HWND, p: Point, finish: bool) {
        let Some(mut drag) = self.drag.get() else {
            return;
        };
        match &mut drag {
            Drag::Pan(layout, from) => self.view.set(layout.pan((p.0 - from.0, p.1 - from.1))),
            Drag::Mark(mark) => {
                mark.end = self.layout(hwnd).local(p);
                if finish {
                    self.doc.borrow_mut().commit(Some(*mark));
                    self.copied.set(false);
                }
            }
        }
        if finish {
            self.drag.set(None);
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            self.refresh(hwnd);
        } else {
            self.drag.set(Some(drag));
            InvalidateRect(hwnd, null(), 0);
        }
    }

    unsafe fn menu(&self, hwnd: HWND) {
        let mut p = POINT::default();
        if GetCursorPos(&mut p) == 0 {
            return;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        AppendMenuW(menu, MF_STRING, COPY, w!("&Copy\tCtrl+C"));
        AppendMenuW(menu, MF_STRING, SAVE, w!("&Save as PNG...\tCtrl+S"));
        AppendMenuW(
            menu,
            MF_STRING,
            PIN,
            if self.edit.get() {
                w!("&Pin above windows\tP")
            } else {
                w!("&Edit\tE")
            },
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, CLOSE, w!("&Close\tEsc"));
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            p.x,
            p.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        if choice != 0 {
            self.command(hwnd, choice as usize);
        }
    }
}

unsafe fn down(key: u16) -> bool {
    GetKeyState(key as i32) < 0
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const View;
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Rc::from_raw(raw));
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    Rc::increment_strong_count(raw);
    let v = Rc::from_raw(raw);
    let p = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => paint::window(hwnd, &v),
        WM_DRAWITEM if (1..=BUTTONS.len()).contains(&wp) && lp != 0 => {
            paint::button(&v, wp, &*(lp as *const DRAWITEMSTRUCT));
            return 1;
        }
        WM_SIZE => {
            v.arrange(hwnd);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_GETMINMAXINFO if lp != 0 => {
            let min = &mut (*(lp as *mut MINMAXINFO)).ptMinTrackSize;
            *min = if v.edit.get() {
                POINT {
                    x: v.px(415),
                    y: v.px(275),
                }
            } else {
                POINT {
                    x: v.px(180),
                    y: v.px(80),
                }
            };
        }
        WM_DPICHANGED if lp != 0 => {
            v.dpi.set((wp as u16 as i32).max(96));
            let r = *(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            v.arrange(hwnd);
            v.refresh(hwnd);
        }
        WM_COMMAND => v.command(hwnd, wp & 0xffff),
        WM_KEYDOWN => v.key(hwnd, wp as u16),
        WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
            v.start(hwnd, p, msg == WM_MBUTTONDOWN || down(VK_SPACE))
        }
        WM_MOUSEMOVE => v.motion(hwnd, p, false),
        WM_LBUTTONUP | WM_MBUTTONUP => v.motion(hwnd, p, true),
        WM_MOUSEWHEEL if v.edit.get() && v.drag.get().is_none() => {
            let l = v.layout(hwnd);
            let mut pt = POINT { x: p.0, y: p.1 };
            ScreenToClient(hwnd, &mut pt);
            let steps = ((wp >> 16) as i16) as f64 / 120.0;
            let delta = (steps * v.px(65) as f64).round() as i32;
            v.view.set(if down(VK_CONTROL) {
                l.zoom((pt.x, pt.y), 1.25_f64.powf(steps))
            } else if down(VK_SHIFT) {
                l.pan((delta, 0))
            } else {
                l.pan((0, delta))
            });
            InvalidateRect(hwnd, null(), 0);
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            v.drag.set(None);
            InvalidateRect(hwnd, null(), 0);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_CONTEXTMENU if v.drag.get().is_none() => v.menu(hwnd),
        WM_SETCURSOR if lp as u16 == HTCLIENT as u16 && wp == hwnd as usize => {
            let mut point = POINT::default();
            GetCursorPos(&mut point);
            ScreenToClient(hwnd, &mut point);
            let l = v.layout(hwnd);
            let cursor = if !v.edit.get() || down(VK_SPACE) {
                IDC_SIZEALL
            } else if l.image.contains((point.x, point.y)) && l.canvas.contains((point.x, point.y))
            {
                IDC_CROSS
            } else {
                IDC_ARROW
            };
            SetCursor(LoadCursorW(null_mut(), cursor));
            return 1;
        }
        WM_TIMER if wp == 1 => {
            KillTimer(hwnd, 1);
            v.copied.set(false);
            v.refresh(hwnd);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Requires a Windows desktop. Creates an invisible editor and an in-memory DIB."]
    fn hidden_editor_and_pin() {
        unsafe {
            assert!(register() || GetLastError() == ERROR_CLASS_ALREADY_EXISTS);
            let image = Image {
                width: 64,
                height: 48,
                pixels: vec![0xff223344; 64 * 48],
            };
            open(image.clone(), true).unwrap();
            let hwnd = TEST_WINDOW.take();
            assert!(!hwnd.is_null());
            assert_eq!(IsWindowVisible(hwnd), 0);
            let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const View;
            assert!(!raw.is_null());
            Rc::increment_strong_count(raw);
            let view = Rc::from_raw(raw);
            let command = |id| {
                SendMessageW(hwnd, WM_COMMAND, id, 0);
            };
            let button = |id: usize| GetDlgItem(hwnd, id as i32);
            assert_eq!(IsWindowEnabled(button(UNDO)), 0);
            for (id, tool) in [
                (ARROW, Tool::Arrow),
                (BLUR, Tool::Blur),
                (HIGHLIGHT, Tool::Highlight),
            ] {
                assert!(!button(id).is_null());
                command(id);
                assert_eq!(view.tool.get(), tool);
            }
            // Provide only window-local coordinates, without taking mouse
            // capture, moving the pointer, or posting system input.
            let target = view.layout(hwnd).image;
            view.drag.set(Some(Drag::Mark(Mark {
                start: (4, 4),
                end: (4, 4),
                radius: 2,
                tool: view.tool.get(),
            })));
            let end = (target.x + 16) as isize | (((target.y + 16) as isize) << 16);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, end);
            assert_ne!(IsWindowEnabled(button(UNDO)), 0);
            let marked = view.doc.borrow().image().clone();
            assert_ne!(marked, image);
            command(UNDO);
            assert_eq!(view.doc.borrow().image(), &image);
            command(REDO);
            assert_eq!(view.doc.borrow().image(), &marked);

            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let mut bits = null_mut();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 64,
                    biHeight: -48,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bitmap.is_null());
            let old = SelectObject(dc, bitmap);
            let layout = Layout::place(
                Area::between((0, 0), (64, 48)),
                view.size,
                Viewport::default(),
            );
            paint::canvas(dc, &view, layout);
            let base = GetPixel(dc, 0, 0);
            let highlighted = GetPixel(dc, 5, 5);
            let below = GetPixel(dc, 5, 42);
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            assert_eq!(base, 0x443322);
            assert_eq!(below, base);
            assert_ne!(highlighted, base);

            let topmost = || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            assert!(!topmost());
            command(PIN);
            assert!(topmost());
            assert!(!view.edit.get());
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert_eq!(
                GetWindowLongW(button(COPY), GWL_STYLE) as u32 & WS_VISIBLE,
                0
            );
            SendMessageW(hwnd, WM_KEYDOWN, VK_E as usize, 0);
            assert!(!topmost());
            assert!(view.edit.get());
            assert_ne!(
                GetWindowLongW(button(COPY), GWL_STYLE) as u32 & WS_VISIBLE,
                0
            );
            assert_eq!(view.doc.borrow().image(), &marked);
            command(RESET);
            assert_eq!(view.doc.borrow().image(), &image);
            let weak = Rc::downgrade(&view);
            drop(view);
            assert_ne!(DestroyWindow(hwnd), 0);
            assert_eq!(IsWindow(hwnd), 0);
            assert!(weak.upgrade().is_none());
        }
    }
}
