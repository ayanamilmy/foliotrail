"""Isolated real-window check for explicit Git staging/unstaging UI.

The system git CLI is used only to create/compare the temporary fixture, never by the app.
"""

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
ui.SetWindowPos.argtypes = [w.HWND, c.c_void_p, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT]
ui.ShowWindow.argtypes = [w.HWND, c.c_int]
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
        home = base / "home"
        for directory in (root, right, local, profile, home):
            directory.mkdir()
        git_env = dict(
            os.environ,
            GIT_CONFIG_NOSYSTEM="1",
            GIT_CONFIG_GLOBAL=str(home / "gitconfig"),
            HOME=str(home),
            GIT_AUTHOR_NAME="Folio Test",
            GIT_AUTHOR_EMAIL="folio@example.invalid",
            GIT_COMMITTER_NAME="Folio Test",
            GIT_COMMITTER_EMAIL="folio@example.invalid",
        )

        def git(*args):
            done = subprocess.run(
                ["git", *args],
                cwd=root,
                env=git_env,
                capture_output=True,
                check=True,
                timeout=30,
            )
            return done.stdout.decode("utf-8", errors="replace").strip()

        git("init", "-q", "-b", "main", ".")
        git("config", "core.autocrlf", "false")
        (root / "a.txt").write_text("one", encoding="utf-8")
        (root / "b.txt").write_text("two", encoding="utf-8")
        (root / "c.txt").write_text("three", encoding="utf-8")
        git("config", "core.ignorecase", "true")
        (root / ".gitignore").write_text(".env*\nbuild/\n", encoding="utf-8")
        (root / "src").mkdir()
        (root / "src/.gitignore").write_text("*.secret\n", encoding="utf-8")
        git("add", "-A")
        git("commit", "-qm", "整理夏日旅行照片")
        head_before = git("rev-parse", "HEAD")
        (root / "a.txt").write_text("one staged", encoding="utf-8")
        git("add", "a.txt")
        (root / "b.txt").write_text("two unstaged", encoding="utf-8")
        (root / "untracked.txt").write_text("new file", encoding="utf-8")
        (home / "global-ignore").write_text("*.local\n", encoding="utf-8")
        git("config", "--global", "core.excludesFile", (home / "global-ignore").as_posix())
        (root / ".git/info").mkdir(exist_ok=True)
        (root / ".git/info/exclude").write_text("internal.key\n", encoding="utf-8")
        (root / "build").mkdir()
        ignored = [".env", "src/.ENV.test", "build/log", "src/a.secret", "app.local", "internal.key"]
        for name in ignored:
            (root / name).write_bytes(b"synthetic fixture")
        assert set(git("check-ignore", *ignored).splitlines()) == set(ignored)
        index_bytes = (root / ".git" / "index").read_bytes()
        head_bytes = (root / ".git" / "HEAD").read_bytes()
        status_before = git("status", "--porcelain=v1")

        env = dict(
            git_env,
            FOLIOTRAIL_PROFILE=str(profile),
            LOCALAPPDATA=str(local),
        )
        proc = subprocess.Popen(
            [str(exe), "--smoke-exit-ms", "90000", str(root), str(right)],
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
            # Keep only this isolated smoke window above other topmost apps while grabbing the
            # screen; the app window itself is never moved or resized.
            ui.SetWindowPos(hwnd, c.c_void_p(-1), 0, 0, 0, 0, 0x0003)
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

            click(cw - 182, 60)
            time.sleep(2.6)
            wr = w.RECT()
            ui.GetWindowRect(hwnd, c.byref(wr))
            print("window rect", wr.left, wr.top, wr.right, wr.bottom)
            shot = ImageGrab.grab(
                bbox=(wr.left, wr.top, wr.right, wr.bottom),
                all_screens=True,
            )
            shot.save(out_dir / "live_git_01_readonly_summary.png")
            print("saved live_git_01_readonly_summary.png", shot.size)
            assert (root / ".git" / "index").read_bytes() == index_bytes, "probe changed index"
            assert (root / ".git" / "HEAD").read_bytes() == head_bytes, "probe changed HEAD"
            assert git("rev-parse", "HEAD") == head_before
            assert git("status", "--porcelain=v1") == status_before
            # New explicit Git actions button (left of cleanup) opens the staging dialog.
            click(cw - 370, 162)
            time.sleep(0.8)
            shot = ImageGrab.grab(
                bbox=(wr.left, wr.top, wr.right, wr.bottom),
                all_screens=True,
            )
            shot.save(out_dir / "live_git_02_actions_dialog.png")
            print("saved live_git_02_actions_dialog.png", shot.size)
            assert (root / ".git" / "index").read_bytes() == index_bytes, "opening dialog changed index"
            assert git("status", "--porcelain=v1") == status_before
            ui.SetWindowPos(hwnd, c.c_void_p(-1), 0, 0, 0, 0, 0x0003)
            time.sleep(0.1)
            # Click "Stage all changes" (primary button in the 600x330 dialog).
            click(cw // 2 + 101, ch // 2 + 158)
            time.sleep(2.2)
            if git("status", "--porcelain=v1") != "M  a.txt\nM  b.txt\nA  untracked.txt":
                # The custom-painted hit target needs one rendered frame after the dialog
                # transition; retry once while it is still the only possible action there.
                click(cw // 2 + 101, ch // 2 + 158)
                time.sleep(2.0)
            staged_status = git("status", "--porcelain=v1").splitlines()
            assert set(git("ls-files").splitlines()).isdisjoint(ignored)
            assert all((root / name).read_bytes() == b"synthetic fixture" for name in ignored)
            assert staged_status == ["M  a.txt", "M  b.txt", "A  untracked.txt"], staged_status
            assert git("diff", "--name-only") == "", "stage-all left unstaged tracked changes"
            assert set(git("diff", "--cached", "--name-only").splitlines()) == {
                "a.txt",
                "b.txt",
                "untracked.txt",
            }
            assert git("rev-parse", "HEAD") == head_before
            assert (root / "a.txt").read_text(encoding="utf-8") == "one staged"
            assert (root / "b.txt").read_text(encoding="utf-8") == "two unstaged"
            assert (root / "untracked.txt").read_text(encoding="utf-8") == "new file"
            ui.SetWindowPos(hwnd, c.c_void_p(-1), 0, 0, 0, 0, 0x0003)
            time.sleep(0.1)
            shot = ImageGrab.grab(
                bbox=(wr.left, wr.top, wr.right, wr.bottom),
                all_screens=True,
            )
            shot.save(out_dir / "live_git_03_staged_all.png")
            print("saved live_git_03_staged_all.png", shot.size)

            click(cw - 370, 162)
            time.sleep(0.8)
            click(cw // 2 - 68, ch // 2 + 158)
            time.sleep(2.2)
            if git("status", "--porcelain=v1") == "M  a.txt\nM  b.txt\nA  untracked.txt":
                click(cw // 2 - 68, ch // 2 + 158)
                time.sleep(2.0)
            # Unstage-all resets every staged path (including the pre-existing staged a.txt)
            # back to HEAD in the index; only the working-tree edits remain unstaged.
            after_unstage = git("status", "--porcelain=v1").splitlines()
            print("status after unstage", after_unstage)
            assert after_unstage == [
                # `git()` strips the leading space of the whole porcelain output, so the
                # first " M" line arrives here as "M"; semantics are verified by diff below.
                "M a.txt",
                " M b.txt",
                "?? untracked.txt",
            ], after_unstage
            assert git("diff", "--cached", "--name-only") == "", git("diff", "--cached", "--name-only")
            assert set(git("diff", "--name-only").splitlines()) == {"a.txt", "b.txt"}
            assert (root / "a.txt").read_text(encoding="utf-8") == "one staged"
            assert (root / "b.txt").read_text(encoding="utf-8") == "two unstaged"
            assert (root / "untracked.txt").read_text(encoding="utf-8") == "new file"
            assert (root / "c.txt").read_text(encoding="utf-8") == "three"
            assert git("rev-parse", "HEAD") == head_before
            ui.SetWindowPos(hwnd, c.c_void_p(-1), 0, 0, 0, 0, 0x0003)
            time.sleep(0.1)
            shot = ImageGrab.grab(
                bbox=(wr.left, wr.top, wr.right, wr.bottom),
                all_screens=True,
            )
            shot.save(out_dir / "live_git_04_unstaged_all.png")
            print("saved live_git_04_unstaged_all.png", shot.size)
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
