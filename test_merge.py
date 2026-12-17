import json
import os
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch
import merge


def quiet(*args):
    pass


class MergeTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.a, self.b, self.dest = [self.base / n for n in ("A", "B", "out")]
        for root in (self.a, self.b):
            (root / "sub").mkdir(parents=True)
            (root / "sub" / "same").write_bytes(b"same")
            (root / "data.txt").write_bytes(root.name.encode())
        (self.a / "Case").touch()
        (self.b / "case").touch()
        self.stop = threading.Event()

    def plan(self):
        return merge.prepare(self.a, self.b, self.dest, self.stop, quiet)

    def run_copy(self, plan):
        merge.execute(plan, self.stop, quiet)

    def events(self):
        return [
            json.loads(s)["event"]
            for s in (self.dest / merge.LOG).read_text().splitlines()
        ]

    def test_duplicate_changed_same_size_and_time(self):
        for root in (self.a, self.b):
            (root / "demo").write_bytes(b"old")
        plan = self.plan()
        p = self.b / "demo"
        st = p.stat()
        p.write_bytes(b"NEW")
        os.utime(p, ns=(st.st_atime_ns, st.st_mtime_ns))
        with self.assertRaisesRegex(ValueError, "重新预览"):
            self.run_copy(plan)
        self.assertNotIn("完成", self.events())
        self.assertEqual(self.events()[-1], "错误")
        self.assertEqual(p.read_bytes(), b"NEW")

    def test_versions(self):
        plan = self.plan()
        self.assertEqual(plan.total, 6)
        self.assertFalse(self.dest.exists())
        self.assertTrue(
            {"内容相同", "同名不同内容", "大小写或规范化"}
            <= set.union(*(i.flags for i in plan.items))
        )
        self.run_copy(plan)
        self.assertEqual((self.dest / "data (2).txt").read_bytes(), b"B")
        self.assertEqual((self.dest / "data.txt").read_bytes(), b"A")
        self.assertEqual((self.b / "data.txt").read_bytes(), b"B")
        self.assertEqual(self.events().count("已验证"), 5)
        self.assertEqual(self.events()[-1], "完成")

    def test_file_dir_and_log_collision(self):
        (self.a / merge.LOG).write_bytes(b"a")
        (self.b / "CASE2").mkdir()
        (self.a / "CASE2").touch()
        self.run_copy(self.plan())
        self.assertTrue((self.dest / "CASE2 (2)").is_dir())
        self.assertEqual((self.dest / ".foliotrail (2).jsonl").read_bytes(), b"a")

    def test_names(self):
        for name in ("con.txt", "x?", "A. ", "LPT1", "a:b", "aux", "NUL.txt", ".."):
            self.assertNotEqual(merge.safe_name(name), name)
        for name in ("../x", "/foo", r"..\p", "..", "C:other"):
            with self.assertRaises(ValueError):
                merge.child(self.dest, name)

    def test_unsafe_destinations(self):
        for dest in (
            self.a / "x",
            self.b,
            self.base / ".." / "x",
            self.a / "sub" / "x",
        ):
            self.dest = dest
            with self.assertRaises((ValueError, FileExistsError)):
                self.plan()

    def test_target_race(self):
        plan = self.plan()
        self.dest.mkdir()
        sentinel = self.dest / "data.txt"
        sentinel.write_bytes(b"old")
        with self.assertRaises(FileExistsError):
            self.run_copy(plan)
        self.assertEqual(sentinel.read_bytes(), b"old")

    def test_changed_source(self):
        plan = self.plan()
        (self.b / "data.txt").write_bytes(b"changed")
        with self.assertRaises(ValueError):
            self.run_copy(plan)
        self.assertEqual(self.events()[-1], "错误")

    def test_bad_hash(self):
        plan = self.plan()
        original = merge.digest

        def corrupt(path, *args):
            value, st = original(path, *args)
            return ("bad" if path.is_relative_to(self.dest) else value), st

        with patch.object(merge, "digest", corrupt), self.assertRaises(IOError):
            self.run_copy(plan)
        self.assertEqual(self.events()[-1], "错误")

    def test_cancel(self):
        plan = self.plan()
        with self.assertRaises(merge.Cancelled):
            merge.execute(plan, self.stop, lambda *args: self.stop.set())
        self.assertEqual(self.events()[-1], "取消")
        with self.assertRaises(merge.Cancelled):
            self.plan()

    def test_link(self):
        link = self.a / "loop"
        if os.name == "nt":
            import _winapi

            _winapi.CreateJunction(str(self.a), str(link))
        else:
            link.symlink_to(self.a, target_is_directory=True)
        try:
            self.assertIn(str(link), self.plan().skipped)
            self.dest = link / "out"
            with self.assertRaises(ValueError):
                self.plan()
        finally:
            if os.name == "nt":
                link.rmdir()
            else:
                link.unlink()
