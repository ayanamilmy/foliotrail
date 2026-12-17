"""Exercise real Qt painting and scans on temporary data."""

import sys
import tempfile
import time
from pathlib import Path
from app import Window, application, Qt
import threading
from catalog import Catalog


def peak_mb():
    if sys.platform == "win32":
        import ctypes as c

        class Counters(c.Structure):
            _fields_ = [
                ("cb", c.c_ulong),
                ("faults", c.c_ulong),
                ("peak", c.c_size_t),
                ("rest", c.c_size_t * 7),
            ]

        data = Counters()
        assert c.windll.psapi.GetProcessMemoryInfo(
            c.c_void_p(-1), c.byref(data), c.sizeof(data)
        )
        return round(data.peak / 1048576, 1)
    import resource

    return round(
        resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        / (1048576 if sys.platform == "darwin" else 1024),
        1,
    )


app = application()
n = int(sys.argv[1]) if len(sys.argv) > 1 else 10000
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve() / "large"
    root.mkdir()
    b = root / "other"
    b.mkdir()
    for i in range(n):
        (root / f"photo-{i:06}.jpg").touch()
    w = Window(root, b)
    p = w.left
    w.show()

    def measure(name, task, count):
        start = time.perf_counter()
        last = start
        gaps = []
        task()
        while p.job:
            app.processEvents()
            t = time.perf_counter()
            gaps.append((t - last) * 1000)
            last = t
            time.sleep(0.001)
        app.processEvents()
        assert len(p.model.rows) == count
        print(
            name,
            count,
            round((time.perf_counter() - start) * 1000, 1),
            "ms",
            "max event loop gap",
            round(max(gaps, default=0), 1),
            "ms",
            "peak MB",
            peak_mb(),
            flush=True,
        )

    measure("initial", lambda: None, n + 1)
    measure("reload", p.refresh, n + 1)

    def scroll():
        bar = p.view.verticalScrollBar()
        for i in range(100):
            bar.setValue(bar.maximum() * i // 99)
            app.processEvents()
            p.view.viewport().repaint()

    measure("100 scrolls", scroll, n + 1)
    measure("sort", lambda: p.view.sortByColumn(1, Qt.DescendingOrder), n + 1)
    p.search.setText("000.jpg")
    measure("search", p.find, (n + 999) // 1000)
    w.close()
    db = Catalog(Path(tmp) / "meta.db")
    for i in range(2):
        t = time.perf_counter()
        result = db.update(root, threading.Event(), lambda *a: None)
        print(
            "Index",
            result[1:],
            round((time.perf_counter() - t) * 1000, 1),
            "ms",
            flush=True,
        )
    t = time.perf_counter()
    for i in range(20):
        assert len(db.search("000.jpg")) == min(1000, (n + 999) // 1000)
    print(
        "FTS",
        db.fts,
        "mean ms",
        round((time.perf_counter() - t) * 50, 2),
        "peak MB",
        peak_mb(),
    )
