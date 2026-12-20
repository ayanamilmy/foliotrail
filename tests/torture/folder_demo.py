"""Reproduce the folder challenge and verify the release CLI without touching real files."""
import argparse
import json
import subprocess
import tempfile
import zipfile
from collections import Counter
from pathlib import Path


def build(root):
    left, right = root / "old", root / "backup"
    left.mkdir()
    (right / "rearranged").mkdir(parents=True)
    for i in range(1, 1001):
        name = f"report-{i:04}.txt"
        content = f"Sample item {i:04} A\n".encode()
        (left / name).write_bytes(content)
        if i <= 600:
            (right / name).write_bytes(content)
        elif i <= 980:
            (right / "rearranged" / f"new-{i:04}.txt").write_bytes(content)
        elif i <= 990:
            (right / name).write_bytes(content.replace(b"A\n", b"B\n"))
    for i in range(10):
        (right / f"unrelated-{i}.txt").write_bytes(f"new item {i:03} XXXXX\n".encode())
    return left, right


def snapshot(root):
    return {p.relative_to(root): p.read_bytes() for p in root.rglob("*") if p.is_file()}


def verify(exe, root):
    sample = root / "核对 sample"
    sample.mkdir()
    left, right = build(sample)

    def compare(moved, missing):
        before = snapshot(sample)
        report = json.loads(subprocess.check_output([exe, "compare", left, right], timeout=240))
        assert before == snapshot(sample), "Comparison changed fixture files"
        counts = Counter(row["category"] for row in report["entries"])
        assert counts == dict(same_path=600, relocated=moved, different=10, missing=missing), counts
        assert not report["shared_targets"]
        print(counts)
        return next(row for row in report["entries"] if row["path"] == "/report-0991.txt")

    for folder in (left, right):
        files = snapshot(folder)
        assert len(files) == 1000 and sum(map(len, files.values())) == 19000

    assert compare(380, 10)["category"] == "missing"
    restored = right / "rearranged" / "找回 0991.txt"
    restored.write_bytes((left / "report-0991.txt").read_bytes())
    match = compare(381, 9)
    assert match["category"] == "relocated", match
    assert match["target"] == "/rearranged/找回 0991.txt", match


def pack(output):
    repo = Path(__file__).resolve().parents[2]
    demo = repo / "docs" / "demo"
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        build(root)
        paths = [(name, demo / name) for name in ("index.html", "README.md")]
        paths.append(("LICENSE", repo / "LICENSE"))
        paths.extend((f.relative_to(root).as_posix(), f) for f in sorted(root.rglob("*")) if f.is_file())
        with zipfile.ZipFile(output, "w") as archive:
            for name, file in paths:
                info = zipfile.ZipInfo("FolioTrail-Demo/" + name)
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                archive.writestr(info, file.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--create", type=Path, help="Create a fresh demo folder")
    group.add_argument("--test", type=Path, help="Run trail compare against a temporary sample")
    group.add_argument("--pack", type=Path, help="Package the static page with generated files")
    group.add_argument("--check-pack", type=Path, help="Check all shipped sample data and page bytes")
    args = parser.parse_args()
    if args.check_pack:
        with tempfile.TemporaryDirectory() as temp:
            expected = Path(temp) / "expected.zip"
            pack(expected)
            with zipfile.ZipFile(expected) as a, zipfile.ZipFile(args.check_pack) as b:
                assert sorted(a.namelist()) == sorted(b.namelist())
                for item in a.namelist():
                    assert a.read(item) == b.read(item), item
    elif args.pack:
        pack(args.pack)
    elif args.create:
        args.create.mkdir()
        build(args.create)
    else:
        with tempfile.TemporaryDirectory() as temp:
            verify(args.test.resolve(), Path(temp))
