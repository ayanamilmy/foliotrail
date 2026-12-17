"""Local-only merge planner and exclusive, verified copy engine."""

import hashlib
import json
import os
import re
import shutil
import stat
import unicodedata
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path
from recovery import State, Partial, token, identity

LOG = ".foliotrail.jsonl"
BLOCK = 1024 * 1024
BAD = re.compile(r'[<>:"/\\|?*\x00-\x1f\ud800-\udfff]')
DEVICE = re.compile(
    r"^(CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(?:COM|LPT)[0-9¹²³]) *(\.|$)", re.I
)


class Cancelled(Exception):
    pass


def check(stop):
    if stop.is_set():
        raise Cancelled("已取消")


def linked(st):
    return stat.S_ISLNK(st.st_mode) or bool(getattr(st, "st_file_attributes", 0) & 1024)


def directory(path):
    st = path.lstat()
    if linked(st) or not stat.S_ISDIR(st.st_mode):
        raise ValueError(f"目录无效或为链接 · {path}")
    return st.st_dev, st.st_ino


def validate_chain(path):
    for p in [*reversed(path.parents), path]:
        directory(p)


def key(name):
    return unicodedata.normalize("NFC", name).casefold()


def safe_name(name):
    clean = BAD.sub("_", name).rstrip(" .") or "_"
    if DEVICE.match(clean):
        clean = "_" + clean
    while len(clean.encode()) > 230:
        clean = clean[:-1]
    return clean.rstrip(" .") or "_"


def child(parent, name):
    if name in ("", ".", "..") or safe_name(name) != name or Path(name).name != name:
        raise ValueError(f"不安全的路径 · {name}")
    return parent / name


def signature(st):
    return st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns


def digest(path, stop, progress, output=None, expected=None):
    st = path.lstat()
    if linked(st) or not stat.S_ISREG(st.st_mode):
        raise ValueError(f"非普通文件 · {path}")
    stamp = signature(st)
    if expected and stamp != expected:
        raise ValueError(f"预览后文件已变化 · {path}")
    h = hashlib.sha256()
    with path.open("rb") as src:
        # Windows can report different ctime values via handle and path.
        if signature(os.fstat(src.fileno()))[:4] != stamp[:4]:
            raise ValueError(f"文件被替换 · {path}")
        while True:
            check(stop)
            buf = src.read(BLOCK)
            if not buf:
                break
            h.update(buf)
            if output is not None and output.write(buf) != len(buf):
                raise IOError("写入不完整")
            progress(len(buf))
    if signature(path.lstat()) != stamp:
        raise ValueError(f"读取期间文件已变化 · {path}")
    return h.hexdigest(), stamp


@dataclass
class Item:
    rel: Path
    folder: bool
    origins: list
    flags: set = field(default_factory=set)
    sha: str = ""
    size: int = 0


@dataclass
class Plan:
    target: Path
    roots: list
    identity: tuple
    items: list = field(default_factory=list)
    skipped: list = field(default_factory=list)
    total: int = 0
    free: int = 0
    state: State = field(default_factory=State)
    resume: bool = False
    remaining: int = 0
    manifest: str = ""
    conflict: str = "保留两份"


def prepare(
    a, b, dest, stop, report, extra=(), state=None, resume=False, conflict="保留两份"
):
    check(stop)
    if not all(str(x).strip() for x in (a, b, dest)):
        raise ValueError("请填写两个来源与新目标")
    paths = [Path(x).expanduser() for x in (a, b, *extra, dest)]
    for p in paths:
        if (
            not p.is_absolute()
            or ".." in p.parts
            or str(p).startswith(("\\\\?\\", "\\\\.\\"))
        ):
            raise ValueError("请使用不含 .. 的本地绝对路径")
        if os.name == "nt" and any(safe_name(n) != n for n in p.parts[1:]):
            raise ValueError(f"路径含非法名称 · {p}")
    for p in paths[:-1] + [paths[-1].parent]:
        validate_chain(p)
    roots = [p.resolve(strict=True) for p in paths[:-1]]
    parent = paths[-1].parent.resolve(strict=True)
    target = child(parent, paths[-1].name)
    if os.path.lexists(target) and not resume:
        raise FileExistsError("目标已存在，请指定全新目录")
    if len({directory(p) for p in roots}) != len(roots):
        raise ValueError("请选择两个不同来源")
    for r in roots:
        if any(r.samefile(p) for p in [parent, *parent.parents]):
            raise ValueError("目标不能位于来源内")
    plan = Plan(
        target,
        roots,
        directory(parent),
        state=state or State(),
        resume=resume,
        conflict=conflict,
    )
    used = {Path(): {key(LOG): None}}
    groups = {}
    scanned = 0

    def tick(n):
        nonlocal scanned
        scanned += n
        report("扫描与计算 SHA-256", scanned, 0, str(src))

    for root in roots:
        stack = [(root, Path())]
        seen = set()
        while stack:
            check(stop)
            base, rel = stack.pop()
            ident = directory(base)
            if ident in seen:
                raise ValueError(f"重复目录 · {base}")
            seen.add(ident)
            names = []
            with os.scandir(base) as entries:
                for entry in entries:
                    check(stop)
                    names.append(entry.name)
            for raw in sorted(names):
                check(stop)
                src = base / raw
                st = src.lstat()
                folder = stat.S_ISDIR(st.st_mode)
                if linked(st) or not (folder or stat.S_ISREG(st.st_mode)):
                    plan.skipped.append(str(src))
                    continue
                tick(0)
                sha, stamp = ("", signature(st)) if folder else digest(src, stop, tick)
                clean = safe_name(raw)
                flags = set() if clean == raw else {"非法名或过长"}
                slots = used.setdefault(rel, {})
                peers = groups.setdefault((rel, key(clean)), [])
                match = None
                for other in peers:
                    reasons = set()
                    original = other.origins[0][0].name
                    if original != raw:
                        reasons.add(
                            "大小写或规范化"
                            if key(original) == key(raw)
                            else "改名冲突"
                        )
                    if folder != other.folder:
                        reasons.add("文件与目录")
                    elif not folder:
                        reasons.add("内容相同" if sha == other.sha else "同名不同内容")
                    flags.update(reasons)
                    other.flags.update(reasons)
                    if (
                        original == raw
                        and folder == other.folder
                        and sha == other.sha
                        and (folder or conflict != "相同也保留")
                    ):
                        match = other
                if match:
                    match.origins.append((src, stamp))
                    match.flags.update(flags)
                    item = match
                else:
                    name = clean
                    i = 1
                    while key(name) in slots:
                        i += 1
                        flags.add("自动改名")
                        suffix = "" if folder else Path(clean).suffix
                        stem = clean.removesuffix(suffix)
                        name = (
                            f"{stem[:50]} ({i}){suffix[:6]}"
                            if len(clean.encode()) > 210
                            else f"{stem} ({i}){suffix}"
                        )
                        name = safe_name(name)
                    if len(str(target / rel / name).encode("utf-16-le")) >= 520:
                        flags.add("Windows 长路径")
                    if flags and conflict == "遇冲突停止":
                        raise ValueError(f"预检发现冲突 · {src} · {sorted(flags)}")
                    item = Item(
                        child(rel, name),
                        folder,
                        [(src, stamp)],
                        flags,
                        sha,
                        0 if folder else st.st_size,
                    )
                    slots[key(name)] = item
                    peers.append(item)
                    plan.items.append(item)
                    plan.total += item.size
                if folder:
                    stack.append((src, item.rel))
    plan.free = shutil.disk_usage(parent).free
    plan.remaining = plan.total
    plan.manifest = token(
        roots,
        target,
        plan.identity,
        plan.skipped,
        [(i.rel, i.origins, i.sha, i.folder) for i in plan.items],
    )
    if resume:
        validate_resume(plan)
        for item in plan.items:
            dst = target / item.rel
            if not item.folder and os.path.lexists(dst):
                identity(dst)
                plan.remaining -= item.size
            elif not item.folder and dst.parent.is_dir():
                src, stamp = item.origins[0]
                prior = plan.state.get(
                    "part:" + token(src, stamp, dst, directory(dst.parent))
                )
                if prior:
                    import uuid

                    part = dst.with_name(".ft-" + uuid.UUID(prior[0]).hex + ".part")
                    if identity(part) == prior[1]:
                        plan.remaining -= min(item.size, part.stat().st_size)
    check(stop)
    return plan


def validate_resume(plan):
    root = plan.target
    validate_chain(root)
    expected = plan.state.get("merge:" + str(root))
    if not expected or expected != [
        plan.manifest,
        list(directory(root)),
        identity(root / LOG),
    ]:
        raise ValueError("没有匹配的本机断点或来源已变化，请重新预览到新目录")


def execute(plan, stop, report):
    """Caller obtains explicit confirmation for this exact plan."""
    root = plan.target
    check(stop)
    validate_chain(root.parent)
    if (
        directory(root.parent) != plan.identity
        or shutil.disk_usage(root.parent).free < plan.remaining
    ):
        raise ValueError("目标父目录变化或空间不足")
    if plan.resume:
        validate_resume(plan)
    else:
        root.mkdir()
    owned = {root: directory(root)}
    done = 0
    work = sum(i.size * (1 + len(i.origins)) for i in plan.items)
    with (root / LOG).open(
        "a" if plan.resume else "x", encoding="utf8", buffering=1
    ) as log:

        def record(event, **fields):
            log.write(
                json.dumps(
                    dict(
                        time=datetime.now().astimezone().isoformat(),
                        event=event,
                        **fields,
                    ),
                    ensure_ascii=True,
                    default=str,
                )
                + "\n"
            )

        plan.state.put(
            "merge:" + str(root), [plan.manifest, directory(root), identity(root / LOG)]
        )
        record("续传" if plan.resume else "开始", roots=plan.roots, bytes=plan.total)
        try:
            for path in plan.skipped:
                record("跳过链接或特殊文件", source=path)
            for item in plan.items:
                check(stop)
                dst = root
                for part in item.rel.parts:
                    if directory(dst) != owned[dst]:
                        raise ValueError(f"目标目录被替换 · {dst}")
                    dst = child(dst, part)
                if dst == root:
                    raise ValueError("空路径")
                record(
                    "创建",
                    path=item.rel,
                    sources=[p for p, _ in item.origins],
                    flags=sorted(item.flags),
                    sha256=item.sha,
                )
                if item.folder:
                    dkey = "dir:" + token(plan.manifest, dst)
                    if plan.resume and os.path.lexists(dst):
                        if plan.state.get(dkey) != list(directory(dst)):
                            raise ValueError(f"子目录归属不明 · {dst}")
                    else:
                        dst.mkdir()
                        plan.state.put(dkey, directory(dst))
                    owned[dst] = directory(dst)
                    continue

                def tick(n):
                    nonlocal done
                    done += n
                    report(stage, done, work, str(item.rel))

                def verify_source(src, stamp, output=None):
                    try:
                        validate_chain(src.parent)
                        result, _ = digest(src, stop, tick, output, stamp)
                        if result != item.sha:
                            raise ValueError("SHA-256 不一致")
                    except (ValueError, FileNotFoundError) as exc:
                        raise ValueError(
                            f"来源发生变化，请重新预览 · {src} · {exc}"
                        ) from exc

                stage = "复核去重来源"
                for src, stamp in item.origins[1:]:
                    verify_source(src, stamp)
                stage = "复制"
                tick(0)
                if plan.resume and os.path.lexists(dst):
                    identity(dst)
                    verify_source(*item.origins[0])
                    stage = "重验已有结果"
                    if digest(dst, stop, tick)[0] != item.sha:
                        raise IOError(f"已有结果发生变化 · {dst}")
                else:
                    with Partial(dst, *item.origins[0], plan.state) as out:
                        verify_source(*item.origins[0], out)
                        out.flush()
                        os.fsync(out.fileno())
                    stage = "回读校验"
                    sha, checked = digest(out.path, stop, tick)
                    if sha != item.sha:
                        raise IOError(f"校验失败 · {dst}")
                    check(stop)
                    out.publish(checked)
                record("已验证", path=item.rel, sha256=item.sha)
            record("完成")
            plan.state.drop("merge:" + str(root))
        except Exception as exc:
            record("取消" if isinstance(exc, Cancelled) else "错误", reason=str(exc))
            raise
