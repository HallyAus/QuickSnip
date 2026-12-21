//! Controlled desktop fixture. Production builds contain no scripted inputs.
use super::*;
use crate::clipboard::{EXPECTED_SEQUENCE, READY_TIME};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    System::{DataExchange::*, Ole::CF_DIB},
    UI::HiDpi::*,
};

thread_local! {
    static MEMORY: Cell<bool> = const {Cell::new(false)};
    static STORED: Cell<Option<crate::clipboard::Dib>> = const {Cell::new(None)};
}
pub(crate) fn memory_only() -> bool {
    MEMORY.get()
}
pub(crate) fn store(dib: crate::clipboard::Dib) {
    assert!(STORED.replace(Some(dib)).is_none());
}

unsafe fn check_handoff(owner: HWND) {
    use crate::{after_copy, home, preview};
    let mut msg = MSG::default();
    assert_ne!(
        PeekMessageW(
            &mut msg,
            owner,
            after_copy::READY,
            after_copy::READY,
            PM_REMOVE
        ),
        0
    );
    if memory_only() {
        let _published = STORED.take().expect("missing captured bitmap");
    }
    after_copy::receive(owner);
    for _ in 0..12 {
        if preview::visible_image().is_some() {
            break;
        }
        settle(12);
        after_copy::receive(owner);
    }
    let card = preview::visible_image().expect("preview unavailable");
    assert!(std::sync::Arc::ptr_eq(&card, &home::latest().unwrap()));
    assert_eq!((card.width, card.height), (800, 500));
    EXPECTED.with_borrow(|expected| {
        assert!(card.pixels.as_chunks::<800>().0.iter().eq(expected
            .as_chunks::<800>()
            .0
            .iter()
            .rev()));
    });
    preview::dismiss();
}

const MOVES: i32 = 48;
const BLUE: u32 = 0xff66add4;
const CENTRES: [Point; 4] = [(1020, 890), (-20, 650), (-1450, 600), (4500, 650)];
thread_local! {static EXPECTED: RefCell<Vec<u32>>=const{RefCell::new(Vec::new())};}

fn expected_image(areas: &[Area], selection: Area, frame: u32) -> Vec<u32> {
    let mut image = vec![0xff000000; 800 * 500];
    for area in areas {
        let Some(part) = area.intersection(selection) else {
            continue;
        };
        let tag = (area.x * 3 + area.y * 7 + area.width() / 16).rem_euclid(127) as u32;
        let vertical = 0xff1100b0 + (tag << 8) + frame;
        let horizontal = 0xffed1000 + tag + (frame << 8);
        for y in part.y..part.bottom {
            let row = (selection.bottom - 1 - y) as usize * 800;
            for x in part.x..part.right {
                let word = if (y - area.y - 37).rem_euclid(113) < 17 {
                    horizontal
                } else if (x - area.x - 31).rem_euclid(173) < 11 {
                    vertical
                } else {
                    BLUE
                };
                image[row + (x - selection.x) as usize] = word;
            }
        }
    }
    for (x, y) in CENTRES {
        for yy in y - 2..=y + 2 {
            for xx in x - 2..=x + 2 {
                if selection.contains((xx, yy)) {
                    image[((selection.bottom - 1 - yy) * 800 + xx - selection.x) as usize] = BLUE;
                }
            }
        }
    }
    image
}

/// Verify the entire packed DIB before EmptyClipboard. Do not log pixel data.
pub(crate) fn check_fixture(words: &[u32], width: usize, height: usize) {
    assert_eq!((width, height), (800, 500));
    assert_eq!(words.len(), width * height);
    EXPECTED.with_borrow(|expected| {
        assert_eq!(expected.len(), words.len());
        if let Some(i) = words.iter().zip(expected).position(|(a, b)| a != b) {
            let count = words.iter().zip(expected).filter(|(a, b)| a != b).count();
            eprintln!(
                "Mismatches {count}, GPU uses {}, known blue={}, black={}, tint={}, accent={}",
                capture::GPU_FRAMES.load(Ordering::Relaxed),
                words[i] == BLUE,
                words[i] == 0xff000000,
                words[i] == 0xff3f6c85,
                words[i] == 0xff3cefce
            );
            panic!(
                "Test pattern mismatch at ({}, {})",
                i % width,
                height - 1 - i / width
            );
        }
    });
}

unsafe fn settle(ms: u64) {
    let start = Instant::now();
    let mut msg = MSG::default();
    while start.elapsed() < Duration::from_millis(ms) {
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

struct Fixture {
    owner: HWND,
    canvas: HWND,
    python_pid: u32,
    sequence: u32,
    frame: u32,
    areas: Vec<Area>,
}
impl Fixture {
    unsafe fn paint(&self) {
        let mut pid = 0;
        GetWindowThreadProcessId(self.canvas, &mut pid);
        assert_eq!(pid, self.python_pid);
        let mut answer = 0;
        assert_ne!(
            SendMessageTimeoutW(
                self.canvas,
                WM_APP + 37,
                self.frame as usize,
                0,
                SMTO_ABORTIFHUNG,
                5000,
                &mut answer
            ),
            0
        );
        assert_eq!(answer, self.frame as usize);
    }
    unsafe fn sample(&mut self, case: &str, freeze: bool, from: Point, to: Point) {
        assert_eq!(self.sequence, GetClipboardSequenceNumber());
        EXPECTED_SEQUENCE.store(self.sequence, Ordering::SeqCst);
        *READY_TIME.lock().unwrap() = None;
        self.frame += 1;
        self.paint();
        let snapshot = self.frame;
        capture::GPU_FRAMES.store(0, Ordering::Relaxed);
        EXPECTED.replace(expected_image(
            &self.areas,
            Area::between(from, to),
            self.frame,
        ));
        // Make presentation stable before the test. Never flush inside the measured path.
        DwmFlush();
        let start = Instant::now();
        begin_mode(
            self.owner,
            freeze,
            crate::actions::Mode::Copy,
            memory_only() && self.frame % 2 == 1,
        )
        .unwrap();
        let begin_ms = start.elapsed().as_secs_f64() * 1000.;
        settle(240);
        let (hwnd, area) = STATE.with_borrow(|state| {
            let session = state.as_ref().unwrap();
            let panel = session
                .panels
                .iter()
                .find(|p| p.area.contains(from))
                .unwrap();
            assert_eq!(panel.frame.is_some(), freeze, "Unexpected rendering path");
            (panel.hwnd, panel.area)
        });
        let event =
            |(x, y): Point| ((x - area.x) as u16 as isize) | (((y - area.y) as u16 as isize) << 16);
        // Invoke only this test's own event handlers, with no synthetic system input.
        proc(hwnd, WM_LBUTTONDOWN, 1, event(from));
        let count = if case == "unsettled" {
            MOVES + 4
        } else {
            MOVES
        };
        let start = Instant::now();
        for i in 1..=MOVES {
            let pos = (
                from.0 + (to.0 - from.0) * i / count,
                from.1 + (to.1 - from.1) * i / count,
            );
            proc(hwnd, WM_MOUSEMOVE, 1, event(pos));
        }
        let moves_ms = start.elapsed().as_secs_f64() * 1000.;
        // A changing scene must be current in live mode but stay frozen in the other mode.
        if case == "changing" {
            settle(65);
            self.frame += 1;
            self.paint();
            EXPECTED.replace(expected_image(
                &self.areas,
                Area::between(from, to),
                if freeze { snapshot } else { self.frame },
            ));
            DwmFlush();
        }
        settle(110);
        if freeze {
            STATE.with_borrow(|v| {
                let s = v.as_ref().unwrap();
                for p in &s.panels {
                    assert!(!p.repaint.get(), "Frozen paint did not run");
                    assert_eq!(p.painted.get().map(|(r, _)| r), p.visible(s.selection()));
                }
            });
        }
        assert_eq!(self.sequence, GetClipboardSequenceNumber());
        if case == "unsettled" {
            // Deliberately expand beyond the old border and release immediately.
            proc(hwnd, WM_MOUSEMOVE, 1, event((to.0 - 8, to.1 - 5)));
        }
        let start = Instant::now();
        proc(hwnd, WM_LBUTTONUP, 0, event(to));
        let mut msg = MSG::default();
        assert_ne!(PeekMessageW(&mut msg, self.owner, COPY, COPY, PM_REMOVE), 0);
        end(self.owner, true);
        let handler_ms = start.elapsed().as_secs_f64() * 1000.;
        if memory_only() {
            check_handoff(self.owner);
            assert_eq!(self.sequence, GetClipboardSequenceNumber());
            println!("MEMORY {} {case}", if freeze { "freeze" } else { "live" });
            settle(80);
            return;
        }
        let instant = READY_TIME
            .lock()
            .unwrap()
            .take()
            .expect("missing publication timestamp");
        let ready_ms = instant.duration_since(start).as_secs_f64() * 1000.;
        let timeout = Instant::now();
        while OpenClipboard(self.owner) == 0 {
            assert!(timeout.elapsed() < Duration::from_secs(1));
            std::thread::sleep(Duration::from_millis(1));
        }
        let owned = GetClipboardOwner() == self.owner;
        let handle = if owned {
            GetClipboardData(CF_DIB.into())
        } else {
            null_mut()
        };
        let published = GetClipboardSequenceNumber();
        assert_ne!(CloseClipboard(), 0);
        let readable_ms = start.elapsed().as_secs_f64() * 1000.;
        assert!(owned && !handle.is_null(), "Clipboard ownership changed");
        assert_ne!(published, self.sequence);
        self.sequence = published;
        check_handoff(self.owner);
        let gpu = capture::GPU_FRAMES.load(Ordering::Relaxed);
        println!("SAMPLE {} {case} {gpu} {} {} {} {} {begin_ms:.4} {MOVES} {moves_ms:.4} {ready_ms:.4} {handler_ms:.4} {readable_ms:.4}",
            if freeze{"freeze"}else{"live"},from.0,from.1,to.0,to.1);
        settle(80);
        assert_eq!(published, GetClipboardSequenceNumber());
    }
}

#[test]
#[ignore = "Only run via tools/workflow.py with a controlled desktop and clipboard guard"]
fn real_pixels() {
    match std::env::var("QUICKSNIP_FIXTURE").as_deref() {
        Ok("coloured-bands-v2") => MEMORY.set(false),
        Ok("memory-bands-v1") => MEMORY.set(true),
        _ => panic!("Use tools/workflow.py to initialise a controlled fixture"),
    }
    let env = |key| std::env::var(key).unwrap().parse::<usize>().unwrap();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        live::prepare().unwrap();
        assert!(register());
        assert!(crate::preview::register());
        assert!(crate::toolbar::register());
        let owner = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("QuickSnip fixture"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!owner.is_null());
        let mut fixture = Fixture {
            owner,
            canvas: env("QUICKSNIP_CANVAS") as HWND,
            python_pid: env("QUICKSNIP_PYTHON_PID") as u32,
            sequence: if memory_only() {
                GetClipboardSequenceNumber()
            } else {
                env("QUICKSNIP_SEQUENCE") as u32
            },
            frame: 0,
            areas: capture::displays().unwrap(),
        };
        crate::gpu::prepare();
        warm();
        settle(500);
        if std::env::var_os("QUICKSNIP_LIVE_SERIES").is_some() {
            for _ in 0..8 {
                fixture.sample("primary", false, (620, 640), (1420, 1140));
            }
            clear();
            crate::toolbar::destroy();
            DestroyWindow(owner);
            return;
        }
        for i in 0..5 {
            for freeze in [i % 2 == 1, i % 2 == 0] {
                fixture.sample("primary", freeze, (620, 640), (1420, 1140));
            }
        }
        for (case, a, b) in [
            ("reverse", (1420, 1140), (620, 640)),
            ("cross", (-420, 400), (380, 900)),
            ("left", (-1850, 350), (-1050, 850)),
            ("portrait", (4100, 400), (4900, 900)),
            ("changing", (620, 640), (1420, 1140)),
            ("unsettled", (620, 640), (1420, 1140)),
        ] {
            if [a, b]
                .iter()
                .all(|&pt| fixture.areas.iter().any(|r| r.contains(pt)))
            {
                for freeze in [false, true] {
                    fixture.sample(case, freeze, a, b);
                }
            }
        }
        clear();
        crate::toolbar::destroy();
        DestroyWindow(owner);
    }
}
