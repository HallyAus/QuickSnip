"""Interactive local benchmark. Only run on an idle, unlocked Windows desktop."""

import argparse
import ctypes as c
import json
import pathlib
import statistics
import time
from ctypes import wintypes as w

from clipguard import _bind, _close, _get, _has, _open, _seq

now = time.perf_counter
u, g, k = (c.WinDLL(n, use_last_error=True) for n in ("user32", "gdi32", "kernel32"))
if not u.SetProcessDpiAwarenessContext(c.c_void_p(-4)):
    raise c.WinError(c.get_last_error())
P, I, U, W, L, B = c.c_void_p, c.c_int, c.c_uint, w.WPARAM, w.LPARAM, w.BOOL


def ui(name, result, *args):
    return _bind(u, name, result, *args)


PROC = c.WINFUNCTYPE(L, P, U, W, L)


class Class(c.Structure):
    _fields_ = [
        ("style", U),
        ("proc", PROC),
        ("a", I),
        ("b", I),
        ("inst", P),
        ("icon", P),
        ("cursor", P),
        ("brush", P),
        ("menu", w.LPCWSTR),
        ("name", w.LPCWSTR),
    ]


default = ui("DefWindowProcW", L, P, U, W, L)
register = ui("RegisterClassW", w.ATOM, c.POINTER(Class))
window = ui("CreateWindowExW", P, U, w.LPCWSTR, w.LPCWSTR, U, I, I, I, I, P, P, P, P)
destroy = ui("DestroyWindow", B, P)
getdc = ui("GetDC", P, P)
releasedc = ui("ReleaseDC", I, P, P)
wndat = ui("WindowFromPoint", P, w.POINT)
request = ui("PostMessageW", B, P, U, W, L)
fg = ui("GetForegroundWindow", P)
getclass = ui("GetClassNameW", I, P, w.LPWSTR, I)
getpid = ui("GetWindowThreadProcessId", U, P, c.POINTER(U))
peek = ui("PeekMessageW", B, c.POINTER(w.MSG), P, U, U, U)
dispatch = ui("DispatchMessageW", L, c.POINTER(w.MSG))
update = ui("UpdateWindow", B, P)
pixel = _bind(g, "GetPixel", U, P, I, I)
brush = _bind(g, "CreateSolidBrush", P, U)
getmodule = _bind(k, "GetModuleHandleW", P, w.LPCWSTR)
getkey = ui("GetAsyncKeyState", c.c_short, I)
openproc = _bind(k, "OpenProcess", P, U, B, U)
query = _bind(k, "QueryFullProcessImageNameW", B, P, U, w.LPWSTR, c.POINTER(U))
close = _bind(k, "CloseHandle", B, P)
find = ui("FindWindowW", P, w.LPCWSTR, w.LPCWSTR)
visible = ui("IsWindowVisible", B, P)


def identify(h):
    name = c.create_unicode_buffer(256)
    getclass(h, name, 256)
    pid = U()
    getpid(h, c.byref(pid))
    f = c.create_unicode_buffer(1024)
    ph = openproc(0x1000, False, pid.value)
    if ph:
        query(ph, 0, f, c.byref(U(1024)))
        close(ph)
    return pathlib.Path(f.value).name.lower(), name.value


def pump():
    msg = w.MSG()
    while peek(c.byref(msg), None, 0, 0, 1):
        dispatch(c.byref(msg))


def wait(sec):
    until = now() + sec
    while now() < until:
        pump()
        time.sleep(0.001)


def colour(dc, pt):
    v = pixel(dc, *pt)
    return (v & 255, (v >> 8) & 255, (v >> 16) & 255)


def same(a, b):
    return all(abs(x - y) <= 4 for x, y in zip(a, b))


RGB = (102, 173, 212)
apps = {
    "rust": ("quicksnip.exe",),
    "windows": ("snippingtool.exe", "screenclippinghost.exe", "screensketch.exe"),
}


# Only workflow.py opts in. Every sample uses a new colour to expose stale pixels.
_pattern_surfaces = {}
_pattern_frame = 0
_pattern_message = 0x8000 + 37
_stock = _bind(g, "GetStockObject", P, I)
_paint_colour = _bind(g, "SetDCBrushColor", U, P, U)
_fill = ui("FillRect", I, P, c.POINTER(w.RECT), P)
_flush = _bind(g, "GdiFlush", B)


def _paint_bands(hwnd, dc, frame):
    left, top, width, height = _pattern_surfaces[hwnd]
    stock = _stock(18)  # DC_BRUSH
    tag = (left * 3 + top * 7 + width // 16) % 127

    def fill(x, y, right, bottom):
        rect = w.RECT(x, y, min(width, right), min(height, bottom))
        if not _fill(dc, c.byref(rect), stock):
            raise OSError("Test pattern paint failed")

    # COLORREF stores red in the low byte. Horizontal bands go on top.
    _paint_colour(dc, 0xB00011 + (tag << 8) + (frame << 16))
    for x in range(31, width, 173):
        fill(x, 0, x + 11, height)
    _paint_colour(dc, 0x0010ED + (tag << 16) + (frame << 8))
    for y in range(37, height, 113):
        fill(0, y, width, y + 17)
    # Keep the guard's centre samples blue even on a changed desktop layout.
    _paint_colour(dc, 0xD4AD66)
    for cx, cy in [(1020, 890), (-20, 650), (-1450, 600), (4500, 650)]:
        x, y = cx - left, cy - top
        if 0 <= x < width and 0 <= y < height:
            fill(x - 2, y - 2, x + 3, y + 3)


@PROC
def proc(h, m, a, b):
    global _pattern_frame
    if h in _pattern_surfaces:
        if m == _pattern_message and 0 < a < 32:
            _pattern_frame = a
            try:
                for hwnd in _pattern_surfaces:
                    dc = getdc(hwnd)
                    if not dc:
                        return 0
                    try:
                        _paint_bands(hwnd, dc, a)
                        if not _flush():
                            return 0
                    finally:
                        releasedc(hwnd, dc)
                return a
            except OSError:
                return 0
        if m == 0x14 and _pattern_frame:  # WM_ERASEBKGND
            default(h, m, a, b)
            _paint_bands(h, a, _pattern_frame)
            return 1
    return default(h, m, a, b)


def setup(*, pattern=False):
    cls = Class()
    cls.proc = proc
    cls.inst = getmodule(None)
    cls.brush = brush(RGB[0] + (RGB[1] << 8) + (RGB[2] << 16))
    cls.name = "QuickSnip.TestPattern"
    if not register(c.byref(cls)):
        raise c.WinError(c.get_last_error())
    surfaces = []
    callback = c.WINFUNCTYPE(B, P, P, c.POINTER(w.RECT), L)

    @callback
    def make(handle, dc, r, data):
        a = r.contents
        rect = a.left, a.top, a.right - a.left, a.bottom - a.top
        h = window(
            0x88,
            cls.name,
            "QuickSnip benchmark",
            0x90000000,
            *rect,
            None,
            None,
            cls.inst,
            None,
        )
        if not h:
            return 0
        surfaces.append(h)
        if pattern:
            _pattern_surfaces[h] = rect
        update(h)
        return 1

    if not u.EnumDisplayMonitors(None, None, make, 0):
        raise RuntimeError("Could not cover displays")
    wait(0.45)
    return surfaces


def measure_drag(target, pt, timeout):
    """Wait for a physical drag. Never synthesise input or read image bytes."""
    deadline = now() + timeout
    before = _seq()
    down = False
    while now() < deadline:
        pump()
        if getkey(1) < 0:
            down = True
        elif down:
            released = now()
            break
        elif wndat(w.POINT(*pt)) != target:
            return None
        time.sleep(0.001)
    else:
        return None
    while now() - released < 5:
        pump()
        if _seq() != before and _open(None):
            try:
                if _has(8) and _get(8):
                    return round((now() - released) * 1000, 2)
            finally:
                _close()
        time.sleep(0.001)
    return None


def sample(engine, h, opts):
    import os

    pt = tuple(opts.point)
    dc = getdc(None)
    try:
        if wndat(w.POINT(*pt)) not in h or not same(colour(dc, pt), RGB):
            raise RuntimeError("Test pattern obscured")
        ctrl = find("QuickSnip.Controller.1", None)
        if engine == "windows" and opts.target_package:
            # Select Microsoft's package without changing the default handler.
            from winrt.windows.foundation import Uri
            from winrt.windows.system import Launcher, LauncherOptions

            uri = Uri("ms-screenclip:")
            target = LauncherOptions()
            target.target_application_package_family_name = (
                "Microsoft.ScreenSketch_8wekyb3d8bbwe"
            )
        start = now()
        if engine == "rust" and opts.warm:
            if not ctrl:
                raise RuntimeError("QuickSnip is not running")
            request(
                ctrl,
                0x800C if opts.guided else (0x8004 if opts.freeze else 0x8001),
                0,
                0,
            )
        elif engine == "rust":
            os.startfile(str(opts.exe.resolve()), "open", "--instant")
        elif opts.target_package:
            _activation = Launcher.launch_uri_async(uri, target)
        else:
            os.startfile("ms-screenclip:")
        deadline = start + opts.launch_timeout
        while now() < deadline:
            pump()
            cur = wndat(w.POINT(*pt))
            if cur and cur not in h:
                hit = now()
                ident = identify(cur)
                if ident[0] in apps[engine]:
                    break
            time.sleep(0.001)
        else:
            raise RuntimeError(
                f"No selection window detected. Current foreground {identify(fg())[0]}"
            )
        result = {"engine": engine, "window_ms": round((hit - start) * 1000, 2)}
        while now() < deadline:
            pump()
            rgb = colour(dc, pt)
            if 30 < max(rgb) < max(RGB) - 12:
                result.update(dim_ms=round((now() - start) * 1000, 2), observed_rgb=rgb)
                break
            time.sleep(0.001)
        print("Ready", ident, json.dumps(result), flush=True)
        if opts.drag:
            latency = measure_drag(cur, pt, opts.timeout)
            if latency is not None:
                result["clipboard_ms"] = latency
                print("Clipboard available after", latency, "ms", flush=True)
        wait(0.15)
        if opts.measure_only:
            pid = U()
            getpid(cur, c.byref(pid))
            print("Observed overlay PID", pid.value, flush=True)
            return result
        if engine == "rust" and opts.probe and not opts.drag:
            bar = find("QuickSnip.Toolbar.1", None)
            if bool(bar and visible(bar)) != (opts.guided or opts.freeze):
                request(find("QuickSnip.Controller.1", None), 0x8002, 0, 0)
                raise RuntimeError("Unexpected toolbar visibility")
        if engine == "rust" and opts.probe and wndat(w.POINT(*pt)) == cur:
            request(find("QuickSnip.Controller.1", None), 0x8002, 0, 0)
        deadline = now() + opts.timeout
        while now() < deadline and wndat(w.POINT(*pt)) == cur:
            pump()
            time.sleep(0.005)
        if wndat(w.POINT(*pt)) == cur:
            raise RuntimeError("Selection still active. Press Escape to cancel.")
        wait(0.35)
        if engine == "rust" and opts.probe:
            bar = find("QuickSnip.Toolbar.1", None)
            if bar and visible(bar):
                raise RuntimeError("The capture toolbar did not close")
        return result
    finally:
        releasedc(None, dc)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", choices=["rust", "windows", "both"], default="both")
    parser.add_argument("--rounds", type=int, default=1)
    parser.add_argument(
        "--drag",
        action="store_true",
        help="Drag on the test canvas. The captured image replaces clipboard contents and Windows may save a screenshot.",
    )
    parser.add_argument("--measure-only", action="store_true")
    parser.add_argument(
        "--probe", action="store_true", help="Toggle QuickSnip off after measuring."
    )
    parser.add_argument("--warm", action="store_true")
    parser.add_argument("--launch-timeout", type=int, default=6)
    parser.add_argument(
        "--target-package",
        action="store_true",
        help="Send ms-screenclip: directly to Microsoft's package via PyWinRT.",
    )
    parser.add_argument("--freeze", action="store_true")
    parser.add_argument(
        "--guided", action="store_true", help="Use New snip with its toolbar."
    )
    parser.add_argument("--output", type=pathlib.Path)
    parser.add_argument("--point", nargs=2, type=int, default=[620, 640])
    parser.add_argument("--timeout", type=int, default=20)
    parser.add_argument(
        "--exe",
        type=pathlib.Path,
        default=pathlib.Path(__file__).resolve().parents[1]
        / "target/release/quicksnip.exe",
    )
    opts = parser.parse_args()
    engines = ["rust", "windows"] if opts.engine == "both" else [opts.engine]
    if opts.rounds < 1:
        parser.error("Select a positive number of rounds")
    if opts.measure_only and (opts.rounds != 1 or len(engines) != 1):
        parser.error("Use --measure-only for a single trial with one engine")
    if opts.guided and (not opts.warm or opts.freeze):
        parser.error("--guided requires --warm without --freeze")
    if opts.freeze and not opts.warm:
        parser.error("--freeze requires --warm")
    if opts.warm and "rust" in engines and not find("QuickSnip.Controller.1", None):
        raise RuntimeError("Launch QuickSnip with --tray before measuring")
    h = setup()
    rows = []
    try:
        for i in range(opts.rounds):
            for engine in engines if i % 2 == 0 else engines[::-1]:
                rows.append(sample(engine, h, opts))
    finally:
        for surface in h:
            destroy(surface)
    if opts.output:
        opts.output.write_text(json.dumps(rows, indent=2) + "\n")
    for engine in engines:
        group = [r for r in rows if r["engine"] == engine]
        print(
            engine,
            {
                field: round(
                    statistics.median(row[field] for row in group if field in row), 2
                )
                for field in group[0]
                if field.endswith("_ms")
            },
        )


if __name__ == "__main__":
    main()
