"""SQLite metadata cache and independent read-only content verification."""

import json
import os
import sqlite3
import stat
import re
from collections import defaultdict
from datetime import datetime
from pathlib import Path

from merge import check, linked, directory, digest, signature, validate_chain, key
from recovery import token, transaction


def now():
    return datetime.now().astimezone().isoformat(timespec="seconds")


def locate(path):
    path = Path(path).absolute()
    validate_chain(path)
    return path, token(directory(path))


def inventory(root, stop, report, exclude=None):
    stack = [root]
    seen = set()
    n = 0
    while stack:
        check(stop)
        base = stack.pop()
        try:
            ident = directory(base)
            if ident in seen:
                raise ValueError("重复挂载目录")
            seen.add(ident)
            with os.scandir(base) as entries:
                for e in entries:
                    check(stop)
                    n += 1
                    path = base / e.name
                    if path == exclude:
                        continue
                    report("清点", n, 0, str(path))
                    try:
                        st = e.stat(follow_symlinks=False)
                        if linked(st) or not (
                            stat.S_ISDIR(st.st_mode) or stat.S_ISREG(st.st_mode)
                        ):
                            yield path, "未知", None, "链接或特殊文件"
                        elif stat.S_ISDIR(st.st_mode):
                            stack.append(path)
                            yield path, "目录", None, ""
                        else:
                            yield path, "文件", (st.st_size, st.st_mtime_ns), ""
                    except OSError as exc:
                        yield path, "不可读", None, str(exc)
        except (ValueError, OSError) as exc:
            yield base, "不可读", None, str(exc)


class Catalog:
    def __init__(self, dbpath):
        self.dbpath = dbpath
        with self.connect() as db:
            db.executescript("""
                PRAGMA journal_mode=WAL;
                CREATE TABLE IF NOT EXISTS disks(
                  id TEXT PRIMARY KEY, root TEXT, stamp TEXT, count INTEGER, issues INTEGER);
                CREATE TABLE IF NOT EXISTS entries(
                  disk TEXT, rel TEXT, norm TEXT, kind TEXT, size INTEGER, mtime INTEGER,
                  reason TEXT, UNIQUE(disk,rel));
                CREATE INDEX IF NOT EXISTS by_path ON entries(norm);
            """)
            try:
                db.executescript("""
                    CREATE VIRTUAL TABLE IF NOT EXISTS grams USING fts5(norm, tokenize='trigram');
                    CREATE TRIGGER IF NOT EXISTS add_gram AFTER INSERT ON entries BEGIN
                      INSERT INTO grams(rowid,norm) VALUES(new.rowid,new.norm);
                    END;
                    CREATE TRIGGER IF NOT EXISTS del_gram AFTER DELETE ON entries BEGIN
                      DELETE FROM grams WHERE rowid=old.rowid;
                    END;
                """)
                self.fts = True
            except sqlite3.OperationalError:
                self.fts = False

    def connect(self):
        return transaction(self.dbpath)

    def disks(self):
        with self.connect() as db:
            return db.execute("SELECT * FROM disks ORDER BY stamp DESC").fetchall()

    @staticmethod
    def status(disk):
        ident, name, *_ = disk
        try:
            return (
                "在线 · 索引待复核"
                if locate(name)[1] == ident
                else "身份变化 · 索引过期"
            )
        except (OSError, ValueError):
            return "离线 · 索引过期"

    def reconnect(self, ident, root):
        path, current = locate(root)
        if current != ident:
            raise ValueError("卷或目录身份不同，拒绝关联旧索引")
        with self.connect() as db:
            db.execute("UPDATE disks SET root=? WHERE id=?", (str(path), ident))

    def update(self, root, stop, report):
        path, ident = locate(root)
        excluded = Path(self.dbpath).resolve().parent
        if excluded == path.resolve():
            raise ValueError("不能索引应用数据目录本身")
        count = changes = issues = 0
        with self.connect() as db:
            db.execute("CREATE TEMP TABLE visited(rel TEXT PRIMARY KEY)")
            for p, kind, meta, reason in inventory(path, stop, report, excluded):
                rel = p.relative_to(path).as_posix()
                size, mtime = meta or (-1, 0)
                count += 1
                issues += int(bool(reason))
                db.execute("INSERT OR IGNORE INTO visited VALUES(?)", (rel,))
                cur = db.execute(
                    """
                    INSERT INTO entries VALUES(?,?,?,?,?,?,?) ON CONFLICT(disk,rel)
                    DO UPDATE SET kind=excluded.kind,size=excluded.size,mtime=excluded.mtime,
                    reason=excluded.reason WHERE (kind,size,mtime,reason) !=
                    (excluded.kind,excluded.size,excluded.mtime,excluded.reason)
                """,
                    (ident, rel, key(rel), kind, size, mtime, reason),
                )
                changes += cur.rowcount
            check(stop)
            if locate(path)[1] != ident:
                raise ValueError("扫描中卷身份变化，未更新")
            if not issues:
                changes += db.execute(
                    "DELETE FROM entries WHERE disk=? AND rel NOT IN (SELECT rel FROM visited)",
                    (ident,),
                ).rowcount
            else:
                db.execute(
                    """UPDATE entries SET kind='索引过期',reason='未能重新枚举'
                           WHERE disk=? AND rel NOT IN (SELECT rel FROM visited)""",
                    (ident,),
                )
            db.execute(
                "INSERT OR REPLACE INTO disks VALUES(?,?,?,?,?)",
                (ident, str(path), now(), count, issues),
            )
        return ident, count, changes, issues

    def search(self, query="", disk="", prefix=None, limit=1000, offset=0, stop=None):
        sql = "SELECT disk,root,rel,kind,size,reason,stamp FROM entries JOIN disks ON disk=id WHERE 1"
        params = []
        if disk:
            sql += " AND disk=?"
            params.append(disk)
        if prefix is not None:
            sql += " AND substr(rel,1,?)=? AND instr(substr(rel,?),'/')=0"
            params.extend([len(prefix), prefix, len(prefix) + 1])
        q = key(query)
        if self.fts and len(q) >= 3:
            sql += " AND entries.rowid IN (SELECT rowid FROM grams WHERE grams MATCH ?)"
            params.append('"' + q.replace('"', '""') + '"')
        elif q:
            sql += " AND instr(norm,?)>0"
            params.append(q)
        with self.connect() as db:
            if stop:
                db.set_progress_handler(lambda: int(stop.is_set()), 1000)
            return db.execute(
                sql + " ORDER BY norm LIMIT ? OFFSET ?", (*params, limit, offset)
            ).fetchall()


def verify(source, backups, stop, report, expected=None):
    """Never consult cached hashes for a backup claim. Require independent volumes."""
    roots = [Path(p).absolute() for p in [source, *backups]]
    expected = expected or {}
    rows = []
    maps = []
    faults = []
    identities = {}
    for i, root in enumerate(roots):
        check(stop)
        files = {}
        maps.append(files)
        try:
            ident = locate(root)[1]
            if expected.get(str(root), ident) != ident:
                raise ValueError("索引过期，卷或目录已替换")
            identities[root] = ident
            for p, kind, meta, reason in inventory(root, stop, report):
                if kind == "目录":
                    continue
                rel = p.relative_to(root).as_posix()
                if re.fullmatch(
                    r"\.ft-(?:undo-)?[a-f0-9]{32}\.(?:part|saved)", p.name, re.I
                ):
                    kind, reason = "未知", "隔离文件不计作副本"
                if reason:
                    faults.append([str(p), kind, reason])
                    if not i:
                        rows.append([rel, kind, "未知", reason, ""])
                    continue
                try:
                    validate_chain(p.parent)
                    sha, stamp = digest(
                        p, stop, lambda n: report("只读核验", len(files), 0, str(p))
                    )
                    files[rel] = (p, sha, stamp)
                except (ValueError, OSError) as exc:
                    faults.append([str(p), "不可读", str(exc)])
                    if not i:
                        rows.append([rel, "不可读", "未知", str(exc), ""])
        except (ValueError, OSError) as exc:
            faults.append(
                [
                    str(root),
                    "索引过期" if isinstance(exc, ValueError) else "未知",
                    str(exc),
                ]
            )

    candidates = defaultdict(list)
    originals = defaultdict(list)
    for i, files in enumerate(maps):
        root = roots[i]
        try:
            if locate(root)[1] != identities.get(root):
                raise ValueError("复核期间卷身份变化")
        except (ValueError, OSError) as exc:
            faults.append([str(root), "未知", str(exc)])
            files.clear()
            continue
        for rel, (path, sha, stamp) in list(files.items()):
            check(stop)
            try:
                validate_chain(path.parent)
                if signature(path.lstat()) != stamp:
                    raise ValueError("内容或身份改变")
                (candidates if i else originals)[sha].append((path, stamp))
            except (ValueError, OSError) as exc:
                faults.append([str(path), "未知", str(exc)])
                del files[rel]
                if not i:
                    rows.append([rel, "未知", "未知", str(exc), ""])
    for rel, (p, sha, stamp) in maps[0].items():
        check(stop)
        matches = [
            (q, s)
            for q, s in candidates[sha]
            if s[:2] != stamp[:2]
            and not q.is_relative_to(roots[0])
            and s[2] == stamp[2]
        ]
        remote = [q for q, s in matches if s[0] and stamp[0] and s[0] != stamp[0]]
        compare = [m[rel][1] for m in maps[1:] if rel in m]
        diff = (
            ("同路径相同" if sha in compare else "同路径不同")
            if compare
            else "仅来源路径"
        )
        if remote:
            status = "已验证异卷副本"
        elif matches:
            status = "同卷重复 · 非独立备份"
        elif faults or not backups:
            status = "未知"
        else:
            status = "对照集唯一"
        detail = str(remote[0] if remote else matches[0][0] if matches else "")
        if len(originals[sha]) > 1:
            detail += f"  来源内重复 ×{len(originals[sha])}"
        rows.append([rel, status, diff, detail, sha])
    for i, files in enumerate(maps[1:], 1):
        for rel, (p, sha, _) in files.items():
            if rel not in maps[0]:
                rows.append([rel, "仅对照路径", "仅对照路径", str(p), sha])
    return dict(
        time=now(),
        roots=list(map(str, roots)),
        errors=faults,
        rows=rows,
        verified=sum(r[1] == "已验证异卷副本" for r in rows),
        warning="逐文件读取时的核验记录。卷不同不代表物理设备不同。请勿据此自动清盘。",
    )


def export_report(path, data):
    with Path(path).open("x", encoding="utf8") as f:
        json.dump(data, f, ensure_ascii=False, indent=2)
