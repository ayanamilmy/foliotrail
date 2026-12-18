"""Drive the real Win32 File History window through a single-file recovery in isolation."""

import ctypes as c
from ctypes import wintypes as w
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from PIL import ImageGrab

ui = c.WinDLL("user32", use_last_error=True)
callback = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
ui.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
ui.IsWindowVisible.argtypes = [w.HWND]
ui.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
ui.GetClientRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
ui.GetWindowRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
ui.SetForegroundWindow.argtypes = [w.HWND]
WM_LBUTTONDOWN = 0x0201
WM_LBUTTONUP = 0x0202


def main():
    exe = Path(sys.argv[1]).resolve()
    out_dir = Path(sys.argv[2]).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as base_text:
        base = Path(base_text)
        root = base / "Photos"
        right = base / "Other"
        local = base / "localappdata"
        profile = base / "profile"
        root.mkdir()
        right.mkdir()
        local.mkdir()
        profile.mkdir()
        (root / "report.txt").write_bytes(b"BEFORE")
        (root / "keep.txt").write_bytes(b"keep")
        (root / "old_only.txt").write_bytes(b"old only")
        env = dict(os.environ, FOLIOTRAIL_PROFILE=str(profile), LOCALAPPDATA=str(local))
        proc = subprocess.Popen(
            [str(exe), "--smoke-exit-ms", "40000", str(root), str(right)],
            env=env,
        )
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

        try:
            for _ in range(160):
                windows.clear()
                ui.EnumWindows(collect, 0)
                if windows:
                    break
                time.sleep(0.05)
            assert windows, "no visible FolioTrail window"
            hwnd = windows[0]
            ui.SetForegroundWindow(hwnd)
            time.sleep(0.9)
            rect = w.RECT()
            ui.GetClientRect(hwnd, c.byref(rect))
            cw = rect.right - rect.left
            ch = rect.bottom - rect.top
            print("client", cw, ch)

            def click(x, y):
                lp = (int(y) << 16) | (int(x) & 0xFFFF)
                assert ui.PostMessageW(hwnd, WM_LBUTTONDOWN, 1, lp)
                time.sleep(0.06)
                assert ui.PostMessageW(hwnd, WM_LBUTTONUP, 0, lp)
                time.sleep(0.25)

            def shot(name):
                wr = w.RECT()
                ui.GetWindowRect(hwnd, c.byref(wr))
                img = ImageGrab.grab(bbox=(wr.left, wr.top, wr.right, wr.bottom), all_screens=True)
                img.save(out_dir / name)
                print("saved", name, img.size)

            # Initial state, then an external edit and a reopen to save the second state.
            click(cw - 182, 60)
            time.sleep(1.5)
            (root / "report.txt").write_bytes(b"AFTER!")
            (root / "brand_new.txt").write_bytes(b"new")
            (root / "old_only.txt").unlink()
            time.sleep(0.4)
            click(cw - 182, 60)
            time.sleep(0.3)
            click(cw - 182, 60)
            time.sleep(1.4)

            # Select the old node and preview only (read-only).
            click(200, 374)
            time.sleep(1.0)
            shot("live_sf_01_preview_old.png")
            assert (root / "report.txt").read_bytes() == b"AFTER!"

            # Pin the previewed point from the preview header. It must not change the selection,
            # the sheet layout for the following file-row click, or any watched file.
            click(884, 280)
            time.sleep(0.9)
            shot("live_sf_01b_pin_toggled.png")
            assert (root / "report.txt").read_bytes() == b"AFTER!"
            assert (root / "brand_new.txt").exists()

            # Single-click report.txt in the preview file list -> selected-file impact dialog.
            # The file list starts at the right panel; report.txt is the third file row.
            click(700, 445)
            time.sleep(1.0)
            shot("live_sf_02_selected_plan.png")
            assert (root / "report.txt").read_bytes() == b"AFTER!", "preview/plan changed disk"
            assert (root / "brand_new.txt").exists()

            # Confirm the modal. Only report.txt may be recovered; the new file and the
            # current version of every other file must stay exactly as they are.
            click(cw / 2 + 110, ch - 110)
            time.sleep(2.0)
            shot("live_sf_03_after_single_restore.png")
            print("after selective", (root / "report.txt").read_bytes(), sorted(p.name for p in root.iterdir()))
            assert (root / "report.txt").read_bytes() == b"BEFORE"
            assert (root / "brand_new.txt").read_bytes() == b"new"
            assert not (root / "old_only.txt").exists(), "unselected old-only file must not return"
            assert (root / "keep.txt").read_bytes() == b"keep"
        finally:
            if windows and owned(windows[0]):
                try:
                    ui.PostMessageW(windows[0], 0x0010, 0, 0)
                except Exception:
                    pass
            try:
                code = proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                code = proc.wait(timeout=5)
            print("exit", code)
            assert code == 0, code


if __name__ == "__main__":
    main()
