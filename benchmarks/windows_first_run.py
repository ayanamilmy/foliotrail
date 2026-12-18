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

import json
import psutil

ui.SendMessageTimeoutW.argtypes = [w.HWND,w.UINT,w.WPARAM,w.LPARAM,w.UINT,w.UINT,c.POINTER(c.c_size_t)]

def launch(root, attempt):
    left = root / "临时 用户"
    left.mkdir(exist_ok=True)
    env = {k:v for k,v in os.environ.items() if not k.startswith("FOLIOTRAIL_")}
    env.update(USERPROFILE=str(left), HOME=str(left))
    for key in ["APPDATA","LOCALAPPDATA","TEMP","TMP"]:
        (root/key).mkdir(exist_ok=True)
        env[key]=str(root/key)
    if not attempt:
        (left / "报告.txt").write_bytes(b"unchanged")
    exe = Path(sys.argv[1]).resolve()
    start = time.perf_counter()
    proc = subprocess.Popen([exe], cwd=exe.parent, env=env)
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
        for _ in range(1500):
            ui.EnumWindows(collect, 0)
            if windows and ui.SendMessageTimeoutW(windows[0],0,0,0,2,100,c.byref(c.c_size_t())):
                break
            windows.clear()
            time.sleep(.01)
        assert windows, "No visible application window"
        ready = time.perf_counter()-start
        title = c.create_unicode_buffer(256)
        ui.GetWindowTextW(w.HWND(windows[0]),title,256)
        assert "FolioTrail" in title.value, title.value
        p = psutil.Process(proc.pid)
        time.sleep(1)
        cpu = p.cpu_percent(interval=2)
        print(json.dumps(dict(reopen=bool(attempt), visible_responsive_ms=round(ready*1000,2),
              idle_cpu_one_core=cpu, rss=p.memory_info().rss, title=title.value)),flush=True)
        stem="again" if attempt else "new"

        for key in [0x74, 0x23, 0x71]: # F5, End, F2
            post(0x100, key)
            time.sleep(.2)
        for char in stem:
            post(0x102, ord(char))
        post(0x100, 13)
        time.sleep(.7)
        assert len(list(left.glob("*.txt"))) == 1
        assert (left / (stem+".txt")).read_bytes() == b"unchanged"

    finally:
        if windows and owned(windows[0]):
            post(0x10, 0)
        try:
            assert proc.wait(timeout=4) == 0
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise

with tempfile.TemporaryDirectory() as base:
    for attempt in range(2):
        launch(Path(base), attempt)

