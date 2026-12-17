"""Local checkpoints live outside both trees. Files are published only after readback."""

import hashlib
import json
import os
import sqlite3
import uuid
from contextlib import contextmanager
from pathlib import Path


@contextmanager
def transaction(path):
    db = sqlite3.connect(path, timeout=10)
    try:
        with db:
            yield db
    finally:
        db.close()


class State:
    def __init__(self, path=None):
        self.path = path
        self.memory = {}
        if path:
            Path(path).parent.mkdir(parents=True, exist_ok=True)
            with self.connect() as db:
                db.execute("CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT)")

    def connect(self):
        return transaction(self.path)

    def get(self, key, default=None):
        if self.path:
            with self.connect() as db:
                row = db.execute("SELECT v FROM kv WHERE k=?", (key,)).fetchone()
            return json.loads(row[0]) if row else default
        return json.loads(self.memory[key]) if key in self.memory else default

    def put(self, key, value):
        raw = json.dumps(value, default=str)
        if self.path:
            with self.connect() as db:
                db.execute("INSERT OR REPLACE INTO kv VALUES(?,?)", (key, raw))
        else:
            self.memory[key] = raw

    def drop(self, key):
        if self.path:
            with self.connect() as db:
                db.execute("DELETE FROM kv WHERE k=?", (key,))
        else:
            self.memory.pop(key, None)


def token(*fields):
    return hashlib.sha256(
        json.dumps(fields, default=str, sort_keys=True).encode()
    ).hexdigest()


def identity(path):
    from merge import linked
    import stat

    s = path.lstat()
    if linked(s) or s.st_nlink != 1 or not stat.S_ISREG(s.st_mode):
        raise ValueError(f"文件不再独占或为链接 · {path}")
    return [s.st_dev, s.st_ino]


class Partial:
    """Consume a complete source stream, comparing the saved prefix before append."""

    def __init__(self, dst, src, stamp, state):
        from merge import directory

        self.state = state
        self.dst = dst
        self.parent = directory(dst.parent)
        self.key = "part:" + token(src, stamp, dst, self.parent)
        prior = state.get(self.key)
        if prior:
            tag, ident = prior
            self.path = dst.with_name(".ft-" + uuid.UUID(tag).hex + ".part")
            if not ident[1] or identity(self.path) != ident:
                raise ValueError(f"续传文件身份变化 · {self.path}")
            self.ident = ident
            self.offset = self.path.stat().st_size
            if self.offset > stamp[2]:
                raise ValueError("续传文件超长，已隔离")
            self.out = self.path.open("r+b")
        else:
            tag = uuid.uuid4().hex
            self.path = dst.with_name(".ft-" + tag + ".part")
            self.out = self.path.open("xb")
            try:
                self.ident = identity(self.path)
                state.put(self.key, [tag, self.ident])
            except Exception:
                self.out.close()
                raise
            self.offset = 0
        s = os.fstat(self.out.fileno())
        if [s.st_dev, s.st_ino] != self.ident or s.st_nlink != 1:
            self.out.close()
            raise ValueError("续传句柄身份变化")

    def write(self, data):
        n = min(len(data), self.offset)
        if n and self.out.read(n) != data[:n]:
            raise ValueError(f"续传前缀不符，已停止 · {self.path}")
        self.offset -= n
        return n + self.out.write(data[n:])

    def flush(self):
        self.out.flush()

    def fileno(self):
        return self.out.fileno()

    def __enter__(self):
        return self

    def __exit__(self, *args):
        self.out.close()

    def publish(self, checked):
        from operations import exclusive_move
        from merge import directory, signature, validate_chain

        validate_chain(self.dst.parent)
        if (
            directory(self.dst.parent) != self.parent
            or self.offset
            or identity(self.path) != self.ident
            or signature(self.path.lstat()) != checked
        ):
            raise ValueError("临时文件或父目录变化，已停止")
        exclusive_move(self.path, self.dst)
        self.state.drop(self.key)
