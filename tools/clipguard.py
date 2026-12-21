"""Keep a restorable clipboard snapshot in memory during the Windows benchmark.

Use a real, live benchmark HWND. Call save once, assert_current before each
capture, poll read_test for the new bitmap, then restore in a finally block.
No clipboard content is written to files or included in exception messages.
"""

import ctypes as c
import struct
import time
from contextlib import contextmanager
from ctypes import wintypes as w


def _bind(dll, name, result, *args):
    fn = getattr(dll, name)
    fn.argtypes = args
    fn.restype = result
    return fn


_user = c.WinDLL("user32", use_last_error=True)
_kernel = c.WinDLL("kernel32", use_last_error=True)
_valid = _bind(_user, "IsWindow", w.BOOL, w.HWND)
_open = _bind(_user, "OpenClipboard", w.BOOL, w.HWND)
_close = _bind(_user, "CloseClipboard", w.BOOL)
_empty = _bind(_user, "EmptyClipboard", w.BOOL)
_seq = _bind(_user, "GetClipboardSequenceNumber", w.DWORD)
_enum = _bind(_user, "EnumClipboardFormats", w.UINT, w.UINT)
_name = _bind(_user, "GetClipboardFormatNameW", c.c_int, w.UINT, w.LPWSTR, c.c_int)
_has = _bind(_user, "IsClipboardFormatAvailable", w.BOOL, w.UINT)
_get = _bind(_user, "GetClipboardData", w.HANDLE, w.UINT)
_set = _bind(_user, "SetClipboardData", w.HANDLE, w.UINT, w.HANDLE)
_alloc = _bind(_kernel, "GlobalAlloc", w.HGLOBAL, w.UINT, c.c_size_t)
_free = _bind(_kernel, "GlobalFree", w.HGLOBAL, w.HGLOBAL)
_size = _bind(_kernel, "GlobalSize", c.c_size_t, w.HGLOBAL)
_lock = _bind(_kernel, "GlobalLock", c.c_void_p, w.HGLOBAL)
_unlock = _bind(_kernel, "GlobalUnlock", w.BOOL, w.HGLOBAL)

_BITMAP, _DIB, _V5 = 2, 8, 17
_TEXT = {1, 7, 13, 16}  # ANSI, OEM, Unicode, locale
_PORTABLE = {
    "PNG",
    "image/png",
    "JFIF",
    "image/jpeg",
    "HTML Format",
    "Rich Text Format",
    "CanUploadToCloudClipboard",
    "CanIncludeInClipboardHistory",
    "ExcludeClipboardContentFromMonitorProcessing",
}
_OLE = {"DataObject", "Ole Private Data"}


@contextmanager
def _opened(hwnd):
    deadline = time.monotonic() + 2
    while not _open(hwnd):
        if time.monotonic() >= deadline:
            raise RuntimeError("Clipboard stayed busy")
        time.sleep(0.01)
    try:
        yield
    finally:
        if not _close():
            raise c.WinError(c.get_last_error())


def _formats():
    result = []
    fmt = 0
    while True:
        c.set_last_error(0)
        fmt = _enum(fmt)
        if not fmt:
            if error := c.get_last_error():
                raise c.WinError(error)
            return result
        if fmt >= 0xC000:
            buf = c.create_unicode_buffer(256)
            if not _name(fmt, buf, len(buf)):
                raise RuntimeError("Cannot identify a clipboard format")
            if buf.value in _OLE:  # Object pointers belong to the original process.
                continue
            if buf.value not in _PORTABLE:
                raise RuntimeError(f"Cannot safely preserve clipboard format {fmt}")
        elif fmt not in _TEXT and fmt not in (_DIB, _V5, _BITMAP):
            raise RuntimeError(f"Cannot safely preserve clipboard format {fmt}")
        result.append(fmt)


def _bytes(fmt):
    handle = _get(fmt)
    length = _size(handle) if handle else 0
    ptr = _lock(handle) if length else None
    if not ptr:
        raise RuntimeError(f"Cannot preserve clipboard format {fmt}")
    try:
        return c.string_at(ptr, length)
    finally:
        _unlock(handle)


def _allocate(data):
    handle = _alloc(0x42, len(data))  # GMEM_MOVEABLE | GMEM_ZEROINIT
    ptr = _lock(handle) if handle else None
    if not ptr:
        if handle:
            _free(handle)
        raise MemoryError("Unable to prepare clipboard restoration")
    c.memmove(ptr, data, len(data))
    _unlock(handle)
    return handle


def _match(ptr, size, width, height, rgb):
    """Inspect just the header and centre pixel of a packed Windows DIB."""
    if size < 40:
        return None
    header = c.string_at(ptr, min(size, 124))
    n, x, y, planes, bpp, mode = struct.unpack_from("<IiiHHI", header)
    h = abs(y)
    if n not in (40, 52, 56, 108, 124) or n > size or planes != 1:
        return None
    if x <= 0 or not h or abs(x - width) > 2 or abs(h - height) > 2:
        return None
    if bpp not in (24, 32) or mode not in (0, 3, 6):
        return None
    offset = n + 4 * struct.unpack_from("<I", header, 32)[0]
    if mode in (3, 6):
        if size < 52 or struct.unpack_from("<III", header, 40) != (
            0xFF0000,
            0xFF00,
            0xFF,
        ):
            return None
        if n == 40:
            offset += 12 if mode == 3 else 16
    if n == 124:
        profile, length = struct.unpack_from("<II", header, 112)
        if profile == offset:
            offset += (length + 3) & ~3
    stride = ((x * bpp + 31) // 32) * 4
    if offset + h * stride > size:
        return None
    row = h // 2 if y < 0 else h - 1 - h // 2
    pixel = ptr + offset + row * stride + (x // 2) * (bpp // 8)
    b, g, r = c.string_at(pixel, 3)
    if all(abs(a - b) <= 3 for a, b in zip((r, g, b), rgb, strict=True)):
        return x, h
    return None


class ClipboardGuard:
    def __init__(self, hwnd: int):
        self.hwnd = hwnd
        self._original = {}
        self._bitmap = False
        self.sequence = None
        self._owned = False

    def save(self) -> None:
        if self.sequence is not None or not self.hwnd or not _valid(self.hwnd):
            raise RuntimeError("A single snapshot needs a live benchmark window")
        with _opened(self.hwnd):
            formats = _formats()
            self._bitmap = _BITMAP in formats
            # Windows synthesises the device dependent bitmap from the DIB.
            if self._bitmap and not {_DIB, _V5}.intersection(formats):
                formats.append(_DIB)
            if not formats and _enum(0):
                raise RuntimeError("Cannot restore an OLE object without portable data")
            self._original = {f: _bytes(f) for f in formats if f != _BITMAP}
            self.sequence = _seq()

    def assert_current(self) -> None:
        if self.sequence is None or _seq() != self.sequence:
            raise RuntimeError("Clipboard changed independently. Leaving it untouched.")

    def read_test(
        self, expected_width: int, expected_height: int, rgb: tuple[int, int, int]
    ) -> tuple[int, int] | None:
        if self.sequence is None:
            raise RuntimeError("Call save before capture")
        if _seq() == self.sequence or not _open(self.hwnd):
            return None
        try:
            for fmt in (_DIB, _V5):
                handle = _get(fmt) if _has(fmt) else None
                ptr = _lock(handle) if handle else None
                if not ptr:
                    continue
                try:
                    result = _match(
                        ptr, _size(handle), expected_width, expected_height, rgb
                    )
                finally:
                    _unlock(handle)
                if result:
                    self.sequence = _seq()
                    self._owned = True
                    return result
            return None
        finally:
            _close()

    def restore(self) -> None:
        if self.sequence is None:
            return
        self.assert_current()
        if not self._owned:
            return
        if not _valid(self.hwnd):
            raise RuntimeError("Benchmark window closed before clipboard restoration")
        # Make all allocations first. A failed allocation must leave the clipboard intact.
        prepared = {}
        try:
            for fmt, data in self._original.items():
                prepared[fmt] = _allocate(data)
            with _opened(self.hwnd):
                self.assert_current()
                if not _empty():
                    raise c.WinError(c.get_last_error())
                for fmt, handle in prepared.items():
                    if not _set(fmt, handle):
                        raise RuntimeError(f"Cannot restore clipboard format {fmt}")
                    prepared[fmt] = None  # Ownership moved to Windows.
                self.sequence = _seq()
        finally:
            for handle in prepared.values():
                if handle:
                    _free(handle)
        with _opened(self.hwnd):
            # CloseClipboard may increment the sequence when Windows adds
            # synthetic formats. Verify the bytes without writing anything.
            if self._bitmap and not _has(_BITMAP):
                raise RuntimeError("Missing synthesised clipboard bitmap")
            if not self._original and _enum(0):
                raise RuntimeError("Clipboard should have been empty")
            for fmt, original in self._original.items():
                if _bytes(fmt) != original:
                    raise RuntimeError(
                        f"Clipboard verification failed for format {fmt}"
                    )
            self._owned = False
            self._original.clear()
            self.sequence = None
