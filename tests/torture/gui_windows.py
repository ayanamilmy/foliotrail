"""Exercise the built Windows message loop on an isolated directory without global input."""
import ctypes as c
from ctypes import wintypes as w
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

ui = c.WinDLL("user32", use_last_error=True)
callback = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
ui.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
ui.IsWindowVisible.argtypes = [w.HWND]
ui.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]

with tempfile.TemporaryDirectory() as base:
    root = Path(base)
    left, right = root / "A", root / "B"
    left.mkdir()
    right.mkdir()
    (left / "original.txt").write_bytes(b"unchanged")
    env = dict(os.environ, FOLIOTRAIL_PROFILE=str(root / "profile"), USERPROFILE=base)
    proc = subprocess.Popen([sys.argv[1], "--smoke-exit-ms", "9000", left, right], env=env)
    windows = []

    def owned(hwnd):
        pid = w.DWORD()
        ui.GetWindowThreadProcessId(hwnd, c.byref(pid))
        return pid.value == proc.pid and ui.IsWindowVisible(hwnd)

    @callback
    def collect(hwnd, _):
        if owned(hwnd):
            windows.append(hwnd)
        return True

    def post(message, value):
        assert owned(windows[0]) and ui.PostMessageW(windows[0], message, value, 1)
        time.sleep(.08)

    try:
        for _ in range(100):
            ui.EnumWindows(collect, 0)
            if windows:
                break
            time.sleep(.05)
        assert windows, "No visible application window"
        time.sleep(.8)
        for key in [0x74, 0x24, 0x71]: # F5, Home, F2
            post(0x100, key)
            time.sleep(.2)
        for char in "new":
            post(0x102, ord(char))
        post(0x100, 13)
        time.sleep(.7)
        assert [p.name for p in left.iterdir()] == ["new.txt"], list(left.iterdir())
        assert (left / "new.txt").read_bytes() == b"unchanged"
        assert not list(right.iterdir())
    finally:
        if windows and owned(windows[0]):
            post(0x10, 0)
        assert proc.wait(timeout=12) == 0
