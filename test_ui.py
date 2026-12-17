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

    def test_file_actions(self):
        from unittest.mock import patch
        from PySide6.QtCore import QMimeData, QUrl, QPointF
        from PySide6.QtGui import QDropEvent
        class Clip:
            value = None
            def setMimeData(self, mime):
                self.value = mime
            def mimeData(self):
                return self.value
            def clear(self):
                self.value = None

        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            a, b = base / "项目素材", base / "交付备份"
            a.mkdir()
            b.mkdir()
            src = a / "notes.md"
            src.write_bytes(b"hello")
            w = Window(a,b)
            w.clipboard = Clip()
            w.show()
            w.activateWindow()
            def ready():
                self.until(lambda: not w.operation and not w.left.job and not w.right.job)
                self.app.processEvents()
            def key(view, k, mod=Qt.ControlModifier):
                view.setFocus()
                self.app.processEvents()
                QTest.keyClick(view,k,mod)
            try:
                ready()
                left, right = w.left.view, w.right.view
                with patch("app.QDesktopServices.openUrl", return_value=True) as opener:
                    QTest.keyClick(left, Qt.Key_Return)
                    opener.assert_called_once_with(QUrl.fromLocalFile(str(src)))
                key(left,Qt.Key_C)
                self.assertIsNotNone(w.clipboard.value)
                key(right,Qt.Key_V)
                ready()
                self.assertEqual((b / "notes.md").read_bytes(), b"hello")
                key(left,Qt.Key_X)
                def yes():
                    self.app.activeModalWidget().button(QMessageBox.Yes).click()
                QTimer.singleShot(120,yes)
                key(right,Qt.Key_V)
                ready()
                self.assertFalse(src.exists())
                self.assertTrue((b / "notes (2).md").exists())
                QTimer.singleShot(120,yes)
                key(right,Qt.Key_Z)
                ready()
                self.assertTrue(src.exists())
                with patch("app.QInputDialog.getText",return_value=("readme.md",True)):
                    key(left,Qt.Key_F2,Qt.NoModifier)
                ready()
                self.assertTrue((a / "readme.md").exists())
                with patch("app.QInputDialog.getText",return_value=("新目录",True)):
                    key(right,Qt.Key_N,Qt.ControlModifier | Qt.ShiftModifier)
                ready()
                self.assertTrue((b / "新目录").is_dir())
                mime = QMimeData()
                mime.setUrls([QUrl.fromLocalFile(str(a / "readme.md"))])
                event = QDropEvent(QPointF(5,5),Qt.CopyAction,mime,Qt.LeftButton,Qt.NoModifier)
                right.dropEvent(event)
                ready()
                self.assertTrue((b / "readme.md").exists())
                self.assertTrue(w.timeline.findItems("重命名",Qt.MatchExactly,1))
            finally:
                ready()
                w.close()
