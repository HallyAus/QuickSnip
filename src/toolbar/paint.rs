use super::*;

const PANEL: u32 = 0x182730;
const MINT: u32 = 0x61ead0;

fn bgr(rgb: u32) -> u32 {
    (rgb << 16) & 0xff0000 | (rgb & 0xff00) | rgb >> 16
}

unsafe fn rounded(dc: HDC, a: Area, diameter: i32, rgb: u32) {
    SetDCBrushColor(dc, bgr(rgb));
    RoundRect(dc, a.x, a.y, a.right + 1, a.bottom + 1, diameter, diameter);
}

unsafe fn text(dc: HDC, words: &[u16], mut bounds: RECT) {
    DrawTextW(
        dc,
        words.as_ptr(),
        words.len() as i32,
        &mut bounds,
        DT_VCENTER | DT_SINGLELINE | DT_CENTER | DT_NOPREFIX,
    );
}

unsafe fn content(dc: HDC, bar: Bar, area: Area) {
    let save = SaveDC(dc);
    let px = |v| bar.layout.px(v);
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SelectObject(dc, GetStockObject(NULL_PEN));
    SetBkMode(dc, TRANSPARENT as i32);
    SetDCBrushColor(dc, bgr(PANEL));
    FillRect(dc, &area.rect(), GetStockObject(DC_BRUSH));
    rounded(dc, area, px(24), 0x455b64);
    rounded(dc, area.grow(-px(1)), px(22), PANEL);

    let font = |size, weight, face| {
        CreateFontW(
            -px(size),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            face,
        )
    };
    let icons = font(16, 400, w!("Segoe Fluent Icons"));
    let labels = font(14, 600, w!("Segoe UI"));

    // The grip and close control sit outside the mode group.
    let grip = bar.hot == Some(Target::Grip);
    SetDCBrushColor(dc, bgr(if grip { MINT } else { 0x8ba4ae }));
    for y in [19, 25, 31] {
        for x in [11, 17] {
            Ellipse(dc, px(x), px(y), px(x + 3), px(y + 3));
        }
    }
    SetDCBrushColor(dc, bgr(0x405760));
    let line = Area::between((px(455), px(14)), (px(456), px(38)));
    FillRect(dc, &line.rect(), GetStockObject(DC_BRUSH));

    for (target, left, right, glyph, title) in BUTTONS {
        let bounds = bar.layout.button(left, right);
        let selected = target == Target::Mode(bar.mode);
        let hover = Some(target) == bar.hot;
        let pressed = hover && bar.pressed.is_some_and(|(item, _)| item == target);
        let color = match (target, selected, hover, pressed) {
            (Target::Close, _, true, true) => 0x972536,
            (Target::Close, _, true, _) => 0xc42b3f,
            (_, true, _, true) => 0x3cc4ae,
            (_, true, true, _) => 0x8ff1dd,
            (_, true, _, _) => MINT,
            (_, _, _, true) => 0x3e5764,
            (_, _, true, _) => 0x304650,
            _ => PANEL,
        };
        if color != PANEL {
            rounded(dc, bounds, px(14), color);
        }
        SetTextColor(dc, bgr(if selected { 0x102329 } else { 0xedf6f8 }));
        if title.is_empty() {
            SelectObject(dc, icons);
            text(dc, &[glyph], bounds.rect());
            continue;
        }
        let words: Vec<_> = title.encode_utf16().collect();
        let mut measured = SIZE::default();
        SelectObject(dc, labels);
        GetTextExtentPoint32W(dc, words.as_ptr(), words.len() as i32, &mut measured);
        let x = bounds.x + (bounds.width() - measured.cx - px(24)) / 2;
        let mut r = bounds.rect();
        r.left = x + px(24);
        r.right = r.left + measured.cx;
        text(dc, &words, r);
        r.left = x;
        r.right = x + px(18);
        SelectObject(dc, icons);
        text(dc, &[glyph], r);
    }
    RestoreDC(dc, save);
    DeleteObject(icons);
    DeleteObject(labels);
}

// Composite these small controls together to avoid a flash between hover states.
pub(super) unsafe fn draw(target: HDC, bar: Bar) {
    let area = bar.layout.client();
    let dc = CreateCompatibleDC(target);
    if dc.is_null() {
        return content(target, bar, area);
    }
    let bitmap = CreateCompatibleBitmap(target, area.width(), area.height());
    if bitmap.is_null() {
        DeleteDC(dc);
        return content(target, bar, area);
    }
    let old = SelectObject(dc, bitmap);
    content(dc, bar, area);
    BitBlt(target, 0, 0, area.width(), area.height(), dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}
