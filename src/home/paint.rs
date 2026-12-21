//! Native buttons keep their Win32 accessible name, keyboard focus and command ID.
use super::*;

const BG: u32 = 0x101a22;
const TOP: u32 = 0x182730;
const TEXT_COLOR: u32 = 0xf3f9fb;
const DIM: u32 = 0xa6bac5;
const ACCENT: u32 = 0x61ead0;
const BORDER: u32 = 0x30424d;

fn bgr(rgb: u32) -> u32 {
    (rgb & 255) << 16 | (rgb & 0xff00) | (rgb >> 16)
}
unsafe fn ink(dc: HDC, c: u32) -> HBRUSH {
    SetDCBrushColor(dc, bgr(c));
    GetStockObject(DC_BRUSH)
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
unsafe fn fill(dc: HDC, r: RECT, c: u32) {
    FillRect(dc, &r, ink(dc, c));
}
unsafe fn pill(dc: HDC, r: RECT, c: u32, radius: i32) {
    SelectObject(dc, ink(dc, c));
    SelectObject(dc, GetStockObject(NULL_PEN));
    RoundRect(
        dc,
        r.left,
        r.top,
        r.right + 1,
        r.bottom + 1,
        radius * 2,
        radius * 2,
    );
}
unsafe fn caption(dc: HDC, r: RECT, text: &str, size: i32, color: u32, weight: i32, align: u32) {
    let font = CreateFontW(
        -size,
        0,
        0,
        0,
        weight,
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
    let old = SelectObject(dc, font);
    let words: Vec<_> = text.encode_utf16().collect();
    draw(dc, r, &words, color, align);
    SelectObject(dc, old);
    DeleteObject(font);
}
unsafe fn draw(dc: HDC, mut r: RECT, words: &[u16], color: u32, align: u32) {
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, bgr(color));
    DrawTextW(
        dc,
        words.as_ptr(),
        words.len() as i32,
        &mut r,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
    );
}
unsafe fn icon(dc: HDC, r: RECT, code: u16, size: i32, color: u32) {
    let font = CreateFontW(
        -size,
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        w!("Segoe Fluent Icons"),
    );
    let old = SelectObject(dc, font);
    draw(dc, r, &[code], color, DT_CENTER);
    SelectObject(dc, old);
    DeleteObject(font);
}

// A miniature landscape in a crop frame. Keep the empty state distinct from a
// captured thumbnail. Use a double resolution buffer and smooth the final edges.
unsafe fn landscape(dc: HDC, l: Layout, cx: i32, cy: i32) {
    let s = l.px(128);
    let tmp = CreateCompatibleDC(dc);
    if tmp.is_null() {
        return;
    }
    let bmp = CreateCompatibleBitmap(dc, 384, 288);
    if bmp.is_null() {
        DeleteDC(tmp);
        return;
    }
    let old = SelectObject(tmp, bmp);
    fill(tmp, rect(0, 0, 384, 288), BG);
    let shape = |points: &[(i32, i32)], col: u32| {
        SelectObject(tmp, ink(tmp, col));
        let pts = points
            .iter()
            .map(|&(x, y)| POINT { x, y })
            .collect::<Vec<_>>();
        Polygon(tmp, pts.as_ptr(), pts.len() as i32);
    };
    SelectObject(tmp, GetStockObject(NULL_PEN));
    shape(&[(68, 74), (281, 22), (325, 203), (111, 254)], 0x22454f);
    pill(tmp, rect(82, 70, 236, 171), 0x426272, 20);
    pill(tmp, rect(85, 73, 230, 165), 0x172c38, 18);
    pill(tmp, rect(104, 93, 192, 126), 0x274955, 9);
    SelectObject(tmp, ink(tmp, 0xffd296));
    Ellipse(tmp, 234, 111, 267, 144);
    shape(&[(104, 188), (159, 129), (234, 216), (104, 216)], 0x309c96);
    shape(
        &[
            (137, 216),
            (182, 169),
            (201, 184),
            (228, 153),
            (296, 206),
            (296, 216),
        ],
        0x68dfc8,
    );
    for (x, y, dx, dy) in [
        (56_i32, 46_i32, 1, 1),
        (344, 46, -1, 1),
        (56, 264, 1, -1),
        (344, 264, -1, -1),
    ] {
        pill(tmp, rect(x.min(x + dx * 42) - 4, y - 4, 50, 9), ACCENT, 4);
        pill(tmp, rect(x - 4, y.min(y + dy * 42) - 4, 9, 50), ACCENT, 4);
    }
    let mode = SetStretchBltMode(dc, HALFTONE);
    SetBrushOrgEx(dc, 0, 0, null_mut());
    StretchBlt(
        dc,
        cx - s / 2,
        cy - 3 * s / 8,
        s,
        3 * s / 4,
        tmp,
        0,
        0,
        384,
        288,
        SRCCOPY,
    );
    SetStretchBltMode(dc, mode);
    SelectObject(tmp, old);
    DeleteObject(bmp);
    DeleteDC(tmp);
}

pub(super) unsafe fn base(dc: HDC, l: Layout) {
    let (w, h) = (l.width, l.height);
    let p = |n| l.px(n);
    fill(dc, rect(0, 0, w, h), BG);
    fill(dc, rect(0, 0, w, p(78)), TOP);
    fill(dc, rect(0, p(78) - 1, w, 1), BORDER);
    if PAGE.get() == Page::Settings {
        caption(
            dc,
            rect(p(190), 0, w - p(330), p(75)),
            "Settings",
            p(18),
            TEXT_COLOR,
            600,
            DT_LEFT,
        );
    } else {
        fill(dc, rect(p(173), p(28), 1, p(22)), BORDER);
        fill(dc, rect(p(22), p(132), w - p(44), 1), BORDER);
        if count() == 0 {
            let (title, body) = match PAGE.get() {
                Page::Saved if LOADING.get() => ("Loading saved snips", "Reading local PNGs…"),
                Page::Saved => (
                    "No saved snips",
                    "Enable PNG history in Settings to keep copies on this PC.",
                ),
                _ if !preferences::recents() => (
                    "Recent snips are off",
                    "You can turn them back on in Settings.",
                ),
                _ => (
                    "Ready to snip",
                    "Select New snip, then drag over the area you want to copy.",
                ),
            };
            let cy = (p(132) + h - p(54)) / 2;
            landscape(dc, l, w / 2, cy - p(41));
            caption(
                dc,
                rect(0, cy + p(23), w, p(32)),
                title,
                p(22),
                TEXT_COLOR,
                600,
                DT_CENTER,
            );
            caption(
                dc,
                rect(p(12), cy + p(58), w - p(24), p(25)),
                body,
                p(15),
                DIM,
                400,
                DT_CENTER,
            );
        }
    }
    fill(dc, rect(0, h - p(54), w, p(54)), TOP);
    fill(dc, rect(0, h - p(54), w, 1), BORDER);
    let y = h - p(54);
    if crate::SNIP_HOTKEY.get() {
        icon(dc, rect(p(21), y, p(21), p(54)), 0xe945, p(16), ACCENT);
        caption(
            dc,
            rect(p(49), y, p(100), p(54)),
            "Instant snip",
            p(14),
            TEXT_COLOR,
            550,
            DT_LEFT,
        );
        let mut x = p(141);
        for (key, key_w) in [("Ctrl", 38), ("Shift", 44), ("F9", 31)] {
            let width = p(key_w);
            pill(dc, rect(x, y + p(14), width, p(26)), 0x334751, p(5));
            caption(
                dc,
                rect(x, y + p(14), width, p(26)),
                key,
                p(13),
                TEXT_COLOR,
                550,
                DT_CENTER,
            );
            x += width + p(5);
        }
    } else {
        caption(
            dc,
            rect(p(22), y, w / 2, p(54)),
            "Ctrl+Shift+F9 is in use",
            p(14),
            DIM,
            400,
            DT_LEFT,
        );
    }
    let status = match PAGE.get() {
        Page::Settings => concat!("QuickSnip ", env!("CARGO_PKG_VERSION")),
        Page::Saved => "Latest 6 saved images",
        _ if history::enabled() => "PNG history on",
        _ if preferences::recents() => "This session only",
        _ => "Recent snips off",
    };
    caption(
        dc,
        rect(w / 2, y, w / 2 - p(22), p(54)),
        status,
        p(13),
        DIM,
        400,
        DT_RIGHT,
    );
}

unsafe fn thumbnail(
    dc: HDC,
    l: Layout,
    r: RECT,
    img: &Image,
    width: usize,
    height: usize,
    hot: bool,
) {
    let p = |n| l.px(n);
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let inner = rect(r.left + p(6), r.top + p(6), w - p(12), h - p(37));
    pill(dc, r, if hot { ACCENT } else { BORDER }, p(11));
    let mut inside = r;
    InflateRect(&mut inside, -1, -1);
    pill(dc, inside, if hot { 0x223e47 } else { TOP }, p(10));
    let max_w = inner.right - inner.left;
    let max_h = inner.bottom - inner.top;
    if max_w < 1 || max_h < 1 {
        return;
    }
    let ratio = (max_w as f64 / img.width as f64).min(max_h as f64 / img.height as f64);
    let pw = ((img.width as f64 * ratio).round() as i32).max(1);
    let ph = ((img.height as f64 * ratio).round() as i32).max(1);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: img.width as i32,
            biHeight: -(img.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    fill(dc, inner, 0x0c161d);
    SetStretchBltMode(dc, HALFTONE);
    SetBrushOrgEx(dc, 0, 0, null_mut());
    StretchDIBits(
        dc,
        inner.left + (max_w - pw) / 2,
        inner.top + (max_h - ph) / 2,
        pw,
        ph,
        0,
        0,
        img.width as i32,
        img.height as i32,
        img.pixels.as_ptr().cast(),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
    caption(
        dc,
        rect(r.left + p(12), inner.bottom, w - p(47), p(30)),
        &format!("{width} × {height}"),
        p(13),
        TEXT_COLOR,
        500,
        DT_LEFT,
    );
    icon(
        dc,
        rect(r.right - p(33), inner.bottom, p(26), p(30)),
        0xe70f,
        p(14),
        ACCENT,
    );
}

pub(super) unsafe fn control(dc: HDC, l: Layout, id: usize, r: RECT, state: u32) {
    let p = |n| l.px(n);
    let saved = SaveDC(dc);
    let pressed = state & ODS_SELECTED != 0;
    let hot = state & (ODS_HOTLIGHT | ODS_SELECTED | ODS_FOCUS) != 0;
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    let local = |x, y, ww, hh| rect(r.left + p(x), r.top + p(y), p(ww), p(hh));
    fill(dc, r, if id <= SETTINGS { TOP } else { BG });
    if id >= ITEM {
        let i = id - ITEM;
        if PAGE.get() == Page::Saved {
            FILES.with_borrow(|items| {
                if let Some(it) = items.get(i) {
                    thumbnail(dc, l, r, &it.thumb, it.width, it.height, hot);
                }
            });
        } else {
            RECENTS.with_borrow(|items| {
                if let Some(it) = items.get(i) {
                    thumbnail(dc, l, r, it, it.width, it.height, hot);
                }
            });
        }
    } else if id == RECENT || id == SAVED {
        let active = (id == RECENT) == (PAGE.get() == Page::Recent);
        let color = if active {
            ACCENT
        } else if hot {
            TEXT_COLOR
        } else {
            DIM
        };
        caption(dc, r, NAMES[id - 1], p(16), color, 600, DT_CENTER);
        if active {
            pill(
                dc,
                rect(r.left + p(4), r.bottom - p(3), w - p(8), p(3)),
                ACCENT,
                p(1),
            );
        }
    } else if (PREVIEW..=DEFAULTS).contains(&id) {
        let (glyph, detail) = match id {
            PREVIEW => (0xe7f4, "See a small preview after copying a screenshot."),
            SESSION => (
                0xe81c,
                "Keep up to six images in memory. Turning this off clears them.",
            ),
            DISK => (0xe8b7, "Keep the last ten copied images in a local folder."),
            LOGIN => (0xe768, "Start quietly in the notification area."),
            _ => (
                0xe774,
                "Choose the screen clipping app in Windows Settings.",
            ),
        };
        pill(dc, r, if hot { 0x223a46 } else { TOP }, p(9));
        icon(
            dc,
            rect(r.left + p(10), r.top, p(34), h),
            glyph,
            p(19),
            ACCENT,
        );
        let cy = r.top + h / 2;
        caption(
            dc,
            rect(r.left + p(52), cy - p(21), w - p(145), p(21)),
            NAMES[id - 1],
            p(15),
            TEXT_COLOR,
            600,
            DT_LEFT,
        );
        caption(
            dc,
            rect(r.left + p(52), cy + 1, w - p(130), p(20)),
            detail,
            p(13),
            DIM,
            400,
            DT_LEFT,
        );
        let x = r.right - p(62);
        if id == DEFAULTS {
            icon(dc, rect(x, r.top, p(42), h), 0xe8a7, p(16), DIM);
        } else {
            let on = toggle(id);
            pill(
                dc,
                rect(x, cy - p(11), p(43), p(22)),
                if on { ACCENT } else { 0x49606a },
                p(11),
            );
            let dot = x + if on { p(24) } else { p(4) };
            pill(
                dc,
                rect(dot, cy - p(7), p(15), p(15)),
                if on { BG } else { TEXT_COLOR },
                p(8),
            );
        }
    } else {
        let (glyph, label) = match id {
            START => (0xe710, NAMES[0]),
            FREEZE => (0xe769, NAMES[1]),
            TEXT => (0xe8d2, NAMES[2]),
            SCROLL => (0xe74b, NAMES[3]),
            SETTINGS if PAGE.get() == Page::Settings => (0xe72b, "Back"),
            SETTINGS => (0xe713, "Settings"),
            _ if PAGE.get() == Page::Saved => (0xe8b7, "Open folder"),
            _ => (0xe894, "Clear recent"),
        };
        let primary = id == START;
        let color = if primary {
            0x0b2c2c
        } else if id == MORE {
            DIM
        } else {
            TEXT_COLOR
        };
        if primary {
            pill(
                dc,
                r,
                if pressed {
                    0x38cbb7
                } else if hot {
                    0x82f6dc
                } else {
                    ACCENT
                },
                p(9),
            );
        } else if hot {
            pill(dc, r, 0x29404a, p(8));
        }
        let start = if primary {
            17
        } else if id == MORE {
            13
        } else {
            7
        };
        icon(
            dc,
            local(start, 0, 22, if id == MORE { 36 } else { 42 }),
            glyph,
            p(if primary { 19 } else { 16 }),
            color,
        );
        caption(
            dc,
            rect(r.left + p(start + 28), r.top, w - p(start + 28), h),
            label,
            p(if primary { 16 } else { 14 }),
            color,
            if primary { 650 } else { 500 },
            DT_LEFT,
        );
    }
    if state & ODS_FOCUS != 0 && state & ODS_NOFOCUSRECT == 0 {
        let mut focus = r;
        InflateRect(&mut focus, -p(4), -p(4));
        DrawFocusRect(dc, &focus);
    }
    RestoreDC(dc, saved);
}

pub(super) unsafe fn window(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    let layout = Layout::window(hwnd);
    if layout.width > 0 && layout.height > 0 {
        let mem = CreateCompatibleDC(dc);
        let bm = CreateCompatibleBitmap(dc, layout.width, layout.height);
        if !mem.is_null() && !bm.is_null() {
            let old = SelectObject(mem, bm);
            base(mem, layout);
            BitBlt(dc, 0, 0, layout.width, layout.height, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
        } else {
            base(dc, layout);
        }
        if !bm.is_null() {
            DeleteObject(bm);
        }
        if !mem.is_null() {
            DeleteDC(mem);
        }
    }
    EndPaint(hwnd, &ps);
}
