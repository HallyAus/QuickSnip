//! The Start menu opens a normal, reusable window. Nothing here is constructed
//! at sign in. A capture shortcut can run for the entire session without a home HWND.
mod paint;
#[cfg(test)]
mod tests;

use crate::{area::Area, gallery, history, image::Image, preferences, tray};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    mem::size_of,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::Arc,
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

const CLASS: *const u16 = w!("QuickSnip.Home.1");
const STYLE: u32 = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
const START: usize = 1;
const FREEZE: usize = 2;
const TEXT: usize = 3;
const SCROLL: usize = 4;
const SETTINGS: usize = 5;
const RECENT: usize = 6;
const SAVED: usize = 7;
const MORE: usize = 8;
const PREVIEW: usize = 9;
const SESSION: usize = 10;
const DISK: usize = 11;
const LOGIN: usize = 12;
const DEFAULTS: usize = 13;
const ITEM: usize = 14;
const COUNT: usize = 6;
const MAX_PIXELS: usize = 32_000_000;
const NAMES: [&str; ITEM - 1] = [
    "New snip",
    "Freeze",
    "Text",
    "Scroll",
    "Settings",
    "Recent snips",
    "Saved",
    "Clear recent",
    "Show a preview",
    "Remember recent snips",
    "Save PNG history",
    "Start with Windows",
    "Default apps",
];
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Page {
    Recent,
    Saved,
    Settings,
}
thread_local! {
    static WINDOW:Cell<HWND>=const {Cell::new(null_mut())};
    static OWNER:Cell<HWND>=const {Cell::new(null_mut())};
    static SUSPENDED:Cell<bool>=const {Cell::new(false)};
    static PAGE:Cell<Page>=const {Cell::new(Page::Recent)};
    static RECENTS:RefCell<VecDeque<Arc<Image>>>=const {RefCell::new(VecDeque::new())};
    static FILES:RefCell<Vec<gallery::Saved>>=const {RefCell::new(Vec::new())};
    static LOADING:Cell<bool>=const {Cell::new(false)};
    static LOGIN_ON:Cell<bool>=const {Cell::new(false)};
}

fn retain(queue: &mut VecDeque<Arc<Image>>, image: Arc<Image>, limit: usize) {
    if image.pixels.len() > limit {
        return;
    }
    queue.push_front(image);
    let mut used = 0;
    let keep = queue
        .iter()
        .take(COUNT)
        .take_while(|img| {
            used += img.pixels.len();
            used <= limit
        })
        .count();
    queue.truncate(keep);
}
pub unsafe fn remember(image: Arc<Image>) {
    RECENTS.with_borrow_mut(|q| retain(q, image, MAX_PIXELS));
    if PAGE.get() != Page::Settings {
        if PAGE.get() == Page::Saved {
            set_page(Page::Recent);
        } else if !WINDOW.get().is_null() && IsWindowVisible(WINDOW.get()) != 0 {
            arrange(WINDOW.get());
        }
    }
}
#[cfg(test)]
pub(crate) fn latest() -> Option<Arc<Image>> {
    RECENTS.with_borrow(|q| q.front().cloned())
}

fn count() -> usize {
    match PAGE.get() {
        Page::Recent => RECENTS.with_borrow(|q| q.len()),
        Page::Saved => FILES.with_borrow(Vec::len),
        Page::Settings => 0,
    }
}

enum Selection {
    Recent(Arc<Image>),
    Saved(PathBuf),
}

impl Selection {
    fn at(index: usize) -> Result<Self, &'static str> {
        match PAGE.get() {
            Page::Recent => RECENTS
                .with_borrow(|q| q.get(index).cloned())
                .map(Self::Recent)
                .ok_or("This snip is no longer available."),
            Page::Saved => FILES
                .with_borrow(|items| items.get(index).map(|entry| entry.path.clone()))
                .map(Self::Saved)
                .ok_or("This file is no longer available."),
            Page::Settings => Err("Select a snip first."),
        }
    }

    fn load(self) -> Result<Arc<Image>, &'static str> {
        match self {
            Self::Recent(image) => Ok(image),
            Self::Saved(path) => history::load(&path).map(Arc::new),
        }
    }
}

fn image_at(index: usize) -> Result<Arc<Image>, &'static str> {
    Selection::at(index)?.load()
}

#[derive(Clone, Copy)]
struct Layout {
    width: i32,
    height: i32,
    dpi: i32,
}
impl Layout {
    fn new(width: i32, height: i32, dpi: i32) -> Self {
        let dpi = dpi.min(width * 96 / 578).min(height * 96 / 466).max(1);
        Self { width, height, dpi }
    }
    unsafe fn window(hwnd: HWND) -> Self {
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        Self::new(r.right, r.bottom, GetDpiForWindow(hwnd) as i32)
    }
    fn px(&self, v: i32) -> i32 {
        (v * self.dpi + 48) / 96
    }
    fn rect(&self, id: usize) -> Area {
        let p = |n| self.px(n);
        let w = self.width;
        let bounds = |x, y, width, height| Area::between((x, y), (x + width, y + height));
        match id {
            START => bounds(p(22), p(18), p(142), p(42)),
            FREEZE => bounds(p(182), p(18), p(96), p(42)),
            TEXT => bounds(p(282), p(18), p(78), p(42)),
            SCROLL => bounds(p(364), p(18), p(88), p(42)),
            SETTINGS => bounds(w - p(122), p(18), p(100), p(42)),
            RECENT => bounds(p(22), p(92), p(115), p(40)),
            SAVED => bounds(p(144), p(92), p(72), p(40)),
            MORE => bounds(w - p(158), p(92), p(136), p(36)),
            PREVIEW..=DEFAULTS => {
                let h = ((self.height - p(158)) / 5).min(p(76));
                bounds(
                    p(22),
                    p(91) + h * (id - PREVIEW) as i32,
                    w - p(44),
                    h - p(5),
                )
            }
            _ => {
                let i = (id - ITEM) as i32;
                let x = p(22);
                let gap = p(12);
                let cw = (w - 2 * x - 2 * gap) / 3;
                let ch = (self.height - p(212) - gap) / 2;
                bounds(
                    x + (i % 3) * (cw + gap),
                    p(148) + (i / 3) * (ch + gap),
                    cw,
                    ch,
                )
            }
        }
    }
    fn visible(id: usize, page: Page, n: usize) -> bool {
        match id {
            START | SETTINGS => true,
            FREEZE..=SCROLL | RECENT | SAVED => page != Page::Settings,
            MORE => page == Page::Saved || (page == Page::Recent && n > 0),
            PREVIEW..=DEFAULTS => page == Page::Settings,
            ITEM.. => page != Page::Settings && id < ITEM + n,
            _ => false,
        }
    }
}

pub unsafe fn register() -> bool {
    let cls = WNDCLASSW {
        hInstance: GetModuleHandleW(null()),
        lpszClassName: CLASS,
        lpfnWndProc: Some(proc),
        hIcon: tray::icon(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..Default::default()
    };
    RegisterClassW(&cls) != 0
}

unsafe fn create(owner: HWND) -> Result<HWND, &'static str> {
    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
        return Err("Could not locate the display.");
    }
    let instance = GetModuleHandleW(null());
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
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err("Could not open the QuickSnip window.");
    }
    let dark = 1u32;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const u32).cast(),
        4,
    );
    OWNER.set(owner);
    WINDOW.set(hwnd);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let mut r = RECT {
        right: (718 * dpi / 96) as i32,
        bottom: (490 * dpi / 96) as i32,
        ..Default::default()
    };
    AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi);
    let work = info.rcWork;
    let w = (r.right - r.left).min(work.right - work.left);
    let h = (r.bottom - r.top).min(work.bottom - work.top);
    SetWindowPos(
        hwnd,
        null_mut(),
        work.left + (work.right - work.left - w) / 2,
        work.top + (work.bottom - work.top - h) / 2,
        w,
        h,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
    for id in 1..ITEM + COUNT {
        let label = NAMES.get(id - 1).copied().unwrap_or("Open snip");
        let name = wide(label);
        let ctl = CreateWindowExW(
            0,
            w!("BUTTON"),
            name.as_ptr(),
            WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
            0,
            0,
            1,
            1,
            hwnd,
            id as HMENU,
            instance,
            null(),
        );
        if ctl.is_null() {
            destroy();
            return Err("Could not create QuickSnip controls.");
        }
    }
    Ok(hwnd)
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
unsafe fn arrange(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    let layout = Layout::window(hwnd);
    let page = PAGE.get();
    let n = count();
    for id in 1..ITEM + COUNT {
        let b = GetDlgItem(hwnd, id as i32);
        if b.is_null() {
            continue;
        }
        if !Layout::visible(id, page, n) {
            ShowWindow(b, SW_HIDE);
            continue;
        }
        let r = layout.rect(id);
        if id >= ITEM || matches!(id, SETTINGS | MORE | PREVIEW..=LOGIN) {
            let label = match id {
                SETTINGS if page == Page::Settings => "Back".to_owned(),
                MORE if page == Page::Saved => "Open folder".to_owned(),
                PREVIEW..=LOGIN => format!(
                    "{} {}",
                    NAMES[id - 1],
                    if toggle(id) { "on" } else { "off" }
                ),
                ITEM.. => format!("Edit snip {}", id - ITEM + 1),
                _ => NAMES[id - 1].to_owned(),
            };
            SetWindowTextW(b, wide(&label).as_ptr());
        }
        SetWindowPos(
            b,
            null_mut(),
            r.x,
            r.y,
            r.width(),
            r.height(),
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
        );
        InvalidateRect(b, null(), 0);
    }
    InvalidateRect(hwnd, null(), 0);
}

pub unsafe fn show(owner: HWND) -> Result<(), &'static str> {
    let hwnd = if WINDOW.get().is_null() {
        create(owner)?
    } else {
        WINDOW.get()
    };
    SUSPENDED.set(false);
    set_page(Page::Recent);
    if !cfg!(test) {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        crate::show_in_place(hwnd);
        SetForegroundWindow(hwnd);
        SetFocus(GetDlgItem(hwnd, START as i32));
    }
    Ok(())
}
pub unsafe fn suspend() {
    let hwnd = WINDOW.get();
    if !hwnd.is_null() && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
        SUSPENDED.set(true);
        crate::hide_in_place(hwnd);
    }
}
pub unsafe fn resume() {
    if SUSPENDED.replace(false) && !WINDOW.get().is_null() {
        crate::show_in_place(WINDOW.get());
    }
}
pub unsafe fn destroy() {
    let hwnd = WINDOW.replace(null_mut());
    if !hwnd.is_null() {
        DestroyWindow(hwnd);
    }
    gallery::cancel();
    FILES.with_borrow_mut(Vec::clear);
    RECENTS.with_borrow_mut(VecDeque::clear);
}
pub unsafe fn refresh() {
    if !WINDOW.get().is_null() {
        if PAGE.get() == Page::Settings {
            LOGIN_ON.set(preferences::starts_at_login().unwrap_or(false));
        }
        arrange(WINDOW.get());
    }
}
pub fn history_saved() {
    let hwnd = WINDOW.get();
    if PAGE.get() == Page::Saved && !hwnd.is_null() {
        // Keep the current thumbnails until the worker returns the new list.
        // A capture may have temporarily hidden Home while the PNG was saved.
        LOADING.set(true);
        gallery::request(hwnd);
    }
}
unsafe fn set_page(page: Page) {
    gallery::cancel();
    FILES.with_borrow_mut(Vec::clear);
    PAGE.set(page);
    LOADING.set(page == Page::Saved);
    if page == Page::Saved {
        gallery::request(WINDOW.get());
    }
    refresh();
}
fn toggle(id: usize) -> bool {
    match id {
        PREVIEW => preferences::preview(),
        SESSION => preferences::recents(),
        DISK => history::enabled(),
        LOGIN => LOGIN_ON.get(),
        _ => false,
    }
}
unsafe fn command(hwnd: HWND, id: usize) -> Result<(), &'static str> {
    if !Layout::visible(id, PAGE.get(), count()) {
        return Ok(());
    }
    match id {
        START..=SCROLL => {
            if PAGE.get() == Page::Settings {
                set_page(Page::Recent);
            }
            let msg = match id {
                FREEZE => crate::FREEZE,
                TEXT => crate::TEXT,
                SCROLL => crate::SCROLL,
                _ => crate::NEW,
            };
            PostMessageW(OWNER.get(), msg, 0, 0);
        }
        SETTINGS => set_page(if PAGE.get() == Page::Settings {
            Page::Recent
        } else {
            Page::Settings
        }),
        RECENT => set_page(Page::Recent),
        SAVED => set_page(Page::Saved),
        MORE if PAGE.get() == Page::Saved => tray::open(hwnd, true)?,
        MORE => {
            crate::after_copy::cancel(OWNER.get());
            RECENTS.with_borrow_mut(VecDeque::clear);
            crate::preview::dismiss();
            refresh();
            SetFocus(GetDlgItem(hwnd, START as i32));
        }
        PREVIEW..=LOGIN => {
            match id {
                PREVIEW => {
                    preferences::toggle_preview()?;
                    if !preferences::preview() {
                        crate::preview::dismiss();
                    }
                }
                SESSION => {
                    preferences::toggle_recents()?;
                    if !preferences::recents() {
                        RECENTS.with_borrow_mut(VecDeque::clear);
                    }
                }
                DISK => preferences::toggle_history()?,
                LOGIN => preferences::toggle_startup()?,
                _ => {}
            }
            refresh();
        }
        DEFAULTS => tray::open(hwnd, false)?,
        ITEM.. => {
            let image = image_at(id - ITEM)?;
            crate::editor::open((*image).clone(), true)?;
        }
        _ => {}
    }
    Ok(())
}
unsafe fn menu(hwnd: HWND, button: HWND, lp: LPARAM) -> Result<(), &'static str> {
    let id = GetDlgCtrlID(button) as usize;
    if !(ITEM..ITEM + count()).contains(&id) {
        return Ok(());
    }
    // TrackPopupMenu pumps messages. Keep the selected image or path even
    // if a new capture changes the list, and only decode a PNG on selection.
    let selected = Selection::at(id - ITEM)?;
    let popup = CreatePopupMenu();
    if popup.is_null() {
        return Ok(());
    }
    for (i, title) in ["Edit", "Copy", "Pin above windows", "Save as PNG..."]
        .iter()
        .enumerate()
    {
        AppendMenuW(popup, MF_STRING, i + 1, wide(title).as_ptr());
    }
    let (x, y) = if lp == -1 {
        let mut r = RECT::default();
        GetWindowRect(button, &mut r);
        (r.left + 8, r.bottom - 8)
    } else {
        (lp as i16 as i32, (lp >> 16) as i16 as i32)
    };
    let choice = TrackPopupMenu(
        popup,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        x,
        y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(popup);
    if choice != 0 {
        let img = selected.load()?;
        match choice {
            1 | 3 => crate::editor::open((*img).clone(), choice == 1)?,
            2 => crate::clipboard::copy(hwnd, &img.pixels, img.width, 0, 0, img.width, img.height)?,
            4 => crate::save::as_png(hwnd, &img)?,
            _ => {}
        }
    }
    Ok(())
}

// Native buttons expose names and keyboard navigation even with custom paint.
pub unsafe fn translate(msg: &MSG) -> bool {
    let hwnd = WINDOW.get();
    if hwnd.is_null()
        || msg.message != WM_KEYDOWN
        || (msg.hwnd != hwnd && IsChild(hwnd, msg.hwnd) == 0)
    {
        return false;
    }
    match msg.wParam as u16 {
        VK_ESCAPE => {
            if PAGE.get() == Page::Settings {
                set_page(Page::Recent);
            } else {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        VK_N if GetKeyState(VK_CONTROL as i32) < 0 => {
            if msg.lParam & (1 << 30) == 0 {
                PostMessageW(OWNER.get(), crate::NEW, 0, 0);
            }
        }
        VK_RETURN => {
            let id = GetDlgCtrlID(msg.hwnd);
            if id > 0 && msg.lParam & (1 << 30) == 0 {
                PostMessageW(hwnd, WM_COMMAND, id as usize, 0);
            }
        }
        VK_TAB => {
            let next =
                GetNextDlgTabItem(hwnd, msg.hwnd, i32::from(GetKeyState(VK_SHIFT as i32) < 0));
            if !next.is_null() {
                SetFocus(next);
            }
        }
        _ => return false,
    }
    true
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CLOSE => {
            crate::hide_in_place(hwnd);
            set_page(Page::Recent);
        }
        WM_SIZE if hwnd == WINDOW.get() && wp != SIZE_MINIMIZED as usize => arrange(hwnd),
        WM_GETMINMAXINFO if lp != 0 => {
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                x: 596 * dpi / 96,
                y: 508 * dpi / 96,
            };
        }
        WM_DPICHANGED if lp != 0 => {
            let r = *(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            arrange(hwnd);
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => paint::window(hwnd),
        WM_DRAWITEM if (1..ITEM + COUNT).contains(&wp) && lp != 0 => {
            let di = &*(lp as *const DRAWITEMSTRUCT);
            paint::control(di.hDC, Layout::window(hwnd), wp, di.rcItem, di.itemState);
            return 1;
        }
        WM_COMMAND if wp >> 16 == BN_CLICKED as usize => {
            if let Err(e) = command(hwnd, wp & 0xffff) {
                crate::alert(e);
            }
        }
        WM_CONTEXTMENU => {
            if let Err(e) = menu(hwnd, wp as HWND, lp) {
                crate::alert(e);
            }
        }
        gallery::LOADED => {
            if let Some(items) = gallery::take() {
                if PAGE.get() == Page::Saved {
                    FILES.replace(items);
                    LOADING.set(false);
                    arrange(hwnd);
                }
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
