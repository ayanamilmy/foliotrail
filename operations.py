"""Exclusive local operations. No unlink, overwrite or copy-delete fallback."""
import ctypes
import os
import stat
import sys
import threading
from dataclasses import dataclass
from pathlib import Path

from merge import check, child, digest, directory, linked, signature, validate_chain


def exclusive_move(src, dst):
    if os.name == "nt":
        os.rename(src, dst)  # Windows fails if the destination exists.
        return
    libc = ctypes.CDLL(None, use_errno=True)
    if sys.platform == "darwin" and hasattr(libc, "renamex_np"):
        result = libc.renamex_np(os.fsencode(src), os.fsencode(dst), 4)
    elif sys.platform.startswith("linux") and hasattr(libc, "renameat2"):
        result = libc.renameat2(-100, os.fsencode(src), -100, os.fsencode(dst), 1)
    else:
        raise OSError("系统不支持无覆盖移动，已停止")
    if result:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code), str(dst))


def inspect_path(p):
    if not p.is_absolute() or ".." in p.parts or not p.name:
        raise ValueError(f"请选择普通文件或文件夹 · {p}")
    validate_chain(p.parent)
    s = p.lstat()
    if linked(s) or not (stat.S_ISDIR(s.st_mode) or stat.S_ISREG(s.st_mode)):
        raise ValueError(f"不处理链接或特殊文件 · {p}")
    return stat.S_ISDIR(s.st_mode), signature(s)


def available(parent, name, folder, reserved):
    candidate = child(parent, name)
    suffix = "" if folder else candidate.suffix
    stem = name.removesuffix(suffix)
    n = 1
    while candidate in reserved or os.path.lexists(candidate):
        n += 1
        candidate = child(parent, f"{stem} ({n}){suffix}")
    reserved.add(candidate)
    return candidate


@dataclass(frozen=True)
class Reverse:
    old: Path
    new: Path
    stamp: tuple
    parent_id: tuple
    sha: str

    def valid(self):
        try:
            folder, current = inspect_path(self.new)
            validate_chain(self.old.parent)
            return (not folder and current == self.stamp and current[1] != 0
                    and directory(self.old.parent) == self.parent_id
                    and not os.path.lexists(self.old))
        except (ValueError, OSError):
            return False

    def undo(self):
        if (not self.valid() or
                digest(self.new, threading.Event(), lambda n: None, expected=self.stamp)[0] != self.sha
                or not self.valid()):
            raise ValueError("文件或原位置已变化，无法安全撤销")
        exclusive_move(self.new, self.old)


def transfer(paths, parent, mode, stop, report, record, name=None):
    if mode not in ("复制", "移动", "重命名", "新建"):
        raise ValueError("未知操作")
    if not parent.is_absolute() or ".." in parent.parts:
        raise ValueError("需要绝对路径")
    validate_chain(parent)
    parent_id = directory(parent)
    reserved = set()
    if mode == "新建":
        dst = available(parent, name, True, reserved)
        check(stop)
        dst.mkdir()
        record(mode, None, dst, None)
        return
    if not paths or (mode == "重命名" and len(paths) != 1):
        raise ValueError("请选择要操作的项目")
    planned = []
    chosen = set()
    for src in paths:
        check(stop)
        folder, stamp = inspect_path(src)
        if src in chosen or any(p in chosen for p in src.parents):
            raise ValueError("请勿重复选择父子项目")
        chosen.add(src)
        if folder and any(src.samefile(p) for p in (parent, *parent.parents)):
            raise ValueError("不能将目录放入自身或子目录")
        if mode == "移动" and src.parent.samefile(parent):
            raise ValueError("文件已在目标目录中")
        if mode != "复制" and stamp[0] != parent_id[0]:
            raise ValueError("跨卷移动已停止，来源保留。请改用复制。")
        dst = available(parent, name if mode == "重命名" else src.name, folder, reserved)
        planned.append((src, dst, folder, stamp))
    if any(p in chosen for src in chosen for p in src.parents):
        raise ValueError("请勿重复选择父子项目")

    if mode != "复制":
        for i, (src, dst, folder, stamp) in enumerate(planned):
            check(stop)
            report(mode, i, len(planned), str(src))
            old_parent = directory(src.parent)
            sha = ""
            if not folder and stamp[2] <= 16 * 1024 * 1024:
                try:
                    sha = digest(src, stop, lambda n: None, expected=stamp)[0]
                except PermissionError:
                    pass
            check(stop)
            if inspect_path(src)[1] != stamp or directory(parent) != parent_id:
                raise ValueError(f"位置发生变化 · {src}")
            exclusive_move(src, dst)
            undo = None
            try:
                after = signature(dst.lstat())
                if sha and after[:4] == stamp[:4]:
                    undo = Reverse(src, dst, after, old_parent, sha)
            finally:
                record(mode, src, dst, undo)
        return

    files = []
    total = 0
    pending = planned[::-1]
    seen = set()
    while pending:
        check(stop)
        src, dst, folder, stamp = pending.pop()
        report("统计", len(files), 0, str(src))
        files.append((src, dst, folder, stamp))
        if folder:
            ident = directory(src)
            if ident in seen:
                raise ValueError(f"重复目录 · {src}")
            seen.add(ident)
            for p in src.iterdir():
                check(stop)
                is_dir, sig = inspect_path(p)
                pending.append((p, child(dst, p.name), is_dir, sig))
        else:
            total += stamp[2]

    owned = {parent: parent_id}
    done = 0
    def tick(n):
        nonlocal done
        done += n
        report(stage, done, total * 2, str(dst))

    for src, dst, folder, stamp in files:
        check(stop)
        validate_chain(dst.parent)
        if directory(dst.parent) != owned[dst.parent] or inspect_path(src)[1] != stamp:
            raise ValueError(f"位置或内容已变化 · {src}")
        if folder:
            dst.mkdir()
            owned[dst] = directory(dst)
        else:
            stage = "复制"
            tick(0)
            with dst.open("xb") as out:
                sha, _ = digest(src, stop, tick, out, stamp)
                out.flush()
                os.fsync(out.fileno())
            stage = "回读"
            if digest(dst, stop, tick)[0] != sha:
                raise IOError(f"复制校验失败 · {dst}")
        if dst.parent == parent and not folder:
            record(mode, src, dst, None)
    for src, dst, folder, _ in planned:
        if folder:
            record(mode, src, dst, None)
