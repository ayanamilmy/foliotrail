import os
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch

from operations import transfer, exclusive_move
from merge import Cancelled


class OperationsTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        self.a = root / "left"
        self.b = root / "right"
        self.a.mkdir()
        self.b.mkdir()
        self.src = self.a / "doc.txt"
        self.src.write_bytes(b"old")
        self.stop = threading.Event()
        self.history = []

    def send(self, mode, paths=None, name=None, progress=lambda *args: None):
        transfer(
            [self.src] if paths is None else paths,
            self.b,
            mode,
            self.stop,
            progress,
            lambda *row: self.history.append(row),
            name,
        )

    def test_copy_tree(self):
        (self.b / "left").mkdir()
        (self.a / "empty").mkdir()
        self.send("复制", [self.a])
        self.assertTrue((self.b / "left (2)" / "empty").is_dir())
        self.assertEqual((self.b / "left (2)" / "doc.txt").read_bytes(), b"old")
        self.assertEqual(self.src.read_bytes(), b"old")

    def test_move_conflict_undo(self):
        sentinel = self.b / "doc.txt"
        sentinel.write_bytes(b"keep")
        self.send("移动")
        self.assertEqual(sentinel.read_bytes(), b"keep")
        self.assertEqual((self.b / "doc (2).txt").read_bytes(), b"old")
        self.history[0][-1].undo()
        self.assertEqual(self.src.read_bytes(), b"old")

    def test_undo_blocks_modified_bytes(self):
        self.send("移动")
        undo = self.history[0][-1]
        st = undo.new.stat()
        undo.new.write_bytes(b"NEW")
        os.utime(undo.new, ns=(st.st_atime_ns, st.st_mtime_ns))
        with self.assertRaises(ValueError):
            undo.undo()
        self.assertEqual(undo.new.read_bytes(), b"NEW")
        self.assertFalse(self.src.exists())

    def test_no_overwrite(self):
        p = self.b / "doc.txt"
        p.write_bytes(b"new")
        with self.assertRaises(OSError):
            exclusive_move(self.src, p)
        self.assertEqual(p.read_bytes(), b"new")
        self.assertTrue(self.src.exists())
        self.send("移动")
        self.src.touch()
        with self.assertRaises(ValueError):
            self.history[-1][-1].undo()

    def test_cancel(self):
        self.send("新建", [], "abc")
        self.assertTrue((self.b / "abc").is_dir())
        with self.assertRaises(Cancelled):
            self.send("复制", progress=lambda *a: self.stop.set())
        self.assertFalse((self.b / "doc.txt").exists())
        self.assertTrue(self.src.exists())

    def test_cross_device_failure(self):
        with (
            patch("operations.exclusive_move", side_effect=OSError("EXDEV")),
            self.assertRaises(OSError),
        ):
            self.send("移动")
        self.assertTrue(self.src.exists())

    def test_reject_unsafe_inputs(self):
        for paths, name, mode in [
            ([self.b], None, "复制"),
            ([], "../bad", "新建"),
            ([self.src], "bad/abc", "重命名"),
            ([self.a, self.src], None, "移动"),
        ]:
            with self.assertRaises(ValueError):
                self.send(mode, paths, name)
        self.assertTrue(self.src.exists())
