import os
import sys
import stat
import threading
import time
import uuid
from PySide6.QtCore import QUrl, QMimeData, QDir, QRectF, QPointF
from PySide6.QtGui import QDrag, QDesktopServices, QPen
from PySide6.QtWidgets import QInputDialog, QMenu, QStyle, QTreeWidget, QTreeWidgetItem
from operations import transfer, inspect_path, Reverse
import desk
from recovery import State
from PySide6.QtWidgets import QComboBox, QTableView
from pathlib import Path
from functools import lru_cache

from PySide6.QtCore import (
    Qt,
    QThread,
    Signal,
    QAbstractTableModel,
    QModelIndex,
    QTimer,
    QStandardPaths,
    QSize,
)
from PySide6.QtGui import QShortcut, QKeySequence, QColor, QPainter, QPixmap, QIcon
from PySide6.QtWidgets import (
    QApplication,
    QWidget,
    QVBoxLayout,
    QHBoxLayout,
    QPushButton,
    QLabel,
    QLineEdit,
    QTreeView,
    QHeaderView,
    QFileDialog,
    QDialog,
    QProgressBar,
    QMessageBox,
    QSplitter,
    QPlainTextEdit,
    QAbstractItemView,
    QCheckBox,
)
from merge import prepare, execute, check, linked, LOG, directory

STYLE = """
QWidget {background:#eff3f6;color:#20344b;font-size:13px}
QLabel {background:transparent}
QLabel#brand {font-size:21px;font-weight:700;color:#143047}
QLabel#muted {color:#566d81;font-size:12px}
QLabel#badge {color:#057361;background:#daf4ea;border-radius:6px;padding:6px;font-weight:700}
QWidget#card {background:white;border:1px solid #d3dfe5;border-radius:12px}
QWidget#card[active="true"] {border:1px solid #148579}
QWidget#tools {background:#fff;border-radius:9px}
QWidget#tools QPushButton {border:none;padding:8px 11px}
QLabel#section {font-size:14px;color:#173d51;font-weight:600}
QMenu {background:white;padding:5px}
QMenu::item {padding:6px 27px}
QMenu::item:selected {background:#d5eee8}
QLineEdit,QPlainTextEdit {background:#f7f9fb;border:1px solid #dce5eb;border-radius:6px;padding:6px;selection-background-color:#128477}
QLineEdit:focus,QTreeView:focus {border:1px solid #249889}
QPushButton {background:white;border:1px solid #d8e2e9;border-radius:6px;padding:6px 10px;font-weight:600}
QPushButton:hover {background:#e4f6f3;color:#067567}
QPushButton#go {background:#08796d;color:white;border:0;padding:9px 18px}
QPushButton#go:hover {background:#076359}
QPushButton:disabled {color:#91a2b0;background:#e5ebef}
QTreeView {background:white;alternate-background-color:#f8fafc;border:1px solid #e1e8ef;border-radius:6px;outline:none}
QTreeView::item {height:28px;padding:0 4px}
QTreeView::item:selected {background:#ccede7;color:#104e49}
QHeaderView::section {background:#edf3f6;color:#51697c;border:none;padding:7px;text-align:left;font-weight:600}
QProgressBar {border:none;background:#dce5eb;border-radius:3px}
QProgressBar::chunk {background:#0b9484;border-radius:3px}
QSplitter::handle {background:transparent}
QCheckBox {background:transparent}
"""


@lru_cache(maxsize=4096)
def size(n):
    for unit in ("B", "KiB", "MiB", "GiB", "TiB"):
        if n < 1024 or unit == "TiB":
            return f"{n:,.0f} B" if unit == "B" else f"{n:,.1f} {unit}"
        n /= 1024


def label(title, style="muted"):
    w = QLabel(title)
    w.setTextFormat(Qt.PlainText)
    w.setObjectName(style)
    return w


def button(title, fn, primary=False):
    w = QPushButton(title)
    w.setAutoDefault(False)
    w.clicked.connect(lambda: fn())
    if primary:
        w.setObjectName("go")
    return w


def row(layout, *controls):
    h = QHBoxLayout()
    h.setSpacing(6)
    for w in controls:
        if isinstance(w, int):
            h.addStretch(w)
        else:
            h.addWidget(w)
    layout.addLayout(h)
    return h


def glyph(name):
    pix = QPixmap(40, 40)
    pix.fill(Qt.transparent)
    p = QPainter(pix)
    p.setRenderHint(QPainter.Antialiasing)
    p.scale(2, 2)
    p.setPen(QPen(QColor("#16786f"), 1.55, Qt.SolidLine, Qt.RoundCap, Qt.RoundJoin))

    def line(*points):
        p.drawPolyline([QPointF(*xy) for xy in points])

    if name == "复制":
        p.drawRoundedRect(QRectF(7, 7, 10, 11), 2, 2)
        line((4, 13), (2, 13), (2, 2), (12, 2), (12, 4))
    elif name == "新建":
        line((8, 16), (2, 16), (2, 4), (8, 4), (10, 6), (18, 6), (18, 9))
        line((14, 11), (14, 18))
        line((10.5, 14.5), (17.5, 14.5))
    elif name == "剪切":
        for y in (5, 15):
            p.drawEllipse(QPointF(5, y), 2.6, 2.6)
            line((7, y + 1 if y == 5 else y - 1), (17, 18 - y if y == 15 else 17))
    elif name == "粘贴":
        line((6, 4), (3, 4), (3, 18), (17, 18), (17, 4), (14, 4))
        p.drawRoundedRect(QRectF(6, 2, 8, 4), 1, 1)
        line((7, 10), (13, 10))
        line((7, 14), (11, 14))
    elif name == "重命名":
        line((3, 17), (4, 13), (14, 3), (17, 6), (7, 16), (3, 17))
        line((12, 5), (15, 8))
        line((11, 17), (18, 17))
    elif name == "历史":
        p.drawArc(QRectF(2, 2, 16, 16), 155 * 16, -300 * 16)
        line((1, 3), (2, 8), (6, 6))
        line((10, 6), (10, 10), (13, 12))
    else:
        line((2, 10), (16, 10))
        line((11, 5), (16, 10), (11, 15))
        if name == "复制到对侧":
            line((3, 5), (3, 15))
        else:
            line((18, 3), (18, 17))
    p.end()
    return QIcon(pix)


def icon(folder, color="#7796ae"):
    pix = QPixmap(40, 40)
    pix.fill(Qt.transparent)
    p = QPainter(pix)
    p.setRenderHint(QPainter.Antialiasing)
    p.setPen(Qt.NoPen)
    if folder:
        p.setBrush(QColor("#d89531"))
        p.drawRoundedRect(2, 5, 17, 16, 3, 3)
        p.drawRoundedRect(2, 10, 36, 24, 4, 4)
        p.setBrush(QColor("#ffc268"))
        p.drawRoundedRect(2, 14, 36, 20, 4, 4)
    else:
        p.setBrush(QColor(color))
        p.drawRoundedRect(7, 3, 26, 34, 4, 4)
        for y in (13, 20, 27):
            p.fillRect(13, y, 14, 2, QColor("white"))
    p.end()
    return QIcon(pix)


class Control(threading.Event):
    def __init__(self):
        super().__init__()
        self.paused = False

    def is_set(self):
        while self.paused and not super().is_set():
            self.wait(0.1)
        return super().is_set()


def pause(job, btn):
    if job:
        job.stop.paused = not job.stop.paused
        btn.setText("继续" if job.stop.paused else "暂停")


class Job(QThread):
    recorded = Signal(object)
    progress = Signal(object)
    result = Signal(object, str)
    batch = Signal(object)

    def __init__(self, task):
        super().__init__(QApplication.instance())
        self.task = task
        self.stop = Control()
        self.last = 0
        self.finished.connect(self.deleteLater)

    def report(self, *data):
        now = time.monotonic()
        if now - self.last > 0.065:
            self.progress.emit(data)
            self.last = now

    def run(self):
        try:
            self.result.emit(self.task(self), "")
        except Exception as exc:
            self.result.emit(None, str(exc) or repr(exc))


def scan(job, root, query, show_hidden=True, narrow=""):
    directory(root)
    pending = [root]
    errors = []
    batch = []
    count = 0
    while pending:
        check(job.stop)
        base = pending.pop()
        try:
            directory(base)
            with os.scandir(base) as entries:
                for e in entries:
                    check(job.stop)
                    count += 1
                    job.report(count)
                    try:
                        st = e.stat(follow_symlinks=False)
                    except OSError as ex:
                        errors.append(str(ex))
                        continue
                    if not show_hidden and (
                        e.name.startswith(".")
                        or getattr(st, "st_file_attributes", 0) & 2
                    ):
                        continue
                    isdir = stat.S_ISDIR(st.st_mode) and not linked(st)
                    path = Path(e.path)
                    if query and isdir:
                        pending.append(path)
                    if narrow not in e.name.casefold() or (
                        query and query.casefold() not in e.name.casefold()
                    ):
                        continue
                    name = str(path.relative_to(root)) if query else e.name
                    batch.append(
                        (
                            name,
                            -1 if isdir else st.st_size,
                            st.st_mtime,
                            path,
                            linked(st),
                        )
                    )
                    if len(batch) == 512:
                        job.batch.emit(batch)
                        batch = []
        except OSError as ex:
            if base == root:
                raise
            errors.append(str(ex))
    if batch:
        job.batch.emit(batch)
    return errors


@lru_cache(maxsize=4096)
def modified(minute):
    return time.strftime("%Y-%m-%d %H:%M", time.localtime(minute * 60))


DISPLAY, DECORATION, TOOLTIP = (
    int(r) for r in (Qt.DisplayRole, Qt.DecorationRole, Qt.ToolTipRole)
)
FILE_ROLES = {DISPLAY, DECORATION, TOOLTIP}


class Rows(QAbstractTableModel):
    def __init__(self, headers):
        super().__init__()
        self.headers = headers
        self.rows = []
        self.icons = [icon(False), icon(True)]
        self.types = {}
        for color, types in [
            ("#0e9583", "xls xlsx csv md txt"),
            ("#427fce", "doc docx py js json"),
            ("#9564b9", "png jpg jpeg webp gif svg"),
            ("#ce6058", "pdf ppt pptx"),
            ("#c28a43", "zip 7z tar rar"),
            ("#46889f", "mov mp4 mp3 wav"),
        ]:
            art = icon(False, color)
            self.types.update({"." + t: art for t in types.split()})

    def columnCount(self, parent=QModelIndex()):
        return len(self.headers)

    def flags(self, index):
        if not index.isValid():
            return Qt.ItemIsDropEnabled
        return (
            Qt.ItemIsEnabled
            | Qt.ItemIsSelectable
            | Qt.ItemIsDragEnabled
            | Qt.ItemIsDropEnabled
        )

    def rowCount(self, parent=QModelIndex()):
        return 0 if parent.isValid() else len(self.rows)

    def headerData(self, section, orientation, role):
        if role == Qt.DisplayRole and orientation == Qt.Horizontal:
            return self.headers[section]

    def replace(self, rows):
        self.beginResetModel()
        self.rows = rows
        self.endResetModel()

    def append(self, rows):
        n = len(self.rows)
        self.beginInsertRows(QModelIndex(), n, n + len(rows) - 1)
        self.rows.extend(rows)
        self.endInsertRows()

    def data(self, index, role):
        if role not in FILE_ROLES:
            return None
        entry = self.rows[index.row()]
        c = index.column()
        if role == DECORATION and c == 0:
            return (
                self.icons[1]
                if entry[1] == -1
                else self.types.get(entry[3].suffix.lower(), self.icons[0])
            )
        if role == TOOLTIP:
            return str(entry[3])
        if role == DISPLAY:
            if c == 0:
                return ("↗ " if entry[4] else "") + entry[0]
            if c == 1:
                return "—" if entry[1] == -1 else size(entry[1])
            try:
                return modified(int(entry[2] // 60))
            except (ValueError, OSError, OverflowError):
                return "—"

    def sort(self, col, order):
        if self.rows and col >= 0:
            data = sorted(
                self.rows,
                key=lambda r: r[0].casefold() if col == 0 else r[col],
                reverse=order == Qt.DescendingOrder,
            )
            self.replace(sorted(data, key=lambda r: r[1] != -1))


class FileView(QTableView):
    dropped = Signal(list, bool)

    def __init__(self):
        super().__init__()
        self.verticalHeader().hide()
        self.horizontalHeader().setDefaultAlignment(Qt.AlignLeft | Qt.AlignVCenter)
        self.verticalHeader().setDefaultSectionSize(28)
        self.setShowGrid(False)
        self.setWordWrap(False)
        self.setEditTriggers(QAbstractItemView.NoEditTriggers)
        self.setSelectionMode(QAbstractItemView.ExtendedSelection)
        self.setDragEnabled(True)
        self.setAcceptDrops(True)
        self.setDragDropMode(QAbstractItemView.DragDrop)
        self.setDefaultDropAction(Qt.CopyAction)

    def header(self):
        return self.horizontalHeader()

    def paths(self):
        return [
            self.model().rows[i.row()][3] for i in self.selectionModel().selectedRows()
        ]

    def startDrag(self, actions):
        drag = QDrag(self)
        mime = QMimeData()
        mime.setUrls([QUrl.fromLocalFile(str(p)) for p in self.paths()])
        drag.setMimeData(mime)
        drag.exec(Qt.CopyAction)

    def dragEnterEvent(self, event):
        if event.source() is not self and event.mimeData().hasUrls():
            event.setDropAction(Qt.CopyAction)
            event.accept()

    def dragMoveEvent(self, event):
        self.dragEnterEvent(event)

    def dropEvent(self, event):
        urls = event.mimeData().urls()
        if event.source() is self or not urls or not all(u.isLocalFile() for u in urls):
            event.ignore()
            return
        move = isinstance(event.source(), FileView) and bool(
            event.modifiers() & Qt.ShiftModifier
        )
        event.setDropAction(Qt.CopyAction)
        event.accept()
        paths = [Path(u.toLocalFile()) for u in urls]
        self.dropped.emit(paths, move)


def table(model, widths, files=False):
    view = FileView() if files else QTreeView()
    view.setModel(model)
    if not files:
        view.setUniformRowHeights(True)
        view.setRootIsDecorated(False)
    view.setAlternatingRowColors(True)
    view.setIconSize(QSize(17, 17))
    view.setSelectionBehavior(QAbstractItemView.SelectRows)
    view.header().setStretchLastSection(False)
    view.header().setSectionResizeMode(0, QHeaderView.Stretch)
    for i, width in enumerate(widths, 1):
        view.setColumnWidth(i, width)
    return view


class Pane(QWidget, desk.Tabs):
    def __init__(self, tag, start):
        super().__init__()
        self.setObjectName("card")
        self.setAttribute(Qt.WA_StyledBackground)
        self.history = []
        self.pos = -1
        self.job = None
        self.root = start
        v = QVBoxLayout(self)
        self.path = QLineEdit()
        self.path.returnPressed.connect(
            lambda: self.go(Path(self.path.text()).expanduser())
        )
        self.back = button("←", lambda: self.travel(-1))
        self.forward = button("→", lambda: self.travel(1))
        self.tag = tag
        self.heading = label("", "section")
        self.home = button("主目录", lambda: self.go(Path.home()))
        self.home.setIcon(self.style().standardIcon(QStyle.SP_DirHomeIcon))
        self.heading.setMinimumWidth(0)
        row(
            v,
            label(" " + tag + " ", "badge"),
            self.heading,
            1,
            self.home,
            button("位置 ▾", self.places),
            button("同另一栏", lambda: self.go(self.window().other(self).root)),
        )
        self.init_tabs(v)
        self.path.setAccessibleName(tag + " 栏地址")
        row(
            v,
            self.back,
            self.forward,
            button("↑", lambda: self.go(self.root.parent)),
            self.path,
            button("…", self.choose),
        )
        self.search = QLineEdit()
        self.search.setPlaceholderText("递归搜索文件名   ·   回车开始")
        self.search.returnPressed.connect(self.find)
        self.search.setClearButtonEnabled(True)
        self.search.textEdited.connect(lambda s: None if s else self.refresh())
        self.cancel = button("停止", self.stop)
        self.search.setAccessibleName(tag + " 栏递归搜索")
        self.search.setPlaceholderText("搜索子目录 ↵")
        self.quick.setMinimumWidth(65)
        row(
            v,
            self.search,
            self.quick,
            self.hidden,
            self.cancel,
            button("刷新", self.refresh),
        )
        self.model = Rows(["名称", "大小", "修改时间"])
        self.view = table(self.model, [90, 147], True)
        self.view.setAccessibleName(tag + " 栏文件列表")
        self.view.dropped.connect(self.receive)
        self.view.setToolTip("拖到另一栏当前目录复制，按住 Shift 拖动移动")
        self.view.setContextMenuPolicy(Qt.CustomContextMenu)
        self.view.customContextMenuRequested.connect(self.context)
        for key, action in [
            ("Ctrl+C", "复制"),
            ("Ctrl+X", "剪切"),
            ("Ctrl+V", "粘贴"),
            ("Space", "快速预览"),
            ("Alt+Return", "属性"),
            ("Delete", "回收站"),
            ("Ctrl+M", "批量改名"),
            ("F2", "重命名"),
            ("Ctrl+Shift+N", "新建"),
            ("F6", "移动到对侧"),
            ("Ctrl+Right", "复制到对侧"),
            ("Ctrl+Left", "复制到对侧"),
        ]:
            shortcut = QShortcut(QKeySequence(key), self.view)
            shortcut.setContext(Qt.WidgetShortcut)
            shortcut.activated.connect(lambda op=action: self.window().action(op, self))
        self.view.setSortingEnabled(True)
        self.view.sortByColumn(0, Qt.AscendingOrder)
        self.view.activated.connect(self.enter)
        v.addWidget(self.view)
        self.status = label("")
        self.status.setMinimumWidth(0)
        self.status.setWordWrap(True)
        self.selection = label("")
        self.view.selectionModel().selectionChanged.connect(self.selected)
        row(v, self.status, 1, self.selection)
        for seq, fn in [
            ("Alt+Left", lambda: self.travel(-1)),
            ("Alt+Right", lambda: self.travel(1)),
            ("Alt+Up", lambda: self.go(self.root.parent)),
            ("F5", self.refresh),
            ("Ctrl+L", self.focus_path),
            ("Ctrl+F", self.search.setFocus),
            ("Esc", self.stop),
        ]:
            shortcut = QShortcut(QKeySequence(seq), self)
            shortcut.setContext(Qt.WidgetWithChildrenShortcut)
            shortcut.activated.connect(fn)
        QShortcut(
            QKeySequence("Backspace"),
            self.view,
            activated=lambda: self.go(self.root.parent),
        )
        self.go(start)

    def selected(self):
        n = len(self.view.selectionModel().selectedRows())
        self.selection.setText(f"已选 {n:,} 项" if n else "")

    def places(self):
        menu = QMenu(self)
        for loc in (
            QStandardPaths.DesktopLocation,
            QStandardPaths.DocumentsLocation,
            QStandardPaths.DownloadLocation,
            QStandardPaths.PicturesLocation,
        ):
            path = QStandardPaths.writableLocation(loc)
            if path:
                menu.addAction(
                    QStandardPaths.displayName(loc), lambda p=path: self.go(Path(p))
                )
        menu.addSeparator()
        for drive in QDir.drives():
            path = drive.absoluteFilePath()
            menu.addAction(path, lambda p=path: self.go(Path(p)))
        menu.addSeparator()
        for path in list(self.root.parents)[:10]:
            menu.addAction(str(path), lambda p=path: self.go(p))
        anchor = self.sender()
        menu.exec(anchor.mapToGlobal(anchor.rect().bottomLeft()))
        menu.deleteLater()

    def receive(self, paths, move):
        self.view.setFocus()
        self.window().send(paths, self.root, "移动" if move else "复制")

    def context(self, point):
        menu = QMenu(self)
        for name in (
            "打开",
            "打开方式",
            "快速预览",
            "属性",
            "新建",
            "重命名",
            "批量改名",
            "复制",
            "剪切",
            "粘贴",
            "复制到对侧",
            "移动到对侧",
            "回收站",
        ):
            menu.addAction(name)
        choice = menu.exec(self.view.viewport().mapToGlobal(point))
        if choice:
            self.window().action(choice.text(), self)
        menu.deleteLater()

    def focus_path(self):
        self.path.setFocus()
        self.path.selectAll()

    def choose(self):
        p = QFileDialog.getExistingDirectory(self, "打开目录", str(self.root))
        if p:
            self.go(Path(p))

    def enter(self, index):
        item = self.model.rows[index.row()]
        if item[1] == -1:
            self.go(item[3])
        else:
            try:
                p = item[3]
                if item[4] or not p.is_file() or linked(p.lstat()):
                    raise ValueError("无法打开链接或非普通文件")
                if not QDesktopServices.openUrl(QUrl.fromLocalFile(str(p))):
                    raise ValueError("系统未能打开该文件，请检查默认应用")
            except (OSError, ValueError) as exc:
                self.status.setText(str(exc))

    def travel(self, delta):
        if 0 <= self.pos + delta < len(self.history):
            self.pos += delta
            self.go(self.history[self.pos], False)

    def go(self, path, record=True):
        path = path.absolute()
        if record and (self.pos < 0 or path != self.root):
            self.history[self.pos + 1 :] = [path]
            self.pos += 1
        self.root = path
        self.remember()
        self.heading.setText((path.name or str(path))[:36])
        self.heading.setToolTip(str(path))
        self.selection.clear()
        self.back.setEnabled(self.pos > 0)
        self.forward.setEnabled(self.pos + 1 < len(self.history))
        self.refresh()

    def refresh(self):
        with desk.QSignalBlocker(self.quick):
            self.quick.clear()
        self.path.setText(str(self.root))
        self.search.clear()
        self.find()

    def stop(self):
        if self.job:
            self.job.stop.set()
        elif hasattr(self.window(), "stop_operation"):
            self.window().stop_operation()

    def find(self):
        if self.job:
            self.job.stop.set()
        root, query = self.root, self.search.text()
        self.model.replace([])
        self.status.setText("正在读取…")
        self.cancel.setEnabled(True)
        hidden, narrow = self.hidden.isChecked(), self.quick.text().casefold()
        job = self.job = Job(lambda j: scan(j, root, query, hidden, narrow))
        job.batch.connect(self.add_rows)
        job.result.connect(self.task_done)
        job.progress.connect(self.progress)
        job.start()

    def add_rows(self, batch):
        if self.sender() is self.job:
            self.model.append(batch)

    def progress(self, data):
        if self.sender() is self.job:
            self.status.setText(f"已扫描 {data[0]:,} 项")

    def task_done(self, errors, error):
        if self.sender() is not self.job:
            return
        self.job = None
        self.cancel.setEnabled(False)
        header = self.view.header()
        self.model.sort(header.sortIndicatorSection(), header.sortIndicatorOrder())
        count = len(self.model.rows)
        if count:
            self.view.setCurrentIndex(self.model.index(0, 0))
        msg = (
            f"{count:,} 项"
            if count
            else ("无匹配结果" if self.search.text() or self.quick.text() else "空目录")
        )
        if errors:
            msg += f"  ·  {len(errors)} 项无法读取"
        self.status.setToolTip("\n".join((errors or [])[:20]))
        self.selected()
        self.status.setText(error or msg)


class Preview(Rows):
    def data(self, index, role):
        item = self.rows[index.row()]
        c = index.column()
        origins = [str(p) for p, _ in item.origins]
        if role == Qt.ToolTipRole:
            return "\n".join([str(item.rel), *origins, *sorted(item.flags), item.sha])
        if role == Qt.DecorationRole and not c:
            return self.icons[item.folder]
        if role == Qt.ForegroundRole and c == 2 and item.flags:
            return QColor("#a25611")
        if role == Qt.DisplayRole:
            return (
                str(item.rel) if self.global_view else item.rel.name,
                "目录" if item.folder else size(item.size),
                " · ".join(sorted(item.flags)) or "原名保留",
                "  |  ".join(origins),
            )[c]


class MergeDialog(QDialog):
    def __init__(self, parent, a, b):
        super().__init__(parent)
        self.setWindowTitle("FolioTrail   /   安全合并")
        self.resize(990, 720)
        self.job = self.plan = None
        self.location = Path()
        v = QVBoxLayout(self)
        row(
            v,
            label("安全合并", "brand"),
            1,
            label("仅复制  /  不覆盖  /  SHA-256 回读校验", "badge"),
        )
        self.fields = []
        self.pickers = []
        for i, (title, value) in enumerate(
            [("来源 A", a), ("来源 B", b), ("新目标", "")]
        ):
            edit = QLineEdit(str(value))
            edit.setPlaceholderText("选择已有父目录，再填写新的目录名称")
            edit.textChanged.connect(self.invalidate)
            pick = button(
                "选父目录" if i == 2 else "选择目录", lambda n=i: self.pick(n)
            )
            self.fields.append(edit)
            self.pickers.append(pick)
            row(v, label(title), edit, pick)
        self.preview = button("生成预览", self.build, True)
        self.extra = QPlainTextEdit()
        self.extra.setPlaceholderText("附加来源，每行一个绝对路径")
        self.extra.setFixedHeight(66)
        self.extra.hide()
        self.extra.textChanged.connect(self.invalidate)
        self.policy = QComboBox()
        self.policy.addItems(["保留两份", "相同也保留", "遇冲突停止"])
        self.policy.currentIndexChanged.connect(self.invalidate)
        self.resume = QCheckBox("续传上次目标")
        self.resume.toggled.connect(self.invalidate)
        more = button("＋ 来源", self.more)
        last = button("载入上次任务", self.load_task)
        self.pause = button("暂停", lambda: pause(self.job, self.pause))
        self.pause.setEnabled(False)
        self.pickers.extend([self.extra, self.policy, self.resume, more, last])
        row(v, more, self.policy, self.resume, last, 1, self.pause)
        v.addWidget(self.extra)
        self.cancel = button("取消任务", self.stop)
        self.cancel.setEnabled(False)
        self.summary = label("同路径同内容合并，其他版本自动改名。链接和特殊文件跳过。")
        self.summary.setWordWrap(True)
        row(v, self.preview, self.cancel, self.summary).setStretch(2, 1)
        self.bar = QProgressBar()
        self.bar.setFixedHeight(6)
        self.bar.setTextVisible(False)
        v.addWidget(self.bar)
        self.up = button("↑ 上一级", self.ascend)
        self.crumb = label("结果树  /  等待预览")
        self.crumb.setMinimumWidth(0)
        self.filter = QCheckBox("仅看冲突与改名（全部层级）")
        self.filter.toggled.connect(self.show_tree)
        row(v, self.up, self.crumb, 1, self.filter)
        self.model = Preview(["结果路径", "大小", "处理方式", "完整来源路径"])
        self.view = table(self.model, [93, 225, 290])
        self.view.activated.connect(self.descend)
        v.addWidget(self.view, 1)
        self.log = QPlainTextEdit()
        self.log.setReadOnly(True)
        self.log.setMaximumHeight(105)
        self.log.setPlaceholderText("操作时间线   ·   双击目录进入，选中条目查看详情")
        self.log.setMaximumBlockCount(500)
        self.view.selectionModel().currentChanged.connect(self.detail)
        v.addWidget(self.log)
        self.copy = button("确认并复制…", self.confirm, True)
        self.copy.setEnabled(False)
        self.reveal = button("在右栏查看结果", self.open_result)
        self.reveal.hide()
        row(
            v,
            label("中断后可重新预览续传。隔离文件以 .part 结尾。"),
            1,
            self.reveal,
            button("关闭", self.reject),
            self.copy,
        )

    def more(self):
        self.extra.show()
        p = QFileDialog.getExistingDirectory(self, "增加来源")
        if p:
            self.extra.appendPlainText(p)

    def load_task(self):
        saved = self.parentWidget().state.get("last_merge")
        if not saved:
            self.note("未找到本机合并任务")
            return
        paths, extra, policy = saved
        for edit, p in zip(self.fields, paths):
            edit.setText(p)
        self.extra.setPlainText(extra)
        self.extra.setVisible(bool(extra))
        self.policy.setCurrentText(policy)
        self.resume.setChecked(True)

    def open_result(self):
        self.parentWidget().right.go(self.plan.target)
        self.accept()

    def detail(self, idx, previous):
        if idx.isValid():
            self.note(self.model.data(idx, Qt.ToolTipRole))

    def note(self, text):
        self.log.appendPlainText(time.strftime("%H:%M:%S  ") + text)

    def invalidate(self):
        self.plan = None
        self.reveal.hide()
        self.copy.setEnabled(False)
        self.model.replace([])
        self.summary.setText("路径已更改，请重新预览")
        self.crumb.setText("结果树")
        self.bar.setRange(0, 100)
        self.bar.setValue(0)

    def pick(self, i):
        p = QFileDialog.getExistingDirectory(self, "选择目录", self.fields[i].text())
        if p:
            self.fields[i].setText(
                str(Path(p) / "FolioTrail 合并" if i == 2 else Path(p))
            )

    def ascend(self):
        self.location = self.location.parent
        self.filter.setChecked(False)
        self.show_tree()

    def descend(self, index):
        item = self.model.rows[index.row()]
        if item.folder:
            self.location = item.rel
            self.filter.setChecked(False)
            self.show_tree()

    def show_tree(self):
        if self.plan is None:
            return
        only = self.filter.isChecked()
        self.model.global_view = only
        self.crumb.setText(
            "全部冲突与改名" if only else "结果树  /  " + str(self.location)[-44:]
        )
        self.crumb.setToolTip(str(self.location))
        self.model.replace(
            self.conflicts if only else self.children.get(self.location, [])
        )

    def build(self):
        self.invalidate()
        paths = [e.text() for e in self.fields]
        extra = [p for p in self.extra.toPlainText().splitlines() if p.strip()]
        opts = (
            extra,
            self.parentWidget().state,
            self.resume.isChecked(),
            self.policy.currentText(),
        )
        self.run_task(False, lambda j: prepare(*paths, j.stop, j.report, *opts))

    def confirm(self):
        plan = self.plan
        if plan is None or self.job:
            return
        msg = QMessageBox(self)
        msg.setTextFormat(Qt.PlainText)
        msg.setWindowTitle("确认重新校验并续传" if plan.resume else "确认创建新目录")
        msg.setText(
            f"复制 {self.files} 个文件（{size(plan.total)}）至\n{plan.target}\n\n"
            f"跳过 {len(plan.skipped)} 项。取消会留下部分文件。\n确认按当前预览执行？"
        )
        msg.setStandardButtons(QMessageBox.Yes | QMessageBox.No)
        msg.button(QMessageBox.Yes).setText("确认复制")
        msg.button(QMessageBox.No).setText("取消")
        msg.setDefaultButton(QMessageBox.No)
        if msg.exec() == QMessageBox.Yes:
            self.parentWidget().state.put(
                "last_merge",
                [
                    [e.text() for e in self.fields],
                    self.extra.toPlainText(),
                    self.policy.currentText(),
                ],
            )
            self.run_task(True, lambda j: execute(plan, j.stop, j.report))

    def run_task(self, copying, task):
        self.pause.setEnabled(True)
        self.pause.setText("暂停")
        self.copying = copying
        self.copy.setEnabled(False)
        for w in self.fields + self.pickers + [self.preview]:
            w.setEnabled(False)
        self.cancel.setEnabled(True)
        self.bar.setRange(0, 0)
        self.note(
            "开始复制，日志位置 " + str(self.plan.target / LOG)
            if copying
            else "开始扫描来源"
        )
        self.job = Job(task)
        self.job.progress.connect(self.update_progress)
        self.job.result.connect(self.task_done)
        self.job.start()

    def update_progress(self, data):
        stage, n, total, path = data
        if total:
            self.bar.setRange(0, 1000)
            self.bar.setValue(int(n * 1000 / total))
        self.summary.setText(
            f"{stage}   {size(n)}"
            + (f" / {size(total)}" if total else "")
            + "   "
            + path[-42:]
        )

    def task_done(self, plan, error):
        self.pause.setEnabled(False)
        if self.copying:
            self.parentWidget().note(
                "合并   " + str(self.plan.target) + "   " + (error or "完成并校验")
            )
        self.job = None
        self.cancel.setEnabled(False)
        for w in self.fields + self.pickers + [self.preview]:
            w.setEnabled(True)
        self.bar.setRange(0, 100)
        self.bar.setValue(0 if error else 100)
        if error:
            self.summary.setText("任务停止，请查看下方日志")
            self.note(error)
        elif self.copying:
            self.summary.setText(f"完成   ·   {self.files} 个文件已校验")
            self.note("复制和校验完成 " + str(self.plan.target))
            self.reveal.show()
        else:
            self.plan = plan
            self.children = {}
            self.conflicts = []
            self.files = 0
            for item in plan.items:
                self.children.setdefault(item.rel.parent, []).append(item)
                self.files += int(not item.folder)
                if item.flags:
                    self.conflicts.append(item)
            self.location = Path()
            self.show_tree()
            enough = plan.free >= plan.remaining
            self.copy.setEnabled(enough)
            summary = (
                f"{self.files:,} 文件  ·  需 {size(plan.remaining)}  /  可用 {size(plan.free)}  ·  "
                f"{len(self.conflicts)} 项冲突或改名  ·  跳过 {len(plan.skipped)} 项"
            )
            self.summary.setText(summary)
            self.note(summary if enough else "空间不足，请更换目标")
            for p in plan.skipped[:30]:
                self.note("跳过 " + p)

    def stop(self):
        if self.job:
            self.job.stop.set()
            self.note("已请求取消，等待当前 I/O 完成")

    def reject(self):
        if self.job:
            self.stop()
        else:
            super().reject()


class Window(QWidget):
    def __init__(self, a, b, profile=None, restore=False):
        super().__init__()
        self.profile = profile
        self.state = State(profile / "workspace.sqlite" if profile else None)
        self.favorites = self.state.get("favorites", [])
        self.pending = []
        self.retry_task = None
        self.closing = False
        self.dark = self.state.get("dark", False)
        self.setWindowTitle("FolioTrail   /   双栏文件管理器")
        self.setWindowIcon(icon(True))
        self.resize(1390, 835)
        self.setMinimumSize(900, 520)
        v = QVBoxLayout(self)
        v.setContentsMargins(16, 14, 16, 12)
        v.setSpacing(12)
        self.merge = button("安全合并   ↗", self.open_merge, True)
        self.operation = None
        self.clipboard_move = False
        self.clipboard = QApplication.clipboard()
        self.token = uuid.uuid4().hex.encode()
        self.cut = []
        self.reverses, self.redos = self.restore_actions()
        self.theme = button("切换主题", self.toggle_theme)
        self.library = button("多盘检索与核验", self.library_open)
        self.sidebar = desk.Locations(self)
        self.history_button = button("操作历史", self.history)
        self.history_button.setIcon(glyph("历史"))
        row(
            v,
            label(" FT ", "badge"),
            label("FolioTrail", "brand"),
            button("☰", lambda: self.sidebar.setVisible(not self.sidebar.isVisible())),
            button("☆ 收藏", self.sidebar.favorite),
            1,
            self.theme,
            self.library,
            self.history_button,
            self.merge,
        )
        self.tools = QWidget()
        self.tools.setObjectName("tools")
        h = QHBoxLayout(self.tools)
        h.setContentsMargins(9, 3, 9, 3)
        self.indicator = label(" A ", "badge")
        h.addWidget(self.indicator)
        for title, key in [
            ("新建", "Ctrl+Shift+N"),
            ("重命名", "F2"),
            ("复制", "Ctrl+C"),
            ("剪切", "Ctrl+X"),
            ("粘贴", "Ctrl+V"),
            ("复制到对侧", "Ctrl+← / →"),
            ("移动到对侧", "F6"),
        ]:
            btn = button(
                "新建文件夹" if title == "新建" else title,
                lambda op=title: self.action(op),
            )
            btn.setIcon(glyph(title))
            btn.setToolTip(key)
            h.addWidget(btn)
        h.addStretch()
        self.policy = QComboBox()
        self.policy.setAccessibleName("同名冲突策略")
        self.policy.addItems(["自动编号", "跳过", "停止"])
        self.policy.setToolTip("遇到同名项目时的处理方式")
        h.addWidget(self.policy)
        h.addWidget(button("批量改名", lambda: self.action("批量改名")))
        h.addWidget(button("回收站", lambda: self.action("回收站")))
        self.undo_button = button("↶  撤销", self.undo)
        self.undo_button.setEnabled(bool(self.reverses))
        self.undo_button.setToolTip("Ctrl+Z  撤销最近可验证的单文件复制、移动或重命名")
        h.addWidget(self.undo_button)
        self.redo_button = button("重做", lambda: self.undo(True))
        self.redo_button.setEnabled(bool(self.redos))
        h.addWidget(self.redo_button)
        v.addWidget(self.tools)
        split = QSplitter()
        split.setHandleWidth(10)
        self.left = Pane("A", a)
        self.right = Pane("B", b)
        split.addWidget(self.sidebar)
        split.addWidget(self.left)
        split.addWidget(self.right)
        split.setChildrenCollapsible(False)
        split.setSizes([150, 610, 610])
        self.split = split
        v.addWidget(split, 1)
        self.active = self.left
        self.timeline = QTreeWidget()
        self.timeline.setHeaderLabels(["时间", "操作", "变更详情"])
        self.timeline.setRootIsDecorated(False)
        self.timeline.setAlternatingRowColors(True)
        self.timeline.setColumnWidth(0, 166)
        self.timeline.setColumnWidth(1, 135)
        self.timeline.setMaximumHeight(172)
        self.timeline.hide()
        v.addWidget(self.timeline)
        self.message = label(
            "拖到对侧复制   ·   Shift 拖动移动   ·   Ctrl+L 路径   ·   Ctrl+F 搜索"
        )
        self.message.setMinimumWidth(0)
        self.bar = QProgressBar()
        self.bar.setFixedSize(145, 7)
        self.bar.setTextVisible(False)
        self.cancel = button("停止任务", self.stop_operation)
        self.bar.hide()
        self.cancel.hide()
        self.pause = button("暂停", lambda: pause(self.operation, self.pause))
        self.retry = button("重试", self.retry_failed)
        self.queue = button("队列 0", self.queue_view)
        self.pause.hide()
        self.retry.hide()
        row(
            v,
            self.message,
            1,
            self.bar,
            self.pause,
            self.cancel,
            self.retry,
            self.queue,
            label("FolioTrail   1.0"),
        )
        self.events = self.state.get("events", [])
        for stamp, text in self.events:
            self.note(text, stamp)
        saved = self.state.get("session") if restore else None
        if saved:
            for pane, data in zip((self.left, self.right), saved["tabs"]):
                pane.hidden.setChecked(data["hidden"])
                pane.restore_tabs(data["paths"], data["active"])
            self.split.setSizes(saved["widths"])
        self.apply_style()
        desk.shortcut(self, "Ctrl+K", self.library_open)
        desk.shortcut(self, "Ctrl+D", self.sidebar.favorite)
        QApplication.instance().focusChanged.connect(self.focus_changed)
        for pane in (self.left, self.right):
            quick = QShortcut(QKeySequence("Ctrl+Z"), pane.view)
            quick.setContext(Qt.WidgetShortcut)
            quick.activated.connect(self.undo)
            desk.shortcut(pane.view, "Ctrl+Y", lambda: self.undo(True))
            desk.shortcut(pane.view, "Ctrl+Shift+Z", lambda: self.undo(True))
        self.focus_changed(None, self.left.view)
        self.left.view.setFocus()

    def other(self, pane):
        return self.right if pane is self.left else self.left

    def focus_changed(self, old, new):
        if new is None:
            return
        for pane in (self.left, self.right):
            if pane.isAncestorOf(new):
                self.active = pane
                self.indicator.setText(f" {pane.tag} ")
                for side in (pane, self.other(pane)):
                    side.setProperty("active", side is pane)
                    side.style().unpolish(side)
                    side.style().polish(side)
                    side.update()
                break

    def note(self, text, stamp=None):
        if not stamp:
            stamp = time.strftime("%Y-%m-%d %H:%M:%S")
            self.events = (self.events + [[stamp, text]])[-500:]
            self.state.put("events", self.events)
        op, _, detail = text.partition(" ")
        if len(op) > 10 or not detail:
            op, detail = "提示", text
        item = QTreeWidgetItem([stamp, op, detail.strip()])
        item.setToolTip(2, text)
        warn = any(x in text for x in ("失败", "停止", "阻止", "错误", "取消", "变化"))
        item.setForeground(1, QColor("#b34c2e" if warn else "#08796d"))
        self.timeline.insertTopLevelItem(0, item)
        if self.timeline.topLevelItemCount() > 500:
            self.timeline.takeTopLevelItem(500)
        self.timeline.scrollToTop()
        self.message.setText(text.replace("\n", " ")[:86])
        self.message.setToolTip(text)

    def history(self):
        self.timeline.setVisible(not self.timeline.isVisible())

    def action(self, action, pane=None):
        pane = pane or self.active
        paths = pane.view.paths()
        clip = self.clipboard
        if action == "粘贴":
            mime = clip.mimeData()
            urls = mime.urls() if mime else []
            if not urls or not all(u.isLocalFile() for u in urls):
                self.note("剪贴板中没有可粘贴的本地文件")
                return
            paths = [Path(u.toLocalFile()) for u in urls]
            move = (
                bytes(mime.data("application/x-foliotrail-cut")) == self.token
                and paths == self.cut
            )
            self.send(paths, pane.root, "移动" if move else "复制", clipboard_move=move)
            return
        if not paths and action != "新建":
            self.note("请先选择文件或文件夹")
            return
        if action in ("打开方式", "快速预览", "属性", "回收站", "批量改名") or (
            action == "重命名" and len(paths) > 1
        ):
            try:
                self.special(action, paths)
            except (OSError, ValueError) as exc:
                self.note("失败   " + str(exc))
        elif action == "打开":
            pane.enter(pane.view.currentIndex())
        elif action in ("复制", "剪切"):
            data = QMimeData()
            data.setUrls([QUrl.fromLocalFile(str(p)) for p in paths])
            self.cut = paths if action == "剪切" else []
            if self.cut:
                data.setData("application/x-foliotrail-cut", self.token)
            clip.setMimeData(data)
            self.note(f"已{action} {len(paths)} 项，到目标栏按 Ctrl+V 粘贴")
        elif action in ("新建", "重命名"):
            new = action == "新建"
            if not new and len(paths) != 1:
                self.note("重命名时请选择一项")
                return
            name, ok = QInputDialog.getText(
                self,
                "新建文件夹" if new else action,
                "名称   ·   重名" + self.policy.currentText(),
                text="新建文件夹" if new else paths[0].name,
            )
            if ok and name and (new or name != paths[0].name):
                self.send(
                    [] if new else paths,
                    pane.root if new else paths[0].parent,
                    action,
                    name,
                )
        else:
            self.send(paths, self.other(pane).root, action[:2])

    def send(self, paths, dest, mode, name=None, clipboard_move=False):
        policy = self.policy.currentText()
        if mode == "移动":
            box = QMessageBox(self)
            box.setWindowTitle("确认移动")
            box.setTextFormat(Qt.PlainText)
            box.setText(
                f"将 {len(paths)} 项移至 {dest}？\n同名{policy}，跨卷移动将停止。"
            )
            box.setDetailedText("\n".join(map(str, paths)))
            box.setStandardButtons(QMessageBox.Yes | QMessageBox.No)
            box.setDefaultButton(QMessageBox.No)
            if box.exec() != QMessageBox.Yes:
                return
        try:
            stamps = [inspect_path(p)[1] for p in paths]
            parent_id = directory(dest)
        except (ValueError, OSError) as exc:
            self.note("失败   " + str(exc))
            return
        self.note(f"{mode}  →  {dest}   ·   同名{policy}")

        def task(job):
            if (
                directory(dest) != parent_id
                or [inspect_path(p)[1] for p in paths] != stamps
            ):
                raise ValueError("排队期间对象已变化，请重新选择")
            transfer(
                paths,
                dest,
                mode,
                job.stop,
                job.report,
                lambda *entry: job.recorded.emit(entry),
                name,
                policy,
                self.state,
            )

        self.launch(task, f"{mode}  {len(paths) or 1} 项 → {dest}", clipboard_move)

    def launch(self, task, title, clip=False):
        if self.operation:
            self.pending.append((task, title, clip))
            self.queue.setText(f"队列 {len(self.pending) + 1}")
            return
        self.running = (task, title, clip)
        self.clipboard_move = clip
        self.queue.setText(f"队列 {len(self.pending) + 1}")
        self.pause.setText("暂停")
        self.pause.show()
        self.operation = Job(task)
        self.operation.recorded.connect(self.recorded)
        self.operation.result.connect(self.operation_done)
        self.operation.progress.connect(self.progress)
        self.undo_button.setEnabled(False)
        self.redo_button.setEnabled(False)
        self.library.setEnabled(False)
        self.merge.setEnabled(False)
        self.cancel.show()
        self.bar.setRange(0, 0)
        self.bar.show()
        self.operation.start()

    def progress(self, data):
        mode, n, total, path = data
        if total:
            self.bar.setRange(0, 1000)
            self.bar.setValue(int(n * 1000 / total))
        self.message.setText(
            f"{mode}   {int(n * 100 / total) if total else 0}%    {path[-65:]}"
        )

    def recorded(self, data):
        mode, src, dst, reverse = data
        self.note(f"{mode}    {str(src) + '  →  ' if src else ''}{dst}")
        if reverse:
            self.reverses.append(reverse)
            self.redos.clear()
            self.save_actions()

    def operation_done(self, _, error):
        self.operation = None
        self.library.setEnabled(True)
        self.pause.hide()
        self.merge.setEnabled(True)
        self.cancel.hide()
        self.bar.hide()
        if self.clipboard_move:
            clipboard = self.clipboard
            mime = clipboard.mimeData()
            if mime and bytes(mime.data("application/x-foliotrail-cut")) == self.token:
                clipboard.clear()
            self.cut = []
        self.clipboard_move = False
        if error:
            self.retry_task = self.running
            self.retry.show()
            self.note("任务停止   已完成项及部分副本保留   ·   " + error)
            self.timeline.show()
        else:
            self.note("操作完成")
        self.undo_button.setEnabled(bool(self.reverses))
        self.redo_button.setEnabled(bool(self.redos))
        if self.pending and not self.closing:
            self.launch(*self.pending.pop(0))
            return
        self.queue.setText("队列 0")
        if self.closing:
            return
        for pane in (self.left, self.right):
            pane.find()
        self.active.view.setFocus()

    def stop_operation(self):
        if self.operation:
            self.operation.stop.set()
            self.message.setText("等待当前文件操作停止…")

    def undo(self, redo=False):
        stack, other = (
            (self.redos, self.reverses) if redo else (self.reverses, self.redos)
        )
        title = "重做" if redo else "撤销"
        if self.operation or not stack:
            return
        reverse = stack[-1]
        if not reverse.valid():
            self.note(title + " 已阻止，文件或原位置已变化")
            return
        msg = QMessageBox(self)
        msg.setWindowTitle(title + "单文件操作")
        msg.setTextFormat(Qt.PlainText)
        notice = (
            "撤销复制会将副本移至同目录隔离文件，保留内容以便重做。"
            if reverse.old.name.startswith(".ft-undo-")
            else "请确认以下路径变化。"
        )
        msg.setText(f"{notice}\n{reverse.new}\n→ {reverse.old}")
        msg.setStandardButtons(QMessageBox.Yes | QMessageBox.No)
        msg.setDefaultButton(QMessageBox.No)
        if msg.exec() != QMessageBox.Yes:
            return
        try:
            inverse = reverse.undo()
        except (OSError, ValueError) as exc:
            self.note(f"{title}失败 · {exc}")
            return
        stack.pop()
        other.append(inverse)
        self.save_actions()
        self.undo_button.setEnabled(bool(self.reverses))
        self.redo_button.setEnabled(bool(self.redos))
        self.note(f"已{title}   {reverse.new} → {reverse.old}")
        self.left.find()
        self.right.find()

    def special(self, action, paths):
        if action in ("属性", "快速预览"):
            desk.details(self, paths[0], action == "快速预览")
        elif action == "打开方式":
            desk.open_with(self, paths[0])
        elif action == "回收站":
            stamps = [inspect_path(p)[1] for p in paths]
            if not desk.confirm(
                self,
                "系统回收站",
                f"将 {len(paths)} 项送至系统回收站？\n"
                + "\n".join(map(str, paths[:10]))
                + "\n恢复需在系统中进行。",
            ):
                return

            def task(j):
                desk.trash(
                    paths, stamps, j.stop, j.report, lambda *r: j.recorded.emit(r)
                )

            self.launch(task, f"回收站  {len(paths)} 项")
        else:
            dialog = desk.Rename(self, paths)
            if dialog.exec():
                plan = dialog.plan

                def task(j):
                    for i, (p, d, stamp) in enumerate(plan):
                        check(j.stop)
                        if inspect_path(p)[1] != stamp:
                            raise ValueError("预览后文件变化，请重新预览")
                        j.report("批量改名", i, len(plan), str(p))
                        transfer(
                            [p],
                            p.parent,
                            "重命名",
                            j.stop,
                            lambda *args: None,
                            lambda *r: j.recorded.emit(r),
                            d.name,
                            "停止",
                            self.state,
                        )

                self.launch(task, f"批量改名  {len(plan)} 项")

    def retry_failed(self):
        if self.retry_task and desk.confirm(
            self,
            "重新执行任务",
            self.retry_task[1]
            + "\n将按原策略重新执行。已完成的副本可能自动编号，已变化项会停止。",
        ):
            task = self.retry_task
            self.retry_task = None
            self.retry.hide()
            self.launch(*task)

    def queue_view(self):
        if not self.operation:
            self.note("队列 当前没有运行中的任务")
            return
        dlg = QDialog(self)
        dlg.setWindowTitle("当前任务与等待队列")
        dlg.resize(600, 300)
        v = QVBoxLayout(dlg)
        for i, (_, title, _) in enumerate([self.running, *self.pending]):
            v.addWidget(desk.plain(("执行中    " if i == 0 else f"{i}    ") + title))
        v.addStretch()

        def clear():
            self.pending.clear()
            self.queue.setText("队列 1" if self.operation else "队列 0")
            dlg.close()

        row(v, button("取消所有等待项", clear), button("关闭", dlg.close))
        dlg.exec()

    def save_actions(self):
        def encode(stack):
            return [[r.old, r.new, r.stamp, r.parent_id, r.sha] for r in stack[-100:]]

        self.state.put("actions", [encode(self.reverses), encode(self.redos)])

    def restore_actions(self):
        return [
            [
                Reverse(Path(a), Path(b), tuple(stamp), tuple(parent), sha)
                for a, b, stamp, parent, sha in stack
            ]
            for stack in self.state.get("actions", [[], []])
        ]

    def toggle_theme(self):
        self.dark = not self.dark
        self.state.put("dark", self.dark)
        self.apply_style()

    def apply_style(self):
        extra = """
        QTabBar::tab {padding:5px 9px;background:#eff3f6;color:#566d81; margin-right:3px;border-radius:5px}
        QTabBar::tab:selected {background:#daf4ea;color:#057361;font-weight:600}
        QPushButton#crumb {border:none;padding:3px 4px;color:#08796d;text-align:left}
        QListWidget {background:white;border:none;border-radius:9px;padding:5px;outline:none}
        QListWidget::item {padding:7px 3px;border-radius:6px}
        QListWidget::item:selected {background:#daf4ea;color:#057361}
        QListWidget::item:disabled {color:#566d81;font-size:12px}
        QComboBox {background:white;border:1px solid #dce5eb;border-radius:6px;padding:5px}
        QPushButton:focus {border:1px solid #148579}
        """
        style = STYLE + extra
        if self.dark:
            colors = {
                "#eff3f6": "#111a25",
                "#20344b": "#e2edf5",
                "#143047": "#eff8ff",
                "#566d81": "#adbed1",
                "#057361": "#80e8ca",
                "#daf4ea": "#14413d",
                "#d3dfe5": "#39495a",
                "#f7f9fb": "#121f2e",
                "#dce5eb": "#38495b",
                "#d8e2e9": "#344657",
                "#e4f6f3": "#184b48",
                "#067567": "#9ce5d5",
                "#e5ebef": "#192532",
                "#f8fafc": "#1c2a3a",
                "#e1e8ef": "#344657",
                "#ccede7": "#185650",
                "#104e49": "#dbfff5",
                "#edf3f6": "#233447",
                "#51697c": "#b5cede",
                "#173d51": "#e4eff9",
                "#d5eee8": "#205451",
                "background:white": "background:#192635",
                "background:#fff;": "background:#192635;",
                "color:#08796d": "color:#85dccb",
            }
            for src, dst in colors.items():
                style = style.replace(src, dst)
        self.theme.setText("浅色" if self.dark else "深色")
        style += "\n" + "\n".join(
            rule.replace("QTreeView", "QTableView")
            for rule in style.splitlines()
            if "QTreeView" in rule
        )
        self.setStyleSheet(style)

    def library_open(self):
        if self.operation:
            return
        from library import Library

        dlg = Library(self, Job)
        dlg.exec()
        dlg.deleteLater()

    def open_merge(self):
        dialog = MergeDialog(self, self.left.root, self.right.root)
        dialog.exec()
        dialog.deleteLater()

    def closeEvent(self, event):
        self.closing = True
        self.pending.clear()
        if not self.operation:
            self.state.put(
                "session",
                dict(
                    tabs=[self.left.snapshot(), self.right.snapshot()],
                    widths=self.split.sizes(),
                ),
            )
        self.stop_operation()
        for p in (self.left, self.right):
            p.stop()
        if any(j.isRunning() for j in QApplication.instance().findChildren(Job)):
            event.ignore()
            QTimer.singleShot(80, self.close)
        else:
            event.accept()


def application():
    app = QApplication(sys.argv)
    app.setStyle("Fusion")
    app.setStyleSheet(STYLE)
    return app


if __name__ == "__main__":
    app = application()
    if sys.argv[1:] == ["--smoke-test"]:
        from smoke import exercise

        sys.exit(exercise(app, Window, MergeDialog, Job))
    a = Path(sys.argv[1]) if len(sys.argv) > 1 else Path.home()
    b = (
        Path(sys.argv[2])
        if len(sys.argv) > 2
        else Path(QStandardPaths.writableLocation(QStandardPaths.DocumentsLocation))
    )
    app.setApplicationName("FolioTrail")
    profile = Path(
        os.environ.get("FOLIOTRAIL_DATA")
        or QStandardPaths.writableLocation(QStandardPaths.AppLocalDataLocation)
    )
    win = Window(a, b if b.is_dir() else a, profile, len(sys.argv) == 1)
    win.show()
    sys.exit(app.exec())
