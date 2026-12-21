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
// Prebuild both vectors once per display configuration. Win32 may call
// our window procedure inside EndDeferWindowPos, so do not borrow STATE
// across window management calls.
struct Prepared {
    displays: Vec<Area>,
    panels: Vec<Panel>,
    windows: std::rc::Rc<[HWND]>,
}
impl Prepared {
    unsafe fn create(freeze: bool) -> Result<Self, &'static str> {
        let displays = capture::displays()?;
        let panels = if !freeze && displays.len() > 1 {
            // One compositor target can shade every monitor. Keep the
            // actual output rectangles for DXGI, display gaps and snapping.
            combined(&displays)
                .and_then(|bounds| {
                    let joined = panels(vec![bounds], false).ok()?;
                    let mut rect = RECT::default();
                    let valid = GetWindowRect(joined[0].hwnd, &mut rect) != 0
                        && (rect.left, rect.top, rect.right, rect.bottom)
                            == (bounds.x, bounds.y, bounds.right, bounds.bottom);
                    valid.then_some(joined)
                })
                .map_or_else(|| panels(displays.clone(), false), Ok)?
        } else {
            panels(displays.clone(), freeze)?
        };
        let windows = panels.iter().map(|p| p.hwnd).collect();
        Ok(Self {
            panels,
            windows,
            displays,
        })
    }
}
fn combined(displays: &[Area]) -> Option<Area> {
    let bounds = displays.iter().copied().reduce(|a, b| Area {
        x: a.x.min(b.x),
        y: a.y.min(b.y),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    })?;
    let w = bounds.right.checked_sub(bounds.x)?;
    let h = bounds.bottom.checked_sub(bounds.y)?;
    // Avoid very large compositor surfaces and signed mouse coordinates.
    (w > 0 && h > 0 && w <= 16384 && h <= 16384 && w * h <= 48_000_000).then_some(bounds)
}

struct Session {
    id: usize,
    previous: HWND,
    windows: std::rc::Rc<[HWND]>,
    toolbar: bool,
    action: crate::actions::Mode,
    owner: HWND,
    displays: Vec<Area>,
    panels: Vec<Panel>,
    anchor: Option<Point>,
    pointer: Point,
    pending: Option<(HWND, gpu::Pending)>,
}
thread_local! {static STATE:RefCell<Option<Session>>=const{RefCell::new(None)};}
thread_local! {
    static CACHE:Cell<Option<Prepared>>=const{Cell::new(None)};
    static NEXT_ID:Cell<usize>=const{Cell::new(1)};
}
pub const CHECK_FOCUS: u32 = WM_APP + 14;
pub fn current(id: usize) -> bool {
    STATE.with_borrow(|s| s.as_ref().is_some_and(|s| id == 0 || id == s.id))
}

unsafe fn foreground() -> HWND {
    #[cfg(test)]
    if background::ACTIVE.get() {
        return GetActiveWindow();
    }
    GetForegroundWindow()
}
unsafe fn activate(hwnd: HWND) {
    #[cfg(test)]
    if background::ACTIVE.get() {
        SetActiveWindow(hwnd);
        return;
    }
    SetForegroundWindow(hwnd);
}

pub unsafe fn check_focus(owner: HWND, id: usize) {
    let foreground = foreground();
    if !foreground.is_null()
        && STATE.with_borrow(|s| {
            s.as_ref()
                .is_some_and(|s| s.id == id && !s.windows.contains(&foreground))
        })
    {
        end(owner, false);
    }
}
pub fn clear() {
    drop(CACHE.take());
}
pub unsafe fn warm() {
    if live::available() {
        if let Ok(saved) = Prepared::create(false) {
            CACHE.set(Some(saved));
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

unsafe fn visibility(windows: &[HWND], focus: HWND) {
    let show = !focus.is_null();
    let style = SWP_NOMOVE
        | SWP_NOSIZE
        | SWP_NOSENDCHANGING
        | SWP_NOOWNERZORDER
        | if show {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW | SWP_NOZORDER
        };
    if let [hwnd] = windows {
        let flags = if show { style } else { style | SWP_NOACTIVATE };
        if SetWindowPos(*hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) != 0 {
            return;
        }
    }
    let mut batch = BeginDeferWindowPos(windows.len() as i32);
    for &hwnd in windows {
        if batch.is_null() {
            break;
        }
        // Activate the pointer display in the same transaction that
        // shows it, avoiding a separate z-order change on a warm snip.
        let flags = if hwnd == focus {
            style
        } else {
            style | SWP_NOACTIVATE
        };
        batch = DeferWindowPos(batch, hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
    }
    if batch.is_null() || EndDeferWindowPos(batch) == 0 {
        for &hwnd in windows {
            if show {
                crate::show_in_place(hwnd);
            } else {
                crate::hide_in_place(hwnd);
            }
        }
    }
}
pub unsafe fn begin_mode(
    owner: HWND,
    freeze: bool,
    mode: crate::actions::Mode,
    toolbar: bool,
) -> Result<(), &'static str> {
    let previous = foreground();
    let freeze = freeze || !live::available();
    // The controller invalidates this cache on WM_DISPLAYCHANGE. The
    // common live path needs neither EnumDisplayMonitors nor an allocation.
    let cached = if freeze { None } else { CACHE.take() };
    let Prepared {
        displays,
        panels,
        windows,
    } = if let Some(saved) = cached {
        saved
    } else {
        if freeze {
            // A frozen frame must not contain the main window.
            crate::home::suspend();
        }
        match Prepared::create(freeze) {
            Ok(prepared) => prepared,
            Err(_) if !freeze => return begin_mode(owner, true, mode, toolbar),
            Err(e) => return Err(e),
        }
    };
    let mut cursor = POINT::default();
    GetCursorPos(&mut cursor);
    let pointer = (cursor.x, cursor.y);
    let focus = panels
        .iter()
        .find(|p| p.area.contains(pointer))
        .map_or(windows[0], |p| p.hwnd);
    let id = NEXT_ID.get();
    NEXT_ID.set(id.wrapping_add(1).max(1));
    STATE.replace(Some(Session {
        id,
        previous,
        displays,
        windows: windows.clone(),
        toolbar,
        action: mode,
        owner,
        panels,
        anchor: None,
        pointer,
        pending: None,
    }));
    visibility(&windows, focus);
    if foreground() != focus {
        activate(focus);
    }
    SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
    if freeze {
        for &hwnd in windows.iter() {
            UpdateWindow(hwnd);
        }
    } else {
        // Transfer focus to the selection before hiding an active Home.
        // Otherwise Windows may activate an unrelated app and cancel us.
        crate::home::suspend();
    }
    if toolbar && crate::toolbar::show(owner, mode).is_err() {
        // The rectangle and keyboard controls still work without the bar.
        STATE.with_borrow_mut(|state| {
            if let Some(s) = state {
                s.toolbar = false;
            }
        });
    }
    Ok(())
}
pub unsafe fn choose(mode: crate::actions::Mode) {
    let visible = STATE.with_borrow_mut(|state| {
        if let Some(s) = state {
            s.action = mode;
            return s.toolbar;
        }
        false
    });
    if visible {
        crate::toolbar::select(mode);
    }
}
pub unsafe fn end(owner: HWND, copy: bool) {
    let Some(mut s) = STATE.take() else { return };
    if s.toolbar {
        crate::toolbar::hide();
    }
    if s.windows.contains(&GetCapture()) {
        ReleaseCapture();
    }
    let is_live = s.panels[0].layer.is_some();
    let windows = s.windows.clone();
    let selection = s.selection().filter(|_| copy);
    let mode = s.action;
    let scroll = mode == crate::actions::Mode::Scroll;
    let mut image = None;
    let retain = mode == crate::actions::Mode::Copy
        && crate::after_copy::enabled()
        && !crate::history::enabled();
    let (excluded, grab) = match s.pending.take() {
        Some((hwnd, pending)) => (
            Some(hwnd),
            selection
                .filter(|_| !scroll)
                .and_then(|a| pending.request(a, retain.then_some(owner))),
        ),
        None => (None, None),
    };
    if is_live {
        visibility(&windows, null_mut());
    }
    let result = if let Some(area) = selection.filter(|_| !scroll) {
        let dib = if is_live {
            capture::live_dib(area, grab, retain, s.displays.iter().copied())
        } else {
            let frames = s
                .panels
                .iter()
                .filter_map(|p| p.frame.as_ref())
                .collect::<Vec<_>>();
            capture::frozen_dib(&frames, area).map(|dib| (dib, None))
        };
        dib.and_then(|(dib, mut view)| {
            if mode == crate::actions::Mode::Copy {
                use crate::after_copy::{self, Source};
                if retain && view.is_none() {
                    // Frozen or disjoint regions lack a single retained bitmap.
                    view = dib.to_image().ok().map(|i| Source::Ready(i.into()));
                }
                let history = dib.publish(owner)?;
                if after_copy::enabled() {
                    if let Some(source) = view.or_else(|| history.map(Source::Ready)) {
                        after_copy::schedule(owner, source);
                    }
                }
                Ok(())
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
        CACHE.set(Some(Prepared {
            displays: s.displays,
            panels: s.panels,
            windows,
        }));
    } else if !is_live {
        visibility(&windows, null_mut());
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
    // SWP_NOACTIVATE can leave a hidden, cached panel as the foreground
    // window. Restore the original paste target only if we still own focus.
    // An editor or a window the user switched to must keep its focus.
    if !scroll || selection.is_none() {
        crate::home::resume();
    }
    if !s.previous.is_null()
        && s.windows.contains(&foreground())
        && IsWindowVisible(s.previous) != 0
        && IsIconic(s.previous) == 0
    {
        activate(s.previous);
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
    if scroll && !crate::scroll::active() {
        crate::home::resume();
    }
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
            self.displays.iter().copied(),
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
                    PostMessageW(self.owner, CANCEL, self.id, 0);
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
unsafe fn request(hwnd: HWND, msg: u32) {
    STATE.with_borrow(|s| {
        if let Some(s) = s.as_ref().filter(|s| s.windows.contains(&hwnd)) {
            PostMessageW(s.owner, msg, s.id, 0);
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
            // Hidden panels are cached. Never let a late mouse message
            // start or release capture for another window.
            let valid = STATE.with_borrow(|state| {
                state.as_ref().is_some_and(|s| {
                    s.windows.contains(&hwnd)
                        && if msg == WM_LBUTTONDOWN {
                            s.anchor.is_none()
                        } else {
                            s.anchor.is_some()
                        }
                })
            });
            if !valid {
                return 0;
            }
            if msg == WM_LBUTTONDOWN {
                if STATE.with_borrow(|s| s.as_ref().is_some_and(|s| s.toolbar)) {
                    crate::toolbar::hide();
                }
                SetCapture(hwnd);
                if GetCapture() != hwnd {
                    request(hwnd, CANCEL);
                    return 0;
                }
                let can_use = STATE.with_borrow(|state| {
                    let s = state.as_ref()?;
                    if s.action == crate::actions::Mode::Scroll {
                        return None;
                    }
                    let p = s
                        .panels
                        .iter()
                        .find(|p| p.hwnd == hwnd && p.layer.is_some())?;
                    let point = (
                        p.area.x + lp as i16 as i32,
                        p.area.y + (lp >> 16) as i16 as i32,
                    );
                    s.displays.iter().find(|d| d.contains(point)).copied()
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
                request(hwnd, COPY)
            } else if msg == WM_LBUTTONUP {
                let cancel = STATE.with_borrow_mut(|s| s.as_mut().and_then(|s| s.pending.take()));
                if let Some((win, _)) = cancel {
                    SetWindowDisplayAffinity(win, WDA_NONE);
                }
                ReleaseCapture();
                if let Some((owner, mode)) = STATE.with_borrow(|s| {
                    s.as_ref()
                        .filter(|s| s.toolbar)
                        .map(|s| (s.owner, s.action))
                }) {
                    let _ = crate::toolbar::show(owner, mode);
                }
            }
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => request(hwnd, CANCEL),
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
            choose(mode);
        }
        // A focus transition may be reversed before this queued message
        // runs. Only leave the session if it really lost the foreground.
        WM_ACTIVATEAPP if wp == 0 => request(hwnd, CHECK_FOCUS),
        WM_CAPTURECHANGED
            if STATE.with_borrow(|s| s.as_ref().is_some_and(|s| s.anchor.is_some())) =>
        {
            request(hwnd, CANCEL)
        }
        WM_CLOSE | WM_RBUTTONDOWN | WM_CANCELMODE => request(hwnd, CANCEL),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
#[path = "workflow.rs"]
pub(crate) mod workflow;

#[cfg(test)]
#[path = "background.rs"]
pub(crate) mod background;
