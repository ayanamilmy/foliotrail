"""Build locally, without publishing. python build.py [destination]"""

import subprocess
import sys
from pathlib import Path


def main():
    root = Path(__file__).resolve().parent
    dest = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else root / "dist"
    output = dest / ("FolioTrail.app" if sys.platform == "darwin" else "FolioTrail")
    if output.exists():
        raise SystemExit(f"Choose an empty destination, already exists: {output}")
    work = root / "work" / "freeze" / sys.platform
    work.mkdir(exist_ok=True, parents=True)
    options = [
        "--name",
        "FolioTrail",
        "--onedir",
        "--windowed",
        "--noupx",
        "--specpath",
        str(work),
        "--workpath",
        str(work / "build"),
        "--distpath",
        str(dest),
        "--log-level",
        "WARN",
    ]
    if sys.platform == "win32":
        from PySide6.QtGui import QImage, QColor, QPainter
        from PySide6.QtCore import Qt

        ico = work / "FolioTrail.ico"
        art = QImage(128, 128, QImage.Format_ARGB32)
        art.fill(Qt.transparent)
        painter = QPainter(art)
        painter.setPen(Qt.NoPen)
        painter.setRenderHint(QPainter.Antialiasing)
        for color, x, y, w, h, r in [
            ("#0a776b", 3, 3, 122, 122, 28),
            ("#e2fbec", 29, 30, 71, 15, 6),
            ("#e2fbec", 29, 30, 15, 70, 6),
            ("#e2fbec", 30, 58, 49, 15, 6),
            ("#ffbc64", 84, 84, 16, 16, 7),
        ]:
            painter.setBrush(QColor(color))
            painter.drawRoundedRect(x, y, w, h, r, r)
        painter.end()
        if art.save(str(ico)):
            options.extend(["--icon", str(ico)])
        options += [
            "--hidden-import",
            "win32timezone",
            "--hidden-import",
            "win32com.shell.shell",
            "--hidden-import",
            "win32com.shell.shellcon",
        ]
    if sys.platform == "darwin":
        options += ["--osx-bundle-identifier", "org.foliotrail.desktop"]
    subprocess.run(
        [sys.executable, "-m", "PyInstaller", *options, "app.py"], cwd=root, check=True
    )


if __name__ == "__main__":
    main()
