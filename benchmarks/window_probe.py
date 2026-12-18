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


# Run on a disposable account. No user input or system association is required.
def measure(exe, fixture, profile):
    env = dict(os.environ)
    for k in list(env):
        if k.startswith("FOLIOTRAIL_"):
            del env[k]
    for key in ["APPDATA","LOCALAPPDATA","TEMP","TMP","USERPROFILE","HOME"]:
        (profile/key).mkdir(parents=True,exist_ok=True)
        env[key]=str(profile/key)
    for name in ["Desktop","Documents","Downloads","Pictures","Videos","Music"]:
        (profile/"USERPROFILE"/name).mkdir(exist_ok=True)
    windows=[]
    family={}
    @callback
    def collect(hwnd,_):
        pid=w.DWORD()
        ui.GetWindowThreadProcessId(hwnd,c.byref(pid))
        if pid.value in family and ui.IsWindowVisible(hwnd):
            rect=w.RECT()
            ui.GetWindowRect(w.HWND(hwnd),c.byref(rect))
            if rect.right-rect.left>=450 and rect.bottom-rect.top>=300:
                windows.append((pid.value,hwnd))
        return True
    def track():
        if exe.name.lower()!="rustyfiles.exe":
            return
        target=exe.parent/"current"/"rustyfiles.exe"
        for item in psutil.process_iter(["name"]):
            if item.info["name"]!="rustyfiles.exe":
                continue
            try:
                if Path(item.exe())==target and item.create_time()>=wall-.1:
                    family[item.pid]=item
            except psutil.Error:
                continue
    wall=time.time()
    start=time.perf_counter()
    proc=psutil.Popen([exe,fixture],cwd=fixture,env=env)
    family[proc.pid]=proc
    try:
        while time.perf_counter()-start<15:
            track()
            for item in list(family.values()):
                try:
                    for child in item.children(recursive=True):
                        family[child.pid]=child
                except psutil.Error:
                    continue
            windows.clear()
            ui.EnumWindows(collect,0)
            if windows:
                pid,hwnd=windows[0]
                if ui.SendMessageTimeoutW(hwnd,0,0,0,2,100,c.byref(c.c_size_t())):
                    ready=time.perf_counter()-start
                    p=family[pid]
                    time.sleep(1)
                    cpu=p.cpu_percent(interval=2)
                    time.sleep(2)
                    idle=p.cpu_percent(interval=2)
                    print(json.dumps(dict(exe=exe.name, process=p.name(), visible_ms=round(ready*1000,2),
                       rss=p.memory_info().rss, early_cpu_one_core=cpu,idle_cpu_one_core=idle,fixture_count=count)),flush=True)
                    return
            time.sleep(.01)
        print(json.dumps(dict(exe=exe.name, timeout=True,exitcode=proc.poll())),flush=True)
    finally:
        track()
        windows.clear()
        ui.EnumWindows(collect,0)
        for pid,hwnd in windows:
            if family[pid].is_running():
                ui.PostMessageW(hwnd,0x10,0,0)
        _,alive=psutil.wait_procs(list(family.values()),timeout=4)
        for p in alive:
            if p.is_running():
                p.terminate()
        psutil.wait_procs(alive,timeout=5)
        time.sleep(.75)

with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
    root=Path(tmp)
    data=root/"fixture"
    data.mkdir()
    count=int(os.environ.get("FT_PROBE_COUNT","1"))
    if count not in (1,100000):
        raise ValueError("Use 1 or 100000 only")
    for n in range(count):
        (data/f"asset_{n:06}.txt").write_bytes(str(n).encode())
    for i,name in enumerate(sys.argv[1:]):
        try:
            measure(Path(name).resolve(),data,root/str(i))
        except (psutil.Error, OSError) as error:
            print(json.dumps(dict(exe=Path(name).name,error=type(error).__name__)),flush=True)
