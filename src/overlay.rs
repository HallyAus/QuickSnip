use crate::{
    alert,
    area::{Area, Point},
    capture::{self, Frame},
    gpu, live, tray, CANCEL, COPY,
};
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const CLASS: *const u16 = w!("QuickSnip.Selection.1");
struct Panel {
    hwnd: HWND,
    area: Area,
    frame: Option<Frame>,
    layer: Option<live::Layer>,
    dpi: i32,
    font: HFONT,
    repaint: Cell<bool>,
    painted: Cell<Option<(Area, Point)>>,
}
struct Session {
    action: crate::actions::Mode,
    owner: HWND,
    panels: Vec<Panel>,
    anchor: Option<Point>,
    pointer: Point,
    pending: Option<(HWND, gpu::Pending)>,
}
thread_local! {static STATE:RefCell<Option<Session>>=const{RefCell::new(None)};}
thread_local! {static CACHE:RefCell<Vec<Panel>>=const{RefCell::new(Vec::new())};}
pub fn clear() {
    drop(CACHE.take());
}
pub unsafe fn warm() {
    if live::available() {
        if let Ok(areas) = capture::displays() {
            if let Ok(panels) = panels(areas, false) {
                CACHE.replace(panels);
            }
        }
    }
}
pub fn active() -> bool {
    STATE.with_borrow(|s| s.is_some())
}

pub unsafe fn register() -> bool {
    let class = WNDCLASSW {
        lpfnWndProc: Some(proc),
        lpszClassName: CLASS,
        hInstance: GetModuleHandleW(null()),
        hIcon: tray::icon(),
        hCursor: LoadCursorW(null_mut(), IDC_CROSS),
        ..Default::default()
    };
    RegisterClassW(&class) != 0
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            self.layer.take();
            DestroyWindow(self.hwnd);
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
    }
}

unsafe fn panels(areas: Vec<Area>, freeze: bool) -> Result<Vec<Panel>, &'static str> {
    if !freeze {
        let mut saved = CACHE.take();
        if saved.len() == areas.len() && areas.iter().all(|a| saved.iter().any(|p| p.area == *a)) {
            saved.sort_by_key(|p| p.area != areas[0]);
            return Ok(saved);
        }
    }
    let mut frames = if freeze {
        capture::grab(&areas)?
    } else {
        Vec::new()
    }
    .into_iter();
    let mut panels = Vec::new();
    for a in areas {
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | if freeze { 0 } else { WS_EX_NOREDIRECTIONBITMAP },
            CLASS,
            w!("QuickSnip selection"),
            WS_POPUP,
            a.x,
            a.y,
            a.width(),
            a.height(),
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd.is_null() {
            return Err("Could not open the selection overlay.");
        }
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&1i32 as *const i32).cast(),
            4,
        );
        let layer = if freeze {
            None
        } else {
            match live::Layer::new(hwnd, a) {
                Ok(l) => Some(l),
                Err(_) => {
                    DestroyWindow(hwnd);
                    drop(panels);
                    return Err("Windows Composition is unavailable.");
                }
            }
        };
        let dpi = GetDpiForWindow(hwnd) as i32;
        let font = if freeze {
            CreateFontW(
                -14 * dpi / 96,
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                w!("Segoe UI"),
            )
        } else {
            null_mut()
        };
        panels.push(Panel {
            hwnd,
            area: a,
            layer,
            frame: frames.next(),
            dpi,
            font,
            repaint: Cell::new(false),
            painted: Cell::new(None),
        });
    }
    Ok(panels)
}

unsafe fn visibility(windows: &[HWND], show: bool) {
    let style = SWP_NOMOVE
        | SWP_NOSIZE
        | SWP_NOACTIVATE
        | SWP_NOOWNERZORDER
        | if show {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW | SWP_NOZORDER
        };
    let mut batch = BeginDeferWindowPos(windows.len() as i32);
    for &hwnd in windows {
        if batch.is_null() {
            break;
        }
        batch = DeferWindowPos(batch, hwnd, HWND_TOPMOST, 0, 0, 0, 0, style);
    }
    if batch.is_null() || EndDeferWindowPos(batch) == 0 {
        for &hwnd in windows {
            ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}
pub unsafe fn begin(owner: HWND, freeze: bool) -> Result<(), &'static str> {
    let freeze = freeze || !live::available();
    let mut areas = capture::displays()?;
    let mut cursor = POINT::default();
    GetCursorPos(&mut cursor);
    let pointer = (cursor.x, cursor.y);
    areas.sort_by_key(|a| !a.contains(pointer));
    let panels = match panels(areas, freeze) {
        Ok(p) => p,
        Err(_) if !freeze => return begin(owner, true),
        Err(e) => return Err(e),
    };
    let windows = panels.iter().map(|p| p.hwnd).collect::<Vec<_>>();
    STATE.replace(Some(Session {
        action: crate::actions::Mode::Copy,
        owner,
        panels,
        anchor: None,
        pointer,
        pending: None,
    }));
    visibility(&windows, true);
    SetForegroundWindow(windows[0]);
    SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
    if freeze {
        for &hwnd in &windows {
            UpdateWindow(hwnd);
        }
    }
    Ok(())
}
pub unsafe fn begin_mode(
    owner: HWND,
    freeze: bool,
    mode: crate::actions::Mode,
) -> Result<(), &'static str> {
    begin(owner, freeze)?;
    STATE.with_borrow_mut(|state| {
        if let Some(session) = state {
            session.action = mode;
        }
    });
    Ok(())
}
pub unsafe fn end(owner: HWND, copy: bool) {
    let Some(mut s) = STATE.take() else { return };
    if !GetCapture().is_null() {
        ReleaseCapture();
    }
    let is_live = s.panels[0].layer.is_some();
    let windows = s.panels.iter().map(|p| p.hwnd).collect::<Vec<_>>();
    let selection = s.selection().filter(|_| copy);
    let mode = s.action;
    let scroll = mode == crate::actions::Mode::Scroll;
    let mut image = None;
    let (excluded, grab) = match s.pending.take() {
        Some((hwnd, pending)) => (
            Some(hwnd),
            selection
                .filter(|_| !scroll)
                .and_then(|a| pending.request(a)),
        ),
        None => (None, None),
    };
    if is_live {
        visibility(&windows, false);
    }
    let result = if let Some(area) = selection.filter(|_| !scroll) {
        let frames = s
            .panels
            .iter()
            .filter_map(|p| p.frame.as_ref())
            .collect::<Vec<_>>();
        let dib = if frames.is_empty() {
            capture::live_dib(area, grab, s.panels.iter().map(|p| p.area))
        } else {
            capture::frozen_dib(&frames, area)
        };
        dib.and_then(|dib| {
            if mode == crate::actions::Mode::Copy {
                dib.publish(owner)
            } else {
                image = Some(dib.to_image()?);
                Ok(())
            }
        })
    } else {
        Ok(())
    };

    if let Some(hwnd) = excluded {
        SetWindowDisplayAffinity(hwnd, WDA_NONE);
    }
    if is_live
        && s.panels
            .iter()
            .all(|p| p.layer.as_ref().unwrap().update(None).is_ok())
    {
        CACHE.replace(s.panels);
    } else if !is_live {
        visibility(&windows, false);
        // Detach the two full resolution surfaces per display once the UI
        // has finished reading them. Only the UI thread may destroy windows.
        if GdiFlush() != 0 {
            let frames = s
                .panels
                .iter_mut()
                .filter_map(|p| p.frame.take())
                .collect::<Vec<_>>();
            let _ = std::thread::Builder::new()
                .name("release frames".into())
                .spawn(move || drop(frames));
        }
    }
    let result = result.and_then(|_| {
        if let Some(area) = selection.filter(|_| scroll) {
            crate::scroll::start(area, owner)
        } else if let Some(image) = image {
            crate::actions::dispatch(owner, mode, image)
        } else {
            Ok(())
        }
    });
    if let Err(e) = result {
        alert(e)
    }
}
impl Session {
    fn selection(&self) -> Option<Area> {
        let start = self.anchor?;
        let r = Area::between(start, self.pointer);
        if r.empty() {
            return None;
        }
        Some(crate::area::snap_edges(
            start,
            self.pointer,
            self.panels.iter().map(|p| p.area),
        ))
    }
    unsafe fn drag(&mut self, pt: Point) {
        if self.pointer == pt {
            return;
        }
        self.pointer = pt;
        let new = self.selection();
        for panel in &self.panels {
            let a = panel.area;
            if let Some(layer) = &panel.layer {
                if layer.update(new.map(|s| s.translated(-a.x, -a.y))).is_err() {
                    PostMessageW(self.owner, CANCEL, 0, 0);
                }
                continue;
            }
            // One outstanding paint per affected display is enough. Derive
            // damage from what was actually drawn, not intermediate inputs.
            if !panel.repaint.get()
                && (panel.painted.get().is_some() || panel.visible(new).is_some())
            {
                panel.repaint.set(true);
                if RedrawWindow(panel.hwnd, null(), null_mut(), RDW_INTERNALPAINT) == 0 {
                    InvalidateRect(panel.hwnd, null(), 0);
                }
            }
        }
    }
}
impl Panel {
    fn visible(&self, selection: Option<Area>) -> Option<Area> {
        selection.filter(|r| self.area.intersection(r.grow(4)).is_some())
    }

    unsafe fn damage(&self, session: &Session) {
        if !self.repaint.replace(false) {
            return;
        }
        let current = self
            .visible(session.selection())
            .map(|r| (r, session.pointer));
        let previous = self.painted.replace(current);
        let invalidate = |r: Area| {
            if let Some(hit) = self.area.intersection(r) {
                InvalidateRect(
                    self.hwnd,
                    &hit.translated(-self.area.x, -self.area.y).rect(),
                    0,
                );
            }
        };
        for (from, to) in [(previous, current), (current, previous)] {
            if let Some((rect, pt)) = from {
                if let Some((other, _)) = to {
                    rect.grow(4).outside(other.grow(-4), invalidate)
                } else {
                    invalidate(rect.grow(4))
                }
                if let Some(b) = self.badge(pt) {
                    invalidate(b)
                }
            }
        }
    }
    fn badge(&self, pt: Point) -> Option<Area> {
        let a = self.area;
        if !a.contains(pt) {
            return None;
        }
        let (w, h, g) = (144 * self.dpi / 96, 32 * self.dpi / 96, 18 * self.dpi / 96);
        let x = if pt.0 + w + g < a.right {
            pt.0 + g
        } else {
            pt.0 - g - w
        };
        let y = if pt.1 + h + g < a.bottom {
            pt.1 + g
        } else {
            pt.1 - g - h
        };
        Some(Area::between((x, y), (x + w, y + h)))
    }
    unsafe fn paint(&self, dc: HDC, dirty: Area, session: &Session) {
        let a = self.area;
        let local = |r: Area| r.translated(-a.x, -a.y);
        let selected = session.selection().map(local);
        let Some(frame) = &self.frame else { return };
        frame.paint(dc, dirty, selected);
        if let Some(s) = selected {
            let brush = GetStockObject(DC_BRUSH);
            SetDCBrushColor(dc, 0x00322314);
            FrameRect(dc, &s.grow(3).rect(), brush);
            SetDCBrushColor(dc, 0x00e3edd5);
            FrameRect(dc, &s.grow(2).rect(), brush);
            SetDCBrushColor(dc, 0x00b6d42a);
            FrameRect(dc, &s.grow(1).rect(), brush);
            if let Some(b) = self.badge(session.pointer).map(local) {
                let mut rect = b.rect();
                SetDCBrushColor(dc, 0x00322314);
                FillRect(dc, &rect, brush);
                SetTextColor(dc, 0x00ffffff);
                SetBkMode(dc, TRANSPARENT as i32);
                let old = SelectObject(dc, self.font);
                let label = format!("{} × {} px", s.width(), s.height())
                    .encode_utf16()
                    .collect::<Vec<_>>();
                DrawTextW(
                    dc,
                    label.as_ptr(),
                    label.len() as i32,
                    &mut rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                SelectObject(dc, old);
            }
        }
    }
}
unsafe fn request(msg: u32) {
    STATE.with_borrow(|s| {
        if let Some(s) = s {
            PostMessageW(s.owner, msg, 0, 0);
        }
    });
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            STATE.with_borrow(|v| {
                if let Some(s) = v {
                    if let Some(panel) = s.panels.iter().find(|p| p.hwnd == hwnd) {
                        panel.damage(s)
                    }
                }
            });
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let r = ps.rcPaint;
            let dirty = Area::between((r.left, r.top), (r.right, r.bottom));
            if !dirty.empty() {
                STATE.with_borrow(|v| {
                    if let Some(s) = v {
                        if let Some(p) = s.panels.iter().find(|p| p.hwnd == hwnd) {
                            p.paint(dc, dirty, s)
                        }
                    }
                });
            }
            EndPaint(hwnd, &ps);
        }
        WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
            if msg == WM_LBUTTONDOWN {
                SetCapture(hwnd);
                let can_use = STATE.with_borrow(|state| {
                    let s = state.as_ref()?;
                    if s.action == crate::actions::Mode::Scroll {
                        return None;
                    }
                    let p = s
                        .panels
                        .iter()
                        .find(|p| p.hwnd == hwnd && p.layer.is_some())?;
                    Some(p.area)
                });
                if let Some(output) = can_use {
                    // Exclude only this overlay while dragging. If Windows
                    // cannot do that, the ordinary screen read runs on release.
                    let affinity = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
                    if affinity != 0 {
                        let pending = gpu::start(output);
                        if pending.is_none() {
                            SetWindowDisplayAffinity(hwnd, WDA_NONE);
                        }
                        STATE.with_borrow_mut(|s| {
                            if let Some(s) = s {
                                s.pending = pending.map(|rx| (hwnd, rx));
                            }
                        });
                    }
                }
            }
            let mut finish = false;
            STATE.with_borrow_mut(|state| {
                let Some(s) = state else { return };
                let Some(p) = s.panels.iter().find(|p| p.hwnd == hwnd) else {
                    return;
                };
                let a = p.area;
                let pt = (a.x + lp as i16 as i32, a.y + (lp >> 16) as i16 as i32);
                if msg == WM_LBUTTONDOWN {
                    s.anchor = Some(pt);
                    s.pointer = pt;
                } else if let Some(start) = s.anchor {
                    if msg == WM_LBUTTONUP && !Area::between(start, pt).empty() {
                        // Nothing else will paint this selection. Use the final coordinates.
                        s.pointer = pt;
                        finish = true;
                    } else {
                        s.drag(pt);
                        if msg == WM_LBUTTONUP {
                            s.anchor = None;
                        }
                    }
                }
            });
            if finish {
                request(COPY)
            } else if msg == WM_LBUTTONUP {
                let cancel = STATE.with_borrow_mut(|s| s.as_mut().and_then(|s| s.pending.take()));
                if let Some((win, _)) = cancel {
                    SetWindowDisplayAffinity(win, WDA_NONE);
                }
                ReleaseCapture();
            }
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => request(CANCEL),
        WM_KEYDOWN => {
            use crate::actions::Mode;
            let mode = match wp as u16 {
                VK_P => Mode::Pin,
                VK_E => Mode::Edit,
                VK_T => Mode::Text,
                VK_S => Mode::Scroll,
                VK_C => Mode::Copy,
                _ => return 0,
            };
            STATE.with_borrow_mut(|s| {
                if let Some(s) = s {
                    s.action = mode;
                }
            });
        }
        WM_ACTIVATEAPP if wp == 0 => request(CANCEL),
        WM_CAPTURECHANGED
            if STATE.with_borrow(|s| s.as_ref().is_some_and(|s| s.anchor.is_some())) =>
        {
            request(CANCEL)
        }
        WM_CLOSE | WM_RBUTTONDOWN | WM_CANCELMODE => request(CANCEL),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
#[path = "workflow.rs"]
pub(crate) mod workflow;
