"""Exercise real Qt painting and scans on temporary data."""
import sys
import tempfile
import time
from pathlib import Path
from app import Window, application, Qt

app = application()
n = int(sys.argv[1]) if len(sys.argv)>1 else 10000
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    b = root / 'other'
    b.mkdir()
    for i in range(n):
        (root / f"photo-{i:06}.jpg").touch()
    w = Window(root,b)
    p = w.left
    w.show()
    def measure(name, task, count):
        start = time.perf_counter()
        task()
        while p.job:
            app.processEvents()
            time.sleep(.001)
        app.processEvents()
        assert len(p.model.rows)==count
        print(name, count, round((time.perf_counter()-start)*1000,1),'ms',flush=True)
    measure("initial", lambda:None,n+1)
    measure("reload",p.refresh,n+1)
    def scroll():
        bar=p.view.verticalScrollBar()
        for i in range(100):
            bar.setValue(bar.maximum()*i//99)
            app.processEvents()
            p.view.viewport().repaint()
    measure("100 scrolls",scroll,n+1)
    measure("sort",lambda:p.view.sortByColumn(1,Qt.DescendingOrder),n+1)
    p.search.setText("000.jpg")
    measure("search",p.find,n//1000)
    w.close()
