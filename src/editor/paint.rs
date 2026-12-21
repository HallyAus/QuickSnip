//! Win32 drawing. Preview outlines are cheap to move. Final marks are
//! rasterized in image coordinates by drawing.rs only on mouse release.
use super::*;

const PANEL: u32 = 0x182730;
const LINE: u32 = 0x304650;
const MINT: u32 = 0x61ead0;
const INK: u32 = 0x102329;
const WHITE: u32 = 0xedf6f8;
const ACCENTS: [u32; 3] = [0xff5f75, 0xffda25, 0x81caff];

fn bgr(rgb: u32) -> u32 {
    (rgb & 0xff) << 16 | (rgb & 0xff00) | rgb >> 16
}

unsafe fn brush(dc: HDC, color: u32) -> HBRUSH {
    SetDCBrushColor(dc, bgr(color));
    GetStockObject(DC_BRUSH)
}

unsafe fn label(dc: HDC, text: &str, mut rect: RECT, size: i32, color: u32, align: u32) {
    let font = CreateFontW(-size, 0, 0, 0, 550, 0, 0, 0, 1, 0, 0, 5, 0, w!("Segoe UI"));
    let old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, bgr(color));
    let chars: Vec<_> = text.encode_utf16().collect();
    DrawTextW(
        dc,
        chars.as_ptr(),
        chars.len() as i32,
        &mut rect,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
    );
    SelectObject(dc, old);
    DeleteObject(font);
}

pub(super) unsafe fn button(v: &View, id: usize, item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let mut r = item.rcItem;
    let selected = id
        == match v.tool.get() {
            Tool::Arrow => ARROW,
            Tool::Highlight => HIGHLIGHT,
            Tool::Blur => BLUR,
        };
    let (bg, fg) = if item.itemState & ODS_DISABLED != 0 {
        (PANEL, 0x829399)
    } else if item.itemState & ODS_SELECTED != 0 {
        (0x385669, WHITE)
    } else if id == COPY {
        (MINT, INK)
    } else if selected {
        (0x17483f, MINT)
    } else {
        (0x253843, WHITE)
    };
    FillRect(dc, &r, brush(dc, PANEL));
    SelectObject(dc, brush(dc, bg));
    SelectObject(dc, GetStockObject(NULL_PEN));
    RoundRect(
        dc,
        r.left,
        r.top,
        r.right + 1,
        r.bottom + 1,
        v.px(12),
        v.px(12),
    );
    if item.itemState & ODS_FOCUS != 0 {
        let mut focus = r;
        InflateRect(&mut focus, -2, -2);
        DrawFocusRect(dc, &focus);
    }
    if id <= BLUR {
        let x = v.px(14);
        let y = r.bottom / 2;
        let d = v.px(4);
        brush(dc, ACCENTS[id - 1]);
        Ellipse(dc, x - d, y - d, x + d + 1, y + d + 1);
        r.left += v.px(15);
    }
    let name = if id == COPY && v.copied.get() {
        "Copied"
    } else {
        BUTTONS[id - 1].0
    };
    label(dc, name, r, v.px(14), fg, DT_CENTER);
    RestoreDC(dc, saved);
}

unsafe fn preview(dc: HDC, l: Layout, m: Mark) {
    let x = |n: f32| l.image.x + (n * l.image.width() as f32 / l.size.0 as f32).round() as i32;
    let y = |n: f32| l.image.y + (n * l.image.height() as f32 / l.size.1 as f32).round() as i32;
    if m.tool == Tool::Arrow {
        let width = ((2 * m.radius) as f64 * l.scale).round().max(1.0) as i32;
        for (thickness, color) in [(width + 2, 0xffffff), (width, 0xf2314a)] {
            let pen = CreatePen(PS_SOLID, thickness, bgr(color));
            let old = SelectObject(dc, pen);
            for ((ax, ay), (bx, by)) in drawing::segments(m) {
                MoveToEx(dc, x(ax + 0.5), y(ay + 0.5), null_mut());
                LineTo(dc, x(bx + 0.5), y(by + 0.5));
            }
            SelectObject(dc, old);
            DeleteObject(pen);
        }
    } else {
        let a = m.bounds();
        let frame = Area::between(
            (x(a.x as f32), y(a.y as f32)),
            (x(a.right as f32), y(a.bottom as f32)),
        );
        let color = if m.tool == Tool::Highlight {
            ACCENTS[1]
        } else {
            ACCENTS[2]
        };
        for (grow, c) in [(1, INK), (0, color), (-1, color)] {
            let band = frame.grow(grow);
            if !band.empty() {
                FrameRect(dc, &band.rect(), brush(dc, c));
            }
        }
    }
}

pub(super) unsafe fn canvas(dc: HDC, v: &View, l: Layout) {
    let saved = SaveDC(dc);
    let r = l.canvas;
    IntersectClipRect(dc, r.x, r.y, r.right, r.bottom);
    let target = l.image;
    let doc = v.doc.borrow();
    let img = doc.image();
    // Restrict source rows before invoking GDI, especially on tall snips.
    let first = (l.local((0, r.y)).1 - 2).max(0);
    let last = (l.local((0, r.bottom)).1 + 2).min(l.size.1);
    let row =
        |n: i32| target.y + (n as f64 * target.height() as f64 / l.size.1 as f64).round() as i32;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: l.size.0,
            biHeight: first - last,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    SetStretchBltMode(
        dc,
        if l.scale < 1.0 {
            HALFTONE
        } else {
            COLORONCOLOR
        },
    );
    SetBrushOrgEx(dc, 0, 0, null_mut());
    let rows = img.pixels[first as usize * img.width..].as_ptr();
    StretchDIBits(
        dc,
        target.x,
        row(first),
        target.width(),
        row(last) - row(first),
        0,
        0,
        l.size.0,
        last - first,
        rows.cast(),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
    if let Some(Drag::Mark(m)) = v.drag.get() {
        preview(dc, l, m);
    }
    RestoreDC(dc, saved);
}

pub(super) unsafe fn window(hwnd: HWND, v: &View) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut r = RECT::default();
    GetClientRect(hwnd, &mut r);
    if !dc.is_null() && r.bottom > 0 && r.right > 0 {
        let saved = SaveDC(dc);
        let layout = v.layout(hwnd);
        let bounds = Area::between((0, 0), (r.right, r.bottom));
        let image = layout
            .image
            .intersection(layout.canvas)
            .unwrap_or(layout.canvas);
        // Paint each band only once, without erasing underneath the image.
        bounds.outside(image, |a| {
            FillRect(dc, &a.rect(), brush(dc, 0x0e171f));
        });
        if v.edit.get() {
            let top = v.toolbar(r.right);
            let mut footer = RECT {
                top: r.bottom - v.px(32),
                ..r
            };
            FillRect(dc, &RECT { bottom: top, ..r }, brush(dc, PANEL));
            FillRect(
                dc,
                &RECT {
                    top: top - 1,
                    bottom: top,
                    ..r
                },
                brush(dc, LINE),
            );
            FillRect(dc, &footer, brush(dc, PANEL));
            footer.left = v.px(14);
            footer.right -= v.px(14);
            let status = format!(
                "{} × {} px    ·    {:.0}%",
                v.size.0,
                v.size.1,
                layout.scale * 100.0
            );
            label(dc, &status, footer, v.px(13), 0xb0c7d0, DT_LEFT);
            footer.left += v.px(188);
            let hint = if v.copied.get() {
                "Copied to clipboard"
            } else if v.tool.get() == Tool::Blur {
                "Blur may leave text readable"
            } else if r.right < v.px(610) {
                "Ctrl + wheel to zoom"
            } else {
                "Ctrl + wheel to zoom     ·     Space + drag to pan     ·     0 to fit"
            };
            label(
                dc,
                hint,
                footer,
                v.px(13),
                if v.copied.get() { MINT } else { 0xb0c7d0 },
                DT_RIGHT,
            );
        }
        canvas(dc, v, layout);
        RestoreDC(dc, saved);
    }
    EndPaint(hwnd, &ps);
}
