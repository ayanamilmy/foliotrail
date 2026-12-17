import tempfile
import time
import unittest
from pathlib import Path
from PySide6.QtTest import QTest
from PySide6.QtCore import Qt, QTimer
from app import Window, MergeDialog, application, QMessageBox, Job


class DesktopTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.app = application()

    def until(self, condition):
        deadline = time.monotonic() + 15
        while not condition():
            self.assertLess(time.monotonic(), deadline, "UI timeout")
            self.app.processEvents()
            time.sleep(.005)

    def test_desktop(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d).resolve()
            a, b, out = [base / s for s in ("相册 A", "相册 B", "新目录")]
            for p in (a, b):
                (p / "2026").mkdir(parents=True)
                (p / "2026" / "demo.txt").write_text(p.name, encoding="utf8")
                (p / "notes.md").write_bytes(b"hello")
            for i in range(300):
                (a / f"frame-{i:04}.jpg").touch()
            w = Window(a, b)
            w.show()
            pane = w.left
            self.until(lambda: not pane.job and not w.right.job)
            self.assertEqual(pane.model.rowCount(), 302)
            QTest.keyClick(pane.view, Qt.Key_Return)
            self.until(lambda: not pane.job)
            self.assertEqual(pane.root, a / "2026")
            pane.back.click()
            self.until(lambda: not pane.job)
            pane.search.setText("demo")
            QTest.keyClick(pane.search, Qt.Key_Return)
            self.until(lambda: not pane.job)
            self.assertEqual(pane.model.rowCount(), 1)
            pane.refresh()
            pane.stop()
            self.until(lambda: not pane.job)
            pane.refresh()
            self.until(lambda: not pane.job)
            if Path("work").is_dir():
                w.grab().save("work/main.png")
            m = MergeDialog(w, pane.root, b)
            m.show()
            m.fields[2].setText(str(out))
            m.preview.click()
            self.until(lambda: not m.job)
            self.assertTrue(m.copy.isEnabled(), m.log.toPlainText())
            self.assertFalse(out.exists())
            m.filter.click()
            self.assertEqual(m.model.rowCount(), 3)
            QTest.qWait(100)
            if Path("work").is_dir():
                m.grab().save("work/preview.png")
            for choice in (QMessageBox.No, QMessageBox.Yes):
                self.assertFalse(out.exists())
                QTimer.singleShot(100, lambda: self.app.activeModalWidget().button(choice).click())
                m.copy.click()
            self.until(lambda: not m.job)
            self.assertEqual((out / "2026" / "demo (2).txt").read_text(encoding="utf8"), b.name)
            self.assertIn("完成", m.summary.text())
            m.reveal.click()
            self.until(lambda: not w.right.job)
            self.assertEqual(w.right.root, out)
            self.until(lambda: not any(j.isRunning() for j in self.app.findChildren(Job)))
            w.close()
