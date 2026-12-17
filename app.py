import os
import sys
import stat
import threading
import time
from pathlib import Path

from PySide6.QtCore import (Qt, QThread, Signal, QAbstractTableModel, QModelIndex,
                            QTimer, QStandardPaths, QSize)
from PySide6.QtGui import QShortcut, QKeySequence, QColor, QPainter, QPixmap, QIcon
from PySide6.QtWidgets import (
    QApplication, QWidget, QVBoxLayout, QHBoxLayout, QPushButton, QLabel,
    QLineEdit, QTreeView, QHeaderView, QFileDialog, QDialog, QProgressBar,
    QMessageBox, QSplitter, QPlainTextEdit, QAbstractItemView, QCheckBox
)
from merge import prepare, execute, check, linked, LOG, directory

STYLE = """
QWidget {background:#eff3f6;color:#20344b;font-size:13px}
QLabel {background:transparent}
QLabel#brand {font-size:21px;font-weight:700;color:#143047}
QLabel#muted {color:#566d81;font-size:12px}
QLabel#badge {color:#057361;background:#daf4ea;border-radius:6px;padding:6px;font-weight:700}
QWidget#card {background:white;border:1px solid #d3dfe5;border-radius:12px}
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


def icon(folder):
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
        p.setBrush(QColor("#7796ae"))
        p.drawRoundedRect(7, 3, 26, 34, 4, 4)
        for y in (13, 20, 27):
            p.fillRect(13, y, 14, 2, QColor("white"))
    p.end()
    return QIcon(pix)


class Job(QThread):
    progress = Signal(object)
    result = Signal(object, str)
    batch = Signal(list)

    def __init__(self, task):
        super().__init__(QApplication.instance())
        self.task = task
        self.stop = threading.Event()
        self.last = 0
        self.finished.connect(self.deleteLater)

    def report(self, *data):
        now = time.monotonic()
        if now - self.last > .065:
            self.progress.emit(data)
            self.last = now

    def run(self):
        try:
            self.result.emit(self.task(self), "")
        except Exception as exc:
            self.result.emit(None, str(exc) or repr(exc))


def scan(job, root, query):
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
                    isdir = stat.S_ISDIR(st.st_mode) and not linked(st)
                    path = Path(e.path)
                    if query and isdir:
                        pending.append(path)
                    if query and query.casefold() not in e.name.casefold():
                        continue
                    name = str(path.relative_to(root)) if query else e.name
                    batch.append((name, -1 if isdir else st.st_size, st.st_mtime,
                                  path, linked(st)))
                    if len(batch) == 256:
                        job.batch.emit(batch)
                        batch = []
        except OSError as ex:
            if base == root:
                raise
            errors.append(str(ex))
    if batch:
        job.batch.emit(batch)
    return errors


class Rows(QAbstractTableModel):
    def __init__(self, headers):
        super().__init__()
        self.headers = headers
        self.rows = []
        self.icons = [icon(False), icon(True)]

    def columnCount(self, parent=QModelIndex()):
        return len(self.headers)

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
        entry = self.rows[index.row()]
        c = index.column()
        if role == Qt.DecorationRole and c == 0:
            return self.icons[entry[1] == -1]
        if role == Qt.ToolTipRole:
            return str(entry[3])
        if role == Qt.DisplayRole:
            if c == 0:
                return ("↗ " if entry[4] else "") + entry[0]
            if c == 1:
                return "—" if entry[1] == -1 else size(entry[1])
            try:
                return time.strftime("%Y-%m-%d %H:%M", time.localtime(entry[2]))
            except (ValueError, OSError, OverflowError):
                return "—"

    def sort(self, col, order):
        if self.rows and col >= 0:
            data = sorted(self.rows, key=lambda r: r[0].casefold() if col == 0 else r[col],
                          reverse=order == Qt.DescendingOrder)
            self.replace(sorted(data, key=lambda r: r[1] != -1))


def table(model, widths):
    view = QTreeView()
    view.setModel(model)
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


class Pane(QWidget):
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
        self.path.returnPressed.connect(lambda: self.go(Path(self.path.text()).expanduser()))
        self.back = button("←", lambda: self.travel(-1))
        self.forward = button("→", lambda: self.travel(1))
        row(v, label(" "+tag+" ", "badge"), self.back, self.forward,
            button("↑", lambda: self.go(self.root.parent)), self.path, button("…", self.choose))
        self.search = QLineEdit()
        self.search.setPlaceholderText("递归搜索文件名   ·   回车开始")
        self.search.returnPressed.connect(self.find)
        self.search.setClearButtonEnabled(True)
        self.search.textEdited.connect(lambda s: None if s else self.refresh())
        self.cancel = button("停止", self.stop)
        row(v, self.search, button("搜索", self.find), self.cancel, button("刷新", self.refresh))
        self.model = Rows(["名称", "大小", "修改时间"])
        self.view = table(self.model, [90, 147])
        self.view.setSortingEnabled(True)
        self.view.sortByColumn(0, Qt.AscendingOrder)
        self.view.activated.connect(self.enter)
        v.addWidget(self.view)
        self.status = label("")
        self.status.setMinimumWidth(0)
        self.status.setWordWrap(True)
        row(v, self.status, 1, button("主目录", lambda: self.go(Path.home())))
        for seq, fn in [("Alt+Left", lambda: self.travel(-1)), ("Alt+Right", lambda: self.travel(1)),
                        ("Alt+Up", lambda: self.go(self.root.parent)), ("F5", self.refresh),
                        ("Ctrl+L", self.focus_path), ("Ctrl+F", self.search.setFocus), ("Esc", self.stop)]:
            shortcut = QShortcut(QKeySequence(seq), self)
            shortcut.setContext(Qt.WidgetWithChildrenShortcut)
            shortcut.activated.connect(fn)
        QShortcut(QKeySequence("Backspace"), self.view, activated=lambda: self.go(self.root.parent))
        self.go(start)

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
            self.status.setText(str(item[3]))

    def travel(self, delta):
        if 0 <= self.pos + delta < len(self.history):
            self.pos += delta
            self.go(self.history[self.pos], False)

    def go(self, path, record=True):
        path = path.absolute()
        if record and (self.pos < 0 or path != self.root):
            self.history[self.pos+1:] = [path]
            self.pos += 1
        self.root = path
        self.back.setEnabled(self.pos > 0)
        self.forward.setEnabled(self.pos + 1 < len(self.history))
        self.refresh()

    def refresh(self):
        self.path.setText(str(self.root))
        self.search.clear()
        self.find()

    def stop(self):
        if self.job:
            self.job.stop.set()

    def find(self):
        self.stop()
        root, query = self.root, self.search.text()
        self.model.replace([])
        self.status.setText("正在读取…")
        self.cancel.setEnabled(True)
        job = self.job = Job(lambda j: scan(j, root, query))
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
        msg = f"{count:,} 项" if count else ("无匹配结果" if self.search.text() else "空目录")
        if errors:
            msg += f"  ·  {len(errors)} 项无法读取"
        self.status.setToolTip("\n".join((errors or [])[:20]))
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
            return (str(item.rel) if self.global_view else item.rel.name,
                    "目录" if item.folder else size(item.size),
                    " · ".join(sorted(item.flags)) or "原名保留", "  |  ".join(origins))[c]


class MergeDialog(QDialog):
    def __init__(self, parent, a, b):
        super().__init__(parent)
        self.setWindowTitle("FolioTrail   /   安全合并")
        self.resize(990, 720)
        self.job = self.plan = None
        self.location = Path()
        v = QVBoxLayout(self)
        row(v, label("安全合并", "brand"), 1, label("仅复制  /  不覆盖  /  SHA-256 回读校验", "badge"))
        self.fields = []
        self.pickers = []
        for i, (title, value) in enumerate([("来源 A", a), ("来源 B", b), ("新目标", "")]):
            edit = QLineEdit(str(value))
            edit.setPlaceholderText("选择已有父目录，再填写新的目录名称")
            edit.textChanged.connect(self.invalidate)
            pick = button("选父目录" if i == 2 else "选择目录", lambda n=i: self.pick(n))
            self.fields.append(edit)
            self.pickers.append(pick)
            row(v, label(title), edit, pick)
        self.preview = button("生成预览", self.build, True)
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
        row(v, label("取消或出错会保留部分结果。仅提供日志，不自动回滚。"), 1,
            self.reveal, button("关闭", self.reject), self.copy)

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
            self.fields[i].setText(str(Path(p) / "FolioTrail 合并" if i == 2 else Path(p)))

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
        self.crumb.setText("全部冲突与改名" if only else "结果树  /  " + str(self.location)[-44:])
        self.crumb.setToolTip(str(self.location))
        self.model.replace(self.conflicts if only else self.children.get(self.location, []))

    def build(self):
        self.invalidate()
        paths = [e.text() for e in self.fields]
        self.run_task(False, lambda j: prepare(*paths, j.stop, j.report))

    def confirm(self):
        plan = self.plan
        if plan is None or self.job:
            return
        msg = QMessageBox(self)
        msg.setTextFormat(Qt.PlainText)
        msg.setWindowTitle("确认创建新目录")
        msg.setText(f"复制 {self.files} 个文件（{size(plan.total)}）至\n{plan.target}\n\n"
                    f"跳过 {len(plan.skipped)} 项。取消会留下部分文件。\n确认按当前预览执行？")
        msg.setStandardButtons(QMessageBox.Yes | QMessageBox.No)
        msg.button(QMessageBox.Yes).setText("确认复制")
        msg.button(QMessageBox.No).setText("取消")
        msg.setDefaultButton(QMessageBox.No)
        if msg.exec() == QMessageBox.Yes:
            self.run_task(True, lambda j: execute(plan, j.stop, j.report))

    def run_task(self, copying, task):
        self.copying = copying
        self.copy.setEnabled(False)
        for w in self.fields + self.pickers + [self.preview]:
            w.setEnabled(False)
        self.cancel.setEnabled(True)
        self.bar.setRange(0, 0)
        self.note("开始复制，日志位置 " + str(self.plan.target / LOG) if copying else "开始扫描来源")
        self.job = Job(task)
        self.job.progress.connect(self.update_progress)
        self.job.result.connect(self.task_done)
        self.job.start()

    def update_progress(self, data):
        stage, n, total, path = data
        if total:
            self.bar.setRange(0, 1000)
            self.bar.setValue(int(n * 1000 / total))
        self.summary.setText(f"{stage}   {size(n)}" + (f" / {size(total)}" if total else "") + "   " + path[-42:])

    def task_done(self, plan, error):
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
            enough = plan.free >= plan.total
            self.copy.setEnabled(enough)
            summary = (f"{self.files:,} 文件  ·  需 {size(plan.total)}  /  可用 {size(plan.free)}  ·  "
                       f"{len(self.conflicts)} 项冲突或改名  ·  跳过 {len(plan.skipped)} 项")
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
    def __init__(self, a, b):
        super().__init__()
        self.setWindowTitle("FolioTrail   /   双栏文件管理器")
        self.setWindowIcon(icon(True))
        self.resize(1200, 740)
        self.setMinimumSize(900, 520)
        v = QVBoxLayout(self)
        v.setContentsMargins(16, 14, 16, 12)
        v.setSpacing(12)
        self.merge = button("安全合并   ↗", self.open_merge, True)
        row(v, label(" FT ", "badge"), label("FolioTrail", "brand"),
            label("    /    双栏浏览"), 1, label("●  本地模式    "), self.merge)
        split = QSplitter()
        split.setHandleWidth(10)
        self.left = Pane("A", a)
        self.right = Pane("B", b)
        split.addWidget(self.left)
        split.addWidget(self.right)
        split.setChildrenCollapsible(False)
        v.addWidget(split, 1)
        row(v, label("Ctrl L  路径      Ctrl F  搜索      Alt ← / →  历史      Backspace  上一级      Esc  停止"),
            1, label("FolioTrail   0.1"))
        self.left.view.setFocus()

    def open_merge(self):
        dialog = MergeDialog(self, self.left.root, self.right.root)
        dialog.exec()
        dialog.deleteLater()

    def closeEvent(self, event):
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
    a = Path(sys.argv[1]) if len(sys.argv) > 1 else Path.home()
    b = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(QStandardPaths.writableLocation(
        QStandardPaths.DocumentsLocation))
    win = Window(a, b if b.is_dir() else a)
    win.show()
    sys.exit(app.exec())
