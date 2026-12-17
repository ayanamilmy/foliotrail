"""Smoke-test the frozen GUI with a disposable profile and synthetic files."""

import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def exercise(app, window, merge_dialog, job):
    from PySide6.QtCore import QTimer
    from PySide6.QtWidgets import QMessageBox
    from library import Library

    if sys.platform == "win32":
        from win32com.shell import shell
        from send2trash.win.IFileOperationProgressSink import FileOperationProgressSink

        if not shell.IID_IFileOperation or not FileOperationProgressSink:
            return 2

    def wait(done):
        until = time.monotonic() + 45
        while not done():
            if time.monotonic() > until:
                raise TimeoutError("Smoke test timed out")
            app.processEvents()
            time.sleep(0.005)
        app.processEvents()

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        a, b, d = [root / name for name in ("A", "B", "Result")]
        for p in (a, b):
            p.mkdir()
            (p / "shared").write_bytes(b"same")
            (p / "photo").write_bytes(p.name.encode())
        w = window(a, b, root / "profile")
        w.show()
        wait(lambda: not w.left.job and not w.right.job)
        if w.left.model.rowCount() != 2:
            return 3
        w.send([a / "shared"], b, "复制")
        wait(lambda: not w.operation and not w.left.job and not w.right.job)
        if (b / "shared (2)").read_bytes() != b"same":
            return 4
        m = merge_dialog(w, a, b)
        m.show()
        m.fields[2].setText(str(d))
        m.preview.click()
        wait(lambda: not m.job)
        if not m.copy.isEnabled():
            return 5
        QTimer.singleShot(
            100, lambda: app.activeModalWidget().button(QMessageBox.Yes).click()
        )
        m.copy.click()
        wait(lambda: not m.job)
        if (d / "photo (2)").read_bytes() != b"B":
            return 6
        m.close()
        lib = Library(w, job)
        lib.show()
        lib.audit()
        wait(lambda: not lib.job)
        if lib.report is None or lib.report["verified"] != 0:
            return 7
        lib.close()
        wait(lambda: not any(t.isRunning() for t in app.findChildren(job)))
        w.close()
        app.processEvents()
    return 0


if __name__ == "__main__":
    folder = Path(sys.argv[1]).resolve()
    exe = {
        "win32": "FolioTrail/FolioTrail.exe",
        "darwin": "FolioTrail.app/Contents/MacOS/FolioTrail",
    }.get(sys.platform, "FolioTrail/FolioTrail")
    subprocess.run(
        [folder / exe, "--smoke-test"],
        check=True,
        timeout=150,
        env={
            **os.environ,
            "QT_QPA_PLATFORM": os.environ.get("QT_QPA_PLATFORM", "offscreen"),
        },
    )
    print("OK: frozen browser, copy, merge, read-only comparison")
