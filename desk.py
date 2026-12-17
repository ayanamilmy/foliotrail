"""Workspace controls and explicit, local shell integrations."""

import os
import subprocess
import sys
import time
from pathlib import Path
from PySide6.QtCore import Qt, QFile, QDir, QStandardPaths, QSize, QSignalBlocker
from PySide6.QtGui import QImageReader, QPixmap, QKeySequence, QShortcut
from PySide6.QtWidgets import (
    QDialog,
    QHBoxLayout,
    QVBoxLayout,
    QLabel,
    QPushButton,
    QLineEdit,
    QCheckBox,
    QTabBar,
    QTreeWidget,
    QTreeWidgetItem,
    QPlainTextEdit,
    QFileDialog,
    QComboBox,
    QMessageBox,
    QListWidget,
    QListWidgetItem,
    QStyle,
)
from operations import inspect_path, available
from merge import check, child


def control(title, fn, tip=""):
    b = QPushButton(title)
    b.setAccessibleName(tip or title)
    b.setToolTip(tip or title)
    b.setAutoDefault(False)
    b.clicked.connect(lambda: fn())
    return b


def shortcut(parent, key, fn):
    s = QShortcut(QKeySequence(key), parent)
    s.setContext(Qt.WidgetWithChildrenShortcut)
    s.activated.connect(fn)
    return s


def line(layout, *widgets):
    h = QHBoxLayout()
    layout.addLayout(h)
    for w in widgets:
        h.addWidget(w)
    return h


def plain(text):
    label = QLabel()
    label.setTextFormat(Qt.PlainText)
    label.setText(text)
    label.setWordWrap(True)
    label.setTextInteractionFlags(Qt.TextSelectableByMouse)
    return label


def confirm(parent, title, text):
    m = QMessageBox(parent)
    m.setWindowTitle(title)
    m.setTextFormat(Qt.PlainText)
    m.setText(text)
    m.setStandardButtons(QMessageBox.Yes | QMessageBox.No)
    m.setDefaultButton(QMessageBox.No)
    return m.exec() == QMessageBox.Yes


class Locations(QListWidget):
    def __init__(self, owner):
        super().__init__()
        self.owner = owner
        self.setAccessibleName("磁盘和收藏")
        self.setMinimumWidth(106)
        self.setMaximumWidth(215)
        self.itemClicked.connect(self.visit)
        self.itemActivated.connect(self.visit)
        self.load()

    def visit(self, item):
        p = item.data(Qt.UserRole)
        if p:
            self.owner.active.go(Path(p))
            self.owner.active.view.setFocus()

    def load(self):
        self.clear()

        def title(name):
            it = QListWidgetItem(name, self)
            it.setFlags(Qt.NoItemFlags)

        def add(path, name, ico):
            if path:
                it = QListWidgetItem(self.style().standardIcon(ico), name, self)
                it.setData(Qt.UserRole, str(path))
                it.setToolTip(str(path))

        title("常用位置")
        add(Path.home(), "主目录", QStyle.SP_DirHomeIcon)
        for location, name in [
            (QStandardPaths.DesktopLocation, "桌面"),
            (QStandardPaths.DownloadLocation, "下载"),
            (QStandardPaths.DocumentsLocation, "文档"),
            (QStandardPaths.PicturesLocation, "图片"),
        ]:
            add(QStandardPaths.writableLocation(location), name, QStyle.SP_DirIcon)
        title("磁盘")
        for d in QDir.drives():
            p = d.absoluteFilePath()
            add(p, p, QStyle.SP_DriveHDIcon)
        if os.name != "nt":
            from PySide6.QtCore import QStorageInfo

            for disk in QStorageInfo.mountedVolumes():
                p = disk.rootPath()
                if p.startswith(("/mnt/", "/media/", "/Volumes/", "/run/media/")):
                    add(p, disk.displayName() or p, QStyle.SP_DriveHDIcon)
        title("我的收藏")
        for p in self.owner.favorites:
            add(p, Path(p).name or p, QStyle.SP_DirOpenIcon)

    def favorite(self):
        p = str(self.owner.active.root)
        items = self.owner.favorites
        if p in items:
            items.remove(p)
        else:
            items.append(p)
        self.owner.state.put("favorites", items)
        self.load()


class Tabs:
    def init_tabs(self, layout):
        self.tabs = QTabBar()
        self.tabs.setAccessibleName("目录标签页")
        self.tabs.setExpanding(False)
        self.tabs.setTabsClosable(True)
        self.tabs.setElideMode(Qt.ElideMiddle)
        self.tabs.setUsesScrollButtons(True)
        self.tabs.setMinimumWidth(80)
        self.tabs.currentChanged.connect(self.switch_tab)
        self.tabs.tabCloseRequested.connect(self.close_tab)
        line(
            layout, self.tabs, control("＋", self.add_tab, "新标签 Ctrl+T")
        ).setStretch(0, 1)
        self.crumbs = QHBoxLayout()
        self.crumbs.setSpacing(2)
        layout.addLayout(self.crumbs)
        self.quick = QLineEdit()
        self.quick.setPlaceholderText("筛选当前列表")
        self.quick.setClearButtonEnabled(True)
        self.quick.setAccessibleName("筛选当前列表")
        self.hidden = QCheckBox("隐藏项")
        self.hidden.setChecked(True)
        self.hidden.setToolTip("显示隐藏文件和文件夹  Ctrl+H")
        self.hidden.toggled.connect(lambda: self.find())
        self.quick.textChanged.connect(lambda: self.find())
        shortcut(self, "Ctrl+H", self.hidden.toggle)
        shortcut(self, "Ctrl+T", self.add_tab)
        shortcut(self, "Ctrl+W", lambda: self.close_tab(self.tabs.currentIndex()))
        shortcut(
            self,
            "Ctrl+Tab",
            lambda: self.tabs.setCurrentIndex(
                (self.tabs.currentIndex() + 1) % max(1, self.tabs.count())
            ),
        )
        shortcut(self, "Ctrl+Shift+F", self.quick.setFocus)

    def restore_tabs(self, paths, active):
        with QSignalBlocker(self.tabs):
            while self.tabs.count():
                self.tabs.removeTab(0)
            for p in paths:
                self.insert_tab(Path(p))
            self.tabs.setCurrentIndex(min(active, len(paths) - 1))
        self.switch_tab(self.tabs.currentIndex())

    def insert_tab(self, path):
        i = self.tabs.addTab(path.name or str(path))
        self.tabs.setTabToolTip(i, str(path))
        self.tabs.setTabData(i, ([path], 0))
        return i

    def add_tab(self):
        with QSignalBlocker(self.tabs):
            i = self.insert_tab(self.root)
        self.tabs.setCurrentIndex(i)

    def switch_tab(self, i):
        if i >= 0 and self.tabs.tabData(i):
            self.history, self.pos = self.tabs.tabData(i)
            self.go(self.history[self.pos], False)
            self.view.setFocus()

    def close_tab(self, i):
        if self.tabs.count() > 1:
            self.tabs.removeTab(i)

    def remember(self):
        with QSignalBlocker(self.tabs):
            if not self.tabs.count():
                self.insert_tab(self.root)
            i = self.tabs.currentIndex()
            self.tabs.setTabText(i, self.root.name or str(self.root))
            self.tabs.setTabToolTip(i, str(self.root))
            self.tabs.setTabData(i, (self.history, self.pos))
        while self.crumbs.count():
            w = self.crumbs.takeAt(0).widget()
            if w:
                w.hide()
                w.deleteLater()
        for p in [*reversed(self.root.parents), self.root][-3:]:
            b = control(
                (p.name or str(p))[:16].replace("&", "&&") + "  ›",
                lambda p=p: self.go(p),
                str(p),
            )
            b.setObjectName("crumb")
            b.setMinimumWidth(0)
            self.crumbs.addWidget(b)
        self.crumbs.addStretch()

    def snapshot(self):
        return dict(
            paths=[self.tabs.tabToolTip(i) for i in range(self.tabs.count())],
            active=self.tabs.currentIndex(),
            hidden=self.hidden.isChecked(),
        )


def open_with(parent, path):
    if inspect_path(path)[0]:
        raise ValueError("请选择文件")
    if sys.platform == "win32":
        import ctypes

        class OpenAs(ctypes.Structure):
            _fields_ = [
                ("path", ctypes.c_wchar_p),
                ("kind", ctypes.c_wchar_p),
                ("flags", ctypes.c_uint),
            ]

        values = OpenAs(str(path), None, 4)
        fn = ctypes.windll.shell32.SHOpenWithDialog
        fn.argtypes = [ctypes.c_void_p, ctypes.POINTER(OpenAs)]
        if fn(int(parent.winId()), ctypes.byref(values)) < 0:
            raise OSError("系统未打开文件或已取消")
    elif sys.platform == "darwin":
        app = QFileDialog.getExistingDirectory(parent, "选择应用", "/Applications")
        if app:
            subprocess.Popen(["open", "-a", app, str(path)])
    else:
        exe, _ = QFileDialog.getOpenFileName(parent, "选择要使用的程序", "/usr/bin")
        if exe:
            subprocess.Popen([exe, str(path)])


def details(parent, path, preview):
    folder, stamp = inspect_path(path)
    dlg = QDialog(parent)
    dlg.resize(690, 460)
    dlg.setWindowTitle("快速预览" if preview else "属性")
    v = QVBoxLayout(dlg)
    v.addWidget(plain(str(path)))
    st = path.stat()
    v.addWidget(
        plain(
            ("目录" if folder else f"{stamp[2]:,} 字节")
            + time.strftime("    修改于 %Y-%m-%d %H:%M:%S", time.localtime(st.st_mtime))
            + f"\n权限 {oct(st.st_mode & 0o777)}     卷 {stamp[0]}     文件 ID {stamp[1]}"
        )
    )
    if preview:
        if not folder and path.suffix.lower() in (
            ".png",
            ".jpg",
            ".jpeg",
            ".bmp",
            ".webp",
            ".gif",
        ):
            reader = QImageReader(str(path))
            reader.setAutoTransform(True)
            s = reader.size()
            if s.isValid() and s.width() * s.height() <= 50000000:
                reader.setScaledSize(s.scaled(QSize(660, 410), Qt.KeepAspectRatio))
                image = reader.read()
                area = plain(reader.errorString() if image.isNull() else "")
                if not image.isNull():
                    area.setPixmap(QPixmap.fromImage(image))
                v.addWidget(area)
            else:
                v.addWidget(plain("图片尺寸无法安全预览"))
        else:
            area = QPlainTextEdit()
            area.setReadOnly(True)
            if folder:
                from itertools import islice

                text = "\n".join(p.name for p in islice(path.iterdir(), 200))
            else:
                with path.open("rb") as f:
                    buf = f.read(65536)
                text = (
                    buf[:1024].hex(" ")
                    if b"\0" in buf
                    else buf.decode("utf-8-sig", "replace")
                )
            area.setPlainText(text)
            v.addWidget(area)
    v.addStretch(0)
    v.addWidget(control("关闭", dlg.accept))
    dlg.exec()


def recycle_windows(path):
    import pythoncom
    from win32com.shell import shell, shellcon
    from win32com.server.exception import COMException
    from send2trash.win.IFileOperationProgressSink import FileOperationProgressSink

    class Guard(FileOperationProgressSink):
        def PreDeleteItem(self, flags, item):
            if not flags & shellcon.TSF_DELETE_RECYCLE_IF_POSSIBLE:
                raise COMException(desc="Recycling unavailable", scode=-2147467259)
            return 0

    pythoncom.CoInitialize()
    try:
        op = pythoncom.CoCreateInstance(
            shell.CLSID_FileOperation,
            None,
            pythoncom.CLSCTX_ALL,
            shell.IID_IFileOperation,
        )
        op.SetOperationFlags(
            0x20080000
            | shellcon.FOF_SILENT
            | shellcon.FOF_NOERRORUI
            | shellcon.FOFX_EARLYFAILURE
            | shellcon.FOF_WANTNUKEWARNING
        )
        guard = Guard()
        sink = pythoncom.WrapObject(guard, shell.IID_IFileOperationProgressSink)
        op.DeleteItem(
            shell.SHCreateItemFromParsingName(str(path), None, shell.IID_IShellItem),
            sink,
        )
        if op.PerformOperations() or op.GetAnyOperationsAborted() or not guard.newItem:
            raise OSError("系统未确认移入回收站，请检查原位置")
        return True, guard.newItem
    finally:
        pythoncom.CoUninitialize()


def trash(paths, stamps, stop, report, record):
    if not QFile.supportsMoveToTrash():
        raise OSError("回收站不可用，未删除")
    for i, (p, stamp) in enumerate(zip(paths, stamps, strict=True)):
        check(stop)
        if inspect_path(p)[1] != stamp:
            raise ValueError(f"对象已变化，停止移入回收站 · {p}")
        report("回收站", i, len(paths), str(p))
        ok, result = (
            recycle_windows(p) if os.name == "nt" else QFile.moveToTrash(str(p))
        )
        if not ok:
            raise OSError(f"系统回收站未接受此项，未尝试永久删除 · {p}")
        record("回收站", p, result or "系统回收站", None)


def propose(paths, pattern, before, after, encoding):
    reserved = set()
    result = []
    for i, p in enumerate(paths, 1):
        folder, stamp = inspect_path(p)
        stem = p.name if folder else p.stem
        suffix = "" if folder else p.suffix
        if encoding:
            src, dst = encoding.split(" → ")
            stem = stem.encode(src).decode(dst)
        if before:
            stem = stem.replace(before, after)
        name = pattern.replace("{n}", f"{i:03}").replace("{name}", stem) + suffix
        if name == p.name:
            continue
        child(p.parent, name)
        out = available(p.parent, name, folder, reserved)
        result.append((p, out, stamp))
    return result


class Rename(QDialog):
    def __init__(self, parent, paths):
        super().__init__(parent)
        self.setWindowTitle("批量重命名 · 仅在确认后生效")
        self.resize(800, 525)
        self.paths = paths
        v = QVBoxLayout(self)
        self.pattern = QLineEdit("{name}")
        self.before = QLineEdit()
        self.after = QLineEdit()
        self.before.setPlaceholderText("查找")
        self.after.setPlaceholderText("替换为")
        self.encoding = QComboBox()
        self.encoding.addItems(
            ["不转换编码", "latin1 → utf8", "gbk → utf8", "latin1 → gbk", "utf8 → gbk"]
        )
        line(v, plain("{name} 原名   {n} 序号   自动保留扩展名"), self.pattern)
        line(v, self.before, self.after, self.encoding)
        self.table = QTreeWidget()
        self.table.setHeaderLabels(["原路径", "新名称"])
        self.table.setColumnWidth(0, 430)
        v.addWidget(self.table)
        self.status = plain("")
        v.addWidget(self.status)
        self.ok = control("确认按预览重命名", self.accept)
        line(v, control("取消", self.reject), self.ok)
        for edit in (self.pattern, self.before, self.after):
            edit.textChanged.connect(self.refresh)
        self.encoding.currentIndexChanged.connect(self.refresh)
        self.refresh()

    def refresh(self):
        self.table.clear()
        self.ok.setEnabled(False)
        try:
            self.plan = propose(
                self.paths,
                self.pattern.text(),
                self.before.text(),
                self.after.text(),
                self.encoding.currentText() if self.encoding.currentIndex() else "",
            )
            for p, d, _ in self.plan:
                self.table.addTopLevelItem(QTreeWidgetItem([str(p), d.name]))
            self.status.setText(
                f"{len(self.plan)} 项变化。重名已自动编号，执行期间发生新冲突会停止。"
            )
            self.ok.setEnabled(bool(self.plan))
        except (OSError, ValueError) as exc:
            self.status.setText(str(exc))
