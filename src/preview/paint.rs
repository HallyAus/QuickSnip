use super::*;

const PANEL: u32 = 0x182730;
const MINT: u32 = 0x61ead0;
const INK: u32 = 0x102329;
const WHITE: u32 = 0xedf6f8;
const MUTED: u32 = 0xabc2cc;

fn bgr(rgb: u32) -> u32 {
    (rgb & 0xff) << 16 | rgb & 0xff00 | rgb >> 16
}

unsafe fn rounded(dc: HDC, a: Area, diameter: i32, color: u32) {
    SetDCBrushColor(dc, bgr(color));
    RoundRect(dc, a.x, a.y, a.right + 1, a.bottom + 1, diameter, diameter);
}

unsafe fn label(dc: HDC, a: Area, content: &str, size: i32, color: u32, align: u32, icon: bool) {
    let font = CreateFontW(
        -size,
        0,
        0,
        0,
        if icon { 400 } else { 550 },
        0,
        0,
        0,
        1,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        if icon {
            w!("Segoe Fluent Icons")
        } else {
            w!("Segoe UI")
        },
    );
    let previous = SelectObject(dc, font);
    SetTextColor(dc, bgr(color));
    let words = content.encode_utf16().collect::<Vec<_>>();
    DrawTextW(
        dc,
        words.as_ptr(),
        words.len() as i32,
        &mut a.rect(),
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
    );
    SelectObject(dc, previous);
    DeleteObject(font);
}

pub(super) fn fit(bounds: Area, width: usize, height: usize) -> Area {
    let scale = (bounds.width() as f64 / width as f64)
        .min(bounds.height() as f64 / height as f64)
        .min(2.0);
    let w = ((width as f64 * scale).round() as i32).max(1);
    let h = ((height as f64 * scale).round() as i32).max(1);
    let x = bounds.x + (bounds.width() - w) / 2;
    let y = bounds.y + (bounds.height() - h) / 2;
    Area::between((x, y), (x + w, y + h))
}

unsafe fn thumbnail(dc: HDC, card: &Card) {
    let l = card.layout;
    let img = &card.image;
    let target = fit(l.image.grow(-2), img.width, img.height);
    let clip = l.image.grow(-1);
    let diameter = l.px(12);
    rounded(dc, l.image, diameter, 0x39505b);
    rounded(dc, clip, diameter, 0x0e1921);
    let region = CreateRoundRectRgn(
        clip.x,
        clip.y,
        clip.right + 1,
        clip.bottom + 1,
        diameter,
        diameter,
    );
    let saved = SaveDC(dc);
    ExtSelectClipRgn(dc, region, RGN_AND);
    DeleteObject(region);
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
    SetStretchBltMode(dc, HALFTONE);
    SetBrushOrgEx(dc, 0, 0, null_mut());
    StretchDIBits(
        dc,
        target.x,
        target.y,
        target.width(),
        target.height(),
        0,
        0,
        img.width as i32,
        img.height as i32,
        img.pixels.as_ptr().cast(),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
    RestoreDC(dc, saved);
}

// Hover only repaints the buttons. In particular it never scales a long
// scrolling capture again while moving the pointer across the footer.
pub(super) unsafe fn refresh_actions(card: &Card) {
    for r in card.layout.buttons.into_iter().chain([card.layout.close]) {
        InvalidateRect(card.hwnd, &r.rect(), 0);
    }
}

pub(super) unsafe fn render(dc: HDC, card: &Card, dirty: RECT) {
    let saved = SaveDC(dc);
    SetBkMode(dc, TRANSPARENT as i32);
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SelectObject(dc, GetStockObject(NULL_PEN));
    let l = card.layout;
    let px = |v| l.px(v);
    let bounds = Area::between((0, 0), (l.frame.width(), l.frame.height()));
    rounded(dc, bounds, px(16), 0x405660);
    rounded(dc, bounds.grow(-1), px(16), PANEL);
    let check = Area::between((px(15), px(13)), (px(37), px(35)));
    rounded(dc, check, px(22), MINT);
    label(dc, check, "\u{e73e}", px(13), INK, DT_CENTER, true);
    label(
        dc,
        Area::between((px(46), 0), (px(142), px(48))),
        "Copied",
        px(16),
        WHITE,
        DT_LEFT,
        false,
    );
    label(
        dc,
        Area::between((px(123), 0), (px(299), px(48))),
        &format!("{} × {} px", card.image.width, card.image.height),
        px(13),
        MUTED,
        DT_RIGHT,
        false,
    );
    if card.hover.get() == Some(Action::Close) {
        rounded(dc, l.close, px(10), 0x3a505c);
    }
    label(dc, l.close, "\u{e711}", px(13), WHITE, DT_CENTER, true);
    if RectVisible(dc, &l.image.rect()) != 0 {
        thumbnail(dc, card);
    }
    for (r, (action, icon, caption, label_width)) in l.buttons.into_iter().zip([
        (Action::Edit, "\u{e70f}", "Edit", 26),
        (Action::Pin, "\u{e718}", "Pin", 21),
        (Action::Save, "\u{e74e}", "Save", 31),
    ]) {
        if r.bottom <= dirty.top || r.y >= dirty.bottom {
            continue;
        }
        let hot = card.hover.get() == Some(action);
        let pressed = hot && card.pressed.get() == Some(action);
        let (bg, fg) = if action == Action::Edit {
            (
                if pressed {
                    0x44bca7
                } else if hot {
                    0x8ef5de
                } else {
                    MINT
                },
                INK,
            )
        } else {
            (
                if pressed {
                    0x21313d
                } else if hot {
                    0x3b5664
                } else {
                    0x2a404c
                },
                WHITE,
            )
        };
        rounded(dc, r, px(11), bg);
        let x = r.x + (r.width() - px(label_width + 24)) / 2;
        label(
            dc,
            Area {
                x,
                right: x + px(17),
                ..r
            },
            icon,
            px(15),
            fg,
            DT_CENTER,
            true,
        );
        label(
            dc,
            Area { x: x + px(24), ..r },
            caption,
            px(14),
            fg,
            DT_LEFT,
            false,
        );
    }
    RestoreDC(dc, saved);
}
