"""Drive the real Win32 message loop through the File History flow in an isolated folder."""
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

from PIL import ImageGrab

ui = c.WinDLL("user32", use_last_error=True)
gdi = c.WinDLL("user32", use_last_error=True)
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
    with tempfile.TemporaryDirectory() as base:
        base = Path(base)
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
            [str(exe), "--smoke-exit-ms", "30000", str(root), str(right)],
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
            for _ in range(120):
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

            # First launch creates the initial snapshot.
            click(cw - 182, 60)
            time.sleep(1.5)
            shot("live_01_history_open.png")

            # Change the folder outside the app, close/reopen the sheet to capture a second
            # saved state, then select the initial node and preview it.
            (root / "report.txt").write_bytes(b"AFTER!")
            (root / "brand_new.txt").write_bytes(b"new")
            (root / "old_only.txt").unlink()
            time.sleep(0.4)
            click(cw - 182, 60)  # close
            time.sleep(0.3)
            click(cw - 182, 60)  # reopen -> sync
            time.sleep(1.4)
            shot("live_02_history_synced.png")

            # Click the oldest node (last timeline row) to preview it only.
            click(200, 374)
            time.sleep(1.0)
            shot("live_03_history_preview_old.png")
            assert (root / "report.txt").read_bytes() == b"AFTER!"
            assert (root / "brand_new.txt").exists()

            # Click the primary restore button at the preview's right.
            click(cw - 100, 280)
            time.sleep(1.0)
            shot("live_04_restore_plan.png")
            assert (root / "report.txt").read_bytes() == b"AFTER!"

            # Confirm in the impact dialog (card is centered, buttons bottom-right).
            click(cw / 2 + 110, ch - 110)
            time.sleep(2.0)
            shot("live_05_after_restore.png")
            print("report", (root / "report.txt").read_bytes())
            print("files", sorted(p.name for p in root.iterdir()))
            assert (root / "report.txt").read_bytes() == b"BEFORE", (root / "report.txt").read_bytes()
            assert (root / "old_only.txt").exists()
            assert not (root / "brand_new.txt").exists()
            # History store is isolated under LOCALAPPDATA and has content objects.
            hist_files = list((local / "FolioTrail" / "history").rglob("*"))
            print("history files", len(hist_files))
            assert any(p.is_file() for p in hist_files)

            # Undo the restore from the current restore marker's "Undo this restore" button.
            # It should be visible in preview; click approximate button position then confirm.
            click(780, 280)
            time.sleep(1.0)
            shot("live_06_undo_plan.png")
            click(cw / 2 + 110, ch - 110)
            time.sleep(2.0)
            shot("live_07_after_undo.png")
            print("after undo", (root / "report.txt").read_bytes(), sorted(p.name for p in root.iterdir()))
            assert (root / "report.txt").read_bytes() == b"AFTER!"
            assert (root / "brand_new.txt").exists()
            assert not (root / "old_only.txt").exists()

            # Manual restore point button in the sheet header.
            click(cw - 106, 165)
            time.sleep(1.2)
            shot("live_08_created_point.png")

            # Cleanup previews its impact before any work. With no abandoned branch this is
            # a clearly marked no-op dialog that can only be dismissed.
            click(cw - 240, 165)
            time.sleep(0.9)
            shot("live_09_gc_plan.png")
            click(cw / 2 + 190, 590)
            time.sleep(0.5)
            shot("live_10_gc_dismissed.png")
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
