import os
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch
from pathlib import Path
from catalog import Catalog, verify, export_report
from merge import prepare, execute, Cancelled, BLOCK
from recovery import State
from operations import transfer
from desk import propose, trash


def quiet(*args):
    pass


class Safety(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.a, self.b, self.c, self.out = [
            self.base / n for n in ("source", "backup", "extra", "out")
        ]
        for p in (self.a, self.b, self.c):
            p.mkdir()
        self.src = self.a / "demo"
        self.src.write_bytes(b"old")
        self.stop = threading.Event()
        self.db = self.base / "state.db"

    def plan(self, resume=False):
        return prepare(
            self.a, self.b, self.out, self.stop, quiet, [self.c], State(self.db), resume
        )

    def test_resume_after_process_exit(self):
        self.src.write_bytes(b"a" * BLOCK + b"b" * BLOCK)
        (self.b / "demo").write_bytes(self.src.read_bytes())
        (self.c / "demo").write_bytes(b"third")
        code = """
import os,sys,threading
from pathlib import Path
from recovery import State
from merge import prepare,execute
a,b,c,out,state=map(Path,sys.argv[1:])
stop=threading.Event()
p=prepare(a,b,out,stop,lambda *v:None,[c],State(state))
def crash(stage,n,*args):
    if stage=="复制" and n>2*1024*1024:
        os._exit(37)
execute(p,stop,crash)
"""
        result = subprocess.run(
            [sys.executable, "-c", code, self.a, self.b, self.c, self.out, self.db]
        )
        self.assertEqual(result.returncode, 37)
        self.assertFalse((self.out / "demo").exists())
        part = next(self.out.glob(".ft-*.part"))
        self.assertGreater(part.stat().st_size, 0)
        recovered = self.plan(True)
        self.assertLess(recovered.remaining, recovered.total)
        execute(recovered, self.stop, quiet)
        self.assertEqual((self.out / "demo").read_bytes(), self.src.read_bytes())
        self.assertEqual((self.out / "demo (2)").read_bytes(), b"third")
        self.assertFalse(part.exists())
        with self.assertRaises(ValueError):
            self.plan(True)

    def interrupted(self):
        self.src.write_bytes(b"a" * (BLOCK * 2))

        def stop(stage, done, *args):
            if stage == "复制" and done:
                self.stop.set()

        with self.assertRaises(Cancelled):
            execute(self.plan(), self.stop, stop)
        self.stop.clear()
        return next(self.out.glob("*.part"))

    def test_corrupt_partial(self):
        p = self.interrupted()
        with p.open("r+b") as f:
            f.write(b"bad")
        with self.assertRaisesRegex(ValueError, "前缀"):
            execute(self.plan(True), self.stop, quiet)
        self.assertFalse((self.out / "demo").exists())

    def test_source_and_existing_target_changes(self):
        self.interrupted()
        (self.out / "demo").write_bytes(b"foreign")
        with self.assertRaises(IOError):
            execute(self.plan(True), self.stop, quiet)
        self.assertEqual((self.out / "demo").read_bytes(), b"foreign")
        self.src.write_bytes(b"new")
        with self.assertRaises(ValueError):
            self.plan(True)

    def test_multisource_conflict(self):
        (self.b / "demo").write_bytes(b"old")
        (self.c / "demo").write_bytes(b"new")
        plan = self.plan()
        self.assertEqual(len(plan.items), 2)
        self.assertEqual(len(plan.items[0].origins), 2)
        with self.assertRaises(ValueError):
            prepare(
                self.a,
                self.b,
                self.out,
                self.stop,
                quiet,
                [self.c],
                conflict="遇冲突停止",
            )

    def test_normal_partial_and_policy(self):
        self.src.write_bytes(b"x" * (BLOCK * 2))

        def run(policy, fn):
            transfer(
                [self.src],
                self.b,
                "复制",
                self.stop,
                fn,
                quiet,
                policy=policy,
                state=State(self.db),
            )

        def stop(stage, n, *args):
            if stage == "复制" and n:
                self.stop.set()

        with self.assertRaises(Cancelled):
            run("停止", stop)
        self.assertFalse((self.b / "demo").exists())
        self.stop.clear()
        run("停止", quiet)
        self.assertEqual(self.src.read_bytes(), (self.b / "demo").read_bytes())
        run("跳过", quiet)
        self.assertEqual(len(list(self.b.iterdir())), 1)
        with self.assertRaises(FileExistsError):
            run("停止", quiet)

    def test_offline_search_reconnect(self):
        db = Catalog(self.base / "cat.db")
        (self.a / "影集").mkdir()
        p = self.a / "影集" / "photo-2026.jpg"
        p.touch()
        ident, n, changes, _ = db.update(self.a, self.stop, quiet)
        self.assertEqual((n, changes), (3, 3))
        self.assertEqual(db.update(self.a, self.stop, quiet)[2], 0)
        p.write_bytes(b"image")
        self.assertEqual(db.update(self.a, self.stop, quiet)[2], 1)
        self.assertEqual(db.search("PHOTO")[0][4], 5)
        self.assertEqual(len(db.search("影集")), 2)
        self.assertEqual(len(db.search("", ident, "影集/")), 1)
        old = self.base / "detached"
        self.a.rename(old)
        self.assertIn("过期", db.status(db.disks()[0]))
        self.assertEqual(len(db.search("2026")), 1)
        with self.assertRaises(ValueError):
            db.reconnect(ident, self.b)
        db.reconnect(ident, old)
        self.assertIn("在线", db.status(db.disks()[0]))
        (old / "影集" / p.name).rename(old / "other")
        self.stop.set()
        with self.assertRaises(Cancelled):
            db.update(old, self.stop, quiet)
        self.assertEqual(len(db.search("photo")), 1)
        self.stop.clear()
        db.update(old, self.stop, quiet)
        self.assertFalse(db.search("photo"))

    def test_no_false_backup_claims(self):
        def run():
            return verify(self.a, [self.b], self.stop, quiet)

        (self.b / "demo").write_bytes(b"NEW")
        r = run()
        self.assertEqual(r["rows"][0][1:3], ["对照集唯一", "同路径不同"])
        (self.b / "copy").write_bytes(b"old")
        self.assertEqual(run()["rows"][0][1], "同卷重复 · 非独立备份")
        self.assertEqual(run()["verified"], 0)
        r = verify(self.a, [self.b], self.stop, quiet, {str(self.b): "wrong-volume"})
        self.assertEqual(r["rows"][0][1], "未知")
        self.assertEqual(r["errors"][0][1], "索引过期")
        with patch("catalog.digest", side_effect=PermissionError("denied")):
            r = run()
            self.assertEqual(r["verified"], 0)
            self.assertEqual(r["rows"][0][1], "不可读")
        self.b.rename(self.c / "offline")
        r = run()
        self.assertEqual(r["rows"][0][1], "未知")
        path = self.base / "report.json"
        export_report(path, r)
        with self.assertRaises(FileExistsError):
            export_report(path, r)

    def test_recycle_unavailable(self):
        with (
            patch("desk.QFile.supportsMoveToTrash", return_value=False),
            self.assertRaises(OSError),
        ):
            trash([self.src], [None], self.stop, quiet, quiet)
        self.assertEqual(self.src.read_bytes(), b"old")

    def test_tree_resume_and_copy_reverse(self):
        def stop(stage, done, *args):
            if stage == "复制" and done:
                self.stop.set()

        with self.assertRaises(Cancelled):
            transfer(
                [self.a], self.b, "复制", self.stop, stop, quiet, state=State(self.db)
            )
        self.stop.clear()
        transfer(
            [self.a], self.b, "复制", self.stop, quiet, quiet, state=State(self.db)
        )
        self.assertEqual((self.b / "source" / "demo").read_bytes(), b"old")
        self.assertEqual(len(list(self.b.iterdir())), 1)
        actions = []
        transfer(
            [self.src], self.c, "复制", self.stop, quiet, lambda *r: actions.append(r)
        )
        redo = actions[0][-1].undo()
        self.assertFalse((self.c / "demo").exists())
        self.assertEqual(redo.new.read_bytes(), b"old")
        redo.undo()
        self.assertEqual((self.c / "demo").read_bytes(), self.src.read_bytes())

    @unittest.skipUnless(
        sys.platform.startswith("linux") and os.access("/dev/shm", os.W_OK),
        "needs tmpfs",
    )
    def test_distinct_volume(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as tmp:
            dst = Path(tmp) / "renamed"
            dst.write_bytes(self.src.read_bytes())
            if self.src.stat().st_dev == dst.stat().st_dev:
                self.skipTest("same device")
            self.assertEqual(verify(self.a, [tmp], self.stop, quiet)["verified"], 1)
            dst.write_bytes(b"bad")
            self.assertEqual(verify(self.a, [tmp], self.stop, quiet)["verified"], 0)

    def test_rename_review(self):
        path = self.a / "旅行".encode().decode("latin1")
        path.touch()
        plan = propose([path], "{n}-{name}", "", "", "latin1 → utf8")
        self.assertEqual(plan[0][1].name, "001-旅行")
        self.assertTrue(path.exists())
        with self.assertRaises(ValueError):
            propose([path], "../{name}", "", "", "")
