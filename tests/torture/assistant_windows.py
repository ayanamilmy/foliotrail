"""Verify the assistant presents a frame in its own top-level window, without global input."""
import ctypes as c
from ctypes import wintypes as w
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

ui = c.WinDLL("user32", use_last_error=True)
enum_proc = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
ui.EnumWindows.argtypes = [enum_proc, w.LPARAM]
ui.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
ui.IsWindowVisible.argtypes = [w.HWND]
ui.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, c.c_int]

with tempfile.TemporaryDirectory() as base:
    root = Path(base)
    sample = root / "demo"
    sample.mkdir()
    data = sample / "中文 01.txt"
    data.write_text("unchanged", encoding="utf-8")
    env = dict(os.environ, FOLIOTRAIL_PROFILE=str(root / "profile"),
               FOLIOTRAIL_SMOKE_ASSISTANT="1", USERPROFILE=base)
    proc = subprocess.Popen([sys.argv[1], "--smoke-exit-ms", "5000", sample, sample], env=env)
    visible = {}

    @enum_proc
    def collect(hwnd, _):
        pid = w.DWORD()
        ui.GetWindowThreadProcessId(hwnd, c.byref(pid))
        if pid.value == proc.pid and ui.IsWindowVisible(hwnd):
            name = c.create_unicode_buffer(128)
            if ui.GetClassNameW(hwnd, name, len(name)):
                visible[name.value] = hwnd
        return True

    try:
        deadline = time.monotonic() + 30
        while proc.poll() is None and time.monotonic() < deadline:
            visible.clear()
            ui.EnumWindows(collect, 0)
            if {"FolioTrailMainWindowV2", "FolioTrailDialogAssistantWindow"} <= visible.keys():
                break
            time.sleep(.1)
        assert visible.get("FolioTrailMainWindowV2"), visible
        assert visible.get("FolioTrailDialogAssistantWindow"), visible
        assert visible["FolioTrailMainWindowV2"] != visible["FolioTrailDialogAssistantWindow"]
        assert proc.wait(timeout=15) == 0
        assert data.read_bytes() == b"unchanged"
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
