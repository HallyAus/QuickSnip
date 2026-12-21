//! Explicitly started, manual scrolling. This worker never sends input or writes
//! to the clipboard. Only the UI thread may publish a confirmed final frame.
mod stitch;

use crate::{actions, alert, area::Area, capture, image::Image};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use stitch::Strip;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const CLASS: *const u16 = w!("QuickSnip.Scroll");
const FINISH: usize = 1;
const CANCEL: usize = 2;
const ESC: i32 = 3;
const DEADLINE: Duration = Duration::from_secs(180);
const INTERVAL: Duration = Duration::from_millis(120);
const INIT_ERROR: &str = "Windows could not open scrolling capture controls.";

struct Session {
    window: HWND,
    owner: HWND,
    status: HWND,
    finish: HWND,
    font: HFONT,
    has_escape: bool,
    width: i32,
    finishing: bool,
    request: Sender<()>,
    events: Receiver<Event>,
}
thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq)]
struct Progress {
    height: usize,
    matched: bool,
    extended: bool,
}
enum Event {
    Update {
        progress: Progress,
        rejected_finish: bool,
    },
    Done(Image),
    Failed(&'static str),
}

fn record(
    request: Receiver<()>,
    events: &Sender<Event>,
    mut sample: impl FnMut() -> Result<Image, &'static str>,
) -> Result<(), &'static str> {
    let started = Instant::now();
    if request.try_recv() == Err(TryRecvError::Disconnected) {
        return Ok(());
    }
    let mut strip = Strip::new(sample()?)?;
    let mut progress = Progress {
        height: strip.image.height,
        matched: true,
        extended: false,
    };
    if events
        .send(Event::Update {
            progress,
            rejected_finish: false,
        })
        .is_err()
    {
        return Ok(());
    }
    loop {
        let finish = match request.recv_timeout(INTERVAL) {
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => false,
            Ok(()) => true,
        };
        if started.elapsed() >= DEADLINE {
            return Err("Scrolling capture timed out after three minutes. Nothing was copied.");
        }
        let matched = strip.push(sample()?)?;
        if finish && matched && strip.extended() {
            let _ = events.send(Event::Done(strip.image));
            return Ok(());
        }
        let update = Progress {
            height: strip.image.height,
            matched,
            extended: strip.extended(),
        };
        if (update != progress || finish)
            && events
                .send(Event::Update {
                    progress: update,
                    rejected_finish: finish,
                })
                .is_err()
        {
            return Ok(());
        }
        progress = update;
    }
}

pub fn active() -> bool {
    SESSION.with_borrow(Option::is_some)
}

pub unsafe fn cancel() {
    // Dropping the receiver also discards any queued final image.
    let session = SESSION.take();
    if let Some(s) = session {
        drop(s.request);
        drop(s.events);
        KillTimer(s.window, 1);
        if s.has_escape {
            UnregisterHotKey(s.window, ESC);
        }
        DestroyWindow(s.window);
        crate::home::resume();
        if !s.font.is_null() {
            DeleteObject(s.font);
        }
    }
}

unsafe fn finish() {
    let button = SESSION.with_borrow_mut(|s| {
        let s = s.as_mut()?;
        if s.finishing || s.request.send(()).is_err() {
            return None;
        }
        s.finishing = true;
        Some(s.finish)
    });
    if let Some(button) = button {
        EnableWindow(button, 0);
    }
}

unsafe fn poll() {
    let next = SESSION.with_borrow_mut(|s| {
        let s = s.as_mut()?;
        let event = match s.events.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                Event::Failed("Scrolling capture stopped unexpectedly.")
            }
        };
        // A progress event queued before the click cannot reject that click.
        if matches!(
            event,
            Event::Update {
                rejected_finish: true,
                ..
            }
        ) {
            s.finishing = false;
        }
        Some((
            event,
            s.finishing,
            s.owner,
            s.status,
            s.finish,
            s.width,
            s.has_escape,
        ))
    });
    let Some((event, confirmed, owner, status, button, width, has_escape)) = next else {
        return;
    };
    match event {
        Event::Done(image) => {
            cancel();
            if confirmed {
                if let Err(message) = actions::publish(owner, image) {
                    alert(message);
                }
            }
        }
        Event::Failed(message) => {
            cancel();
            alert(message);
        }
        Event::Update { progress: p, .. } => {
            let instruction = if !p.matched {
                "Scroll back for overlap"
            } else if !p.extended {
                "Scroll down slowly"
            } else {
                "Scroll down or finish"
            };
            let hint = if has_escape { "   Esc to cancel" } else { "" };
            let text: Vec<u16> = format!("{instruction}\r\n{width} × {} px{hint}\0", p.height)
                .encode_utf16()
                .collect();
            SetWindowTextW(status, text.as_ptr());
            EnableWindow(button, i32::from(p.matched && p.extended && !confirmed));
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_TIMER if wp == 1 => poll(),
        WM_COMMAND if wp == FINISH => finish(),
        WM_COMMAND if wp == CANCEL => cancel(),
        WM_HOTKEY if wp == ESC as usize => cancel(),
        WM_CLOSE | WM_DISPLAYCHANGE => cancel(),
        _ => return DefWindowProcW(window, msg, wp, lp),
    }
    0
}

pub unsafe fn register() -> bool {
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: GetModuleHandleW(null()),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
        lpszClassName: CLASS,
        ..Default::default()
    }) != 0
}

fn scaled(dip: i32, dpi: i32) -> i32 {
    (dip * dpi + 48) / 96
}

// Keep the entire control window outside the sampled pixels, even if the
// selection spans two monitors with different work areas or scaling.
fn place(area: Area, work: Area, dpi: i32) -> Option<Area> {
    let w = scaled(396, dpi);
    let h = scaled(60, dpi);
    if w > work.width() || h > work.height() {
        return None;
    }
    let avoid = area.grow(scaled(8, dpi));
    let x = area.x + (area.width() - w) / 2;
    let y = area.y + (area.height() - h) / 2;
    [
        (x, avoid.bottom),
        (x, avoid.y - h),
        (avoid.right, y),
        (avoid.x - w, y),
    ]
    .into_iter()
    .map(|(x, y)| {
        let x = x.clamp(work.x, work.right - w);
        let y = y.clamp(work.y, work.bottom - h);
        Area::between((x, y), (x + w, y + h))
    })
    .find(|pos| pos.intersection(avoid).is_none())
}

unsafe fn position(area: Area) -> Result<(Area, i32), &'static str> {
    let mut displays = capture::displays()?;
    displays.sort_by_key(|d| d.intersection(area).is_none());
    for d in displays {
        let monitor = MonitorFromRect(&d.rect(), MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            continue;
        }
        let r = info.rcWork;
        let work = Area::between((r.left, r.top), (r.right, r.bottom));
        let (mut x, mut y) = (96, 96);
        let dpi = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) == 0 {
            x as i32
        } else {
            96
        };
        if let Some(pos) = place(area, work, dpi) {
            return Ok((pos, dpi));
        }
    }
    Err("Leave room above, below or beside the selection for the scrolling controls.")
}

pub unsafe fn start(area: Area, owner: HWND) -> Result<(), &'static str> {
    if active() {
        return Err("Finish or cancel the current scrolling capture first.");
    }
    if area.width() < 80 || area.height() < 80 {
        return Err("Select a scrollable region at least 80 × 80 pixels.");
    }
    if i64::from(area.width()) * i64::from(area.height()) > stitch::MAX_PIXELS as i64 {
        return Err(stitch::LIMIT);
    }
    let (pos, dpi) = position(area)?;
    let instance = GetModuleHandleW(null());
    let window = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        CLASS,
        w!("QuickSnip scrolling capture"),
        WS_POPUP,
        pos.x,
        pos.y,
        pos.width(),
        pos.height(),
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if window.is_null() {
        return Err(INIT_ERROR);
    }
    let size = |n| scaled(n, dpi);
    let status = CreateWindowExW(
        0,
        w!("STATIC"),
        w!("Preparing scrolling capture…"),
        WS_CHILD | WS_VISIBLE,
        size(12),
        size(9),
        size(205),
        size(45),
        window,
        null_mut(),
        instance,
        null(),
    );
    let button = |id: usize, text: *const u16, x| {
        CreateWindowExW(
            0,
            w!("BUTTON"),
            text,
            WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON as u32,
            size(x),
            size(12),
            size(78),
            size(36),
            window,
            id as HMENU,
            instance,
            null(),
        )
    };
    let finish = button(FINISH, w!("Finish"), 220);
    let discard = button(CANCEL, w!("Cancel"), 306);
    if status.is_null()
        || finish.is_null()
        || discard.is_null()
        || SetTimer(window, 1, 65, None) == 0
    {
        DestroyWindow(window);
        return Err(INIT_ERROR);
    }
    let font = CreateFontW(
        -size(15),
        0,
        0,
        0,
        500,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        w!("Segoe UI"),
    );
    if !font.is_null() {
        for child in [status, finish, discard] {
            SendMessageW(child, WM_SETFONT, font as usize, 1);
        }
    }
    EnableWindow(finish, 0);
    let has_escape = RegisterHotKey(window, ESC, MOD_NOREPEAT, VK_ESCAPE as u32) != 0;
    let (request, rx) = mpsc::channel();
    let (tx, events) = mpsc::channel();
    SESSION.set(Some(Session {
        window,
        owner,
        status,
        finish,
        font,
        has_escape,
        width: area.width(),
        finishing: false,
        request,
        events,
    }));
    crate::show_in_place(window);
    if thread::Builder::new()
        .name("scroll capture".into())
        .spawn(move || {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // Wait for the selection overlay to leave the desktop before sampling.
            DwmFlush();
            if let Err(message) = record(rx, &tx, || capture::read_image(area)) {
                let _ = tx.send(Event::Failed(message));
            }
        })
        .is_err()
    {
        cancel();
        return Err("Could not start a scrolling capture worker.");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
