"""Offline catalog browser and live audit UI. Indexing only starts explicitly."""

from pathlib import Path
import tempfile
from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QDialog,
    QVBoxLayout,
    QComboBox,
    QTreeWidget,
    QTreeWidgetItem,
    QLineEdit,
    QFileDialog,
    QPlainTextEdit,
    QProgressBar,
    QWidget,
)
from catalog import Catalog, verify, export_report
from desk import control, line, plain, confirm


class Library(QDialog):
    def __init__(self, owner, worker):
        super().__init__(owner)
        self.resize(1130, 745)
        self.setWindowTitle("FolioTrail   /   离线盘库与只读核验")
        self.job = None
        self.worker = worker
        self.report = None
        self.prefix = None
        self.offset = 0
        self.tmp = None
        profile = owner.profile
        if not profile:
            self.tmp = tempfile.TemporaryDirectory()
            profile = Path(self.tmp.name)
        self.db = Catalog(profile / "catalog.sqlite")
        v = QVBoxLayout(self)
        self.panel = QWidget()
        tools = QVBoxLayout(self.panel)
        tools.setContentsMargins(0, 0, 0, 0)
        v.addWidget(self.panel)
        head = plain("离线盘库")
        head.setObjectName("brand")
        self.disks = QComboBox()
        self.disks.setAccessibleName("盘库范围与连接状态")
        self.disks.setMinimumWidth(250)
        self.disks.setSizeAdjustPolicy(QComboBox.AdjustToMinimumContentsLengthWithIcon)
        self.disks.currentIndexChanged.connect(self.reset)
        line(
            tools,
            head,
            self.disks,
            control("＋ 索引目录", self.index),
            control("增量更新", self.update_disk),
            control("重新连接", self.connect_disk),
            control("刷新状态", self.refresh),
        ).setStretch(1, 1)
        self.search = QLineEdit()
        self.search.setPlaceholderText("全局搜索名称或相对路径   ·   不需要接入原盘")
        self.search.returnPressed.connect(self.lookup)
        line(
            tools,
            self.search,
            control("检索", self.lookup),
            control("浏览目录", self.browse),
            control("上一级", self.up),
        )
        self.src = QLineEdit(str(owner.left.root))
        self.targets = QPlainTextEdit(str(owner.right.root))
        self.targets.setFixedHeight(63)
        self.targets.setAccessibleName("核验对照目录，每行一项")
        self.src.setAccessibleName("待核验的旧盘目录")
        line(
            tools,
            plain("旧盘目录"),
            self.src,
            control("选择", lambda: self.choose(True)),
        )
        go = control("只读对比与核验", self.audit)
        go.setObjectName("go")
        line(
            tools,
            plain("对照目录"),
            self.targets,
            control("＋ 对照", lambda: self.choose(False)),
            go,
        )
        self.summary = plain(
            "索引仅记录路径、类型、大小及时间，不证明备份存在。核验会重新读取每个文件。"
        )
        self.summary.setObjectName("section")
        self.kind = QComboBox()
        self.kind.addItems(
            [
                "全部结果",
                "对照集唯一",
                "重复内容",
                "同路径不同",
                "仅来源路径",
                "仅对照路径",
                "已验证异卷副本",
                "未知或异常",
            ]
        )
        self.kind.currentIndexChanged.connect(self.filter)
        self.export = control("导出 JSON 报告", self.save)
        self.export.setEnabled(False)
        self.kind.setEnabled(False)
        line(tools, self.summary, self.kind, self.export).setStretch(0, 1)
        self.view = QTreeWidget()
        self.view.setAccessibleName("索引或核验结果")
        self.view.setRootIsDecorated(False)
        self.view.setUniformRowHeights(True)
        self.view.setAlternatingRowColors(True)
        self.view.itemActivated.connect(self.enter)
        self.view.setHeaderLabels(["相对路径", "状态", "类型", "位置", "时间"])
        for col, width in enumerate((310, 175, 125, 275)):
            self.view.setColumnWidth(col, width)
        v.addWidget(self.view, 1)
        self.status = plain("选择目录后才会建立索引。双击命中目录可离线浏览。")
        self.bar = QProgressBar()
        self.bar.setFixedHeight(6)
        self.bar.setTextVisible(False)
        self.bar.hide()
        v.addWidget(self.bar)
        self.pause = control("暂停", self.toggle)
        self.stop = control("取消", self.cancel)
        self.prev = control("上一页", lambda: self.page(-1))
        self.next = control("下一页", lambda: self.page(1))
        line(
            v,
            self.status,
            self.prev,
            self.next,
            self.pause,
            self.stop,
            control("关闭", self.reject),
        ).setStretch(0, 1)
        self.busy(False)
        self.refresh()

    def reset(self):
        self.prefix = None
        self.offset = 0
        self.report = None
        self.view.clear()
        self.kind.setEnabled(False)
        self.export.setEnabled(False)
        self.summary.setText("索引不是备份凭证。旧盘清理前请执行只读核验。")

    def refresh(self, focus=None):
        self.disks.clear()
        self.disks.addItem("所有已索引目录", None)
        self.states = {}
        for disk in self.db.disks():
            ident, path, stamp, count, issues = disk
            status = self.states[ident] = self.db.status(disk)
            self.disks.addItem(
                f"{path}   ·   {status}   ·   {count:,} 项   ·   异常 {issues}   {stamp}",
                ident,
            )
            if ident == focus:
                self.disks.setCurrentIndex(self.disks.count() - 1)
        self.reset()

    def index(self, path=None):
        path = path or QFileDialog.getExistingDirectory(self, "仅索引所选目录")
        if path and confirm(
            self,
            "确认建立本机索引",
            f"扫描 {path} 并在本机保存文件名、大小和修改时间？",
        ):
            self.run("索引", lambda j: self.db.update(Path(path), j.stop, j.report))

    def current(self):
        return next(
            (d for d in self.db.disks() if d[0] == self.disks.currentData()), None
        )

    def update_disk(self):
        disk = self.current()
        if disk and self.db.status(disk).startswith("在线"):
            self.index(disk[1])
        else:
            self.status.setText("请先选中在线目录，或重新连接并验证身份。")

    def connect_disk(self):
        disk = self.current()
        if not disk:
            self.status.setText("请先选择待连接的盘库。")
            return
        path = QFileDialog.getExistingDirectory(self, "选中原目录的新挂载位置")
        if path:
            try:
                self.db.reconnect(disk[0], path)
                self.refresh(disk[0])
                self.status.setText("目录身份匹配。请增量更新后再核验。")
            except (OSError, ValueError) as exc:
                self.status.setText(str(exc))

    def lookup(self):
        self.reset()
        self.query()

    def browse(self):
        if not self.current():
            self.status.setText("浏览目录时请先选择单个盘库。")
            return
        self.search.clear()
        self.prefix = ""
        self.offset = 0
        self.query()

    def up(self):
        if self.prefix:
            self.prefix = self.prefix.rstrip("/").rpartition("/")[0]
            if self.prefix:
                self.prefix += "/"
            self.offset = 0
            self.query()

    def enter(self, item, column):
        if self.report is None and item.text(2) == "目录" and not self.job:
            rel = item.text(0)
            self.disks.setCurrentIndex(self.disks.findData(item.data(0, Qt.UserRole)))
            self.search.clear()
            self.prefix = rel.rstrip("/") + "/"
            self.offset = 0
            self.query()

    def query(self):
        q, d, p, o = (
            self.search.text(),
            self.disks.currentData(),
            self.prefix,
            self.offset,
        )
        self.run("检索", lambda j: self.db.search(q, d, p, 501, o, j.stop))

    def choose(self, source):
        p = QFileDialog.getExistingDirectory(self, "选择目录")
        if p:
            if source:
                self.src.setText(p)
            else:
                self.targets.appendPlainText(p)

    def audit(self):
        src = self.src.text()
        other = [p for p in self.targets.toPlainText().splitlines() if p.strip()]
        paths = [Path(p) for p in [src, *other]]
        if not other or any(not p.is_absolute() or ".." in p.parts for p in paths):
            self.status.setText("请输入旧盘和至少一个对照目录的绝对路径。")
            return
        if any(
            p == q or p in q.parents or q in p.parents
            for i, p in enumerate(paths)
            for q in paths[i + 1 :]
        ):
            self.status.setText("请使用互不包含的独立目录。")
            return
        known = {root: ident for ident, root, *_ in reversed(self.db.disks())}
        self.reset()
        self.run("核验", lambda j: verify(src, other, j.stop, j.report, known))

    def save(self):
        path, _ = QFileDialog.getSaveFileName(
            self, "另存报告到新文件", "FolioTrail-audit.json", "JSON (*.json)"
        )
        if path and self.report:
            try:
                dest = Path(path)
                if any(
                    dest.resolve().is_relative_to(Path(p).resolve())
                    for p in self.report["roots"]
                ):
                    raise ValueError("请另存到核验目录外")
                export_report(path, self.report)
                self.status.setText("已保存 " + path)
            except (ValueError, OSError) as exc:
                self.status.setText(str(exc))

    def busy(self, on):
        self.panel.setEnabled(not on)
        self.prev.setEnabled(not on and self.offset > 0)
        self.next.setEnabled(False)
        self.stop.setEnabled(on)
        self.pause.setEnabled(on)
        self.pause.setText("暂停")
        self.bar.setVisible(on)
        self.bar.setRange(0, 0)

    def run(self, mode, fn):
        if self.job:
            return
        self.mode = mode
        self.busy(True)
        self.status.setText(mode + "中…")
        self.job = self.worker(fn)
        self.job.progress.connect(self.progress)
        self.job.result.connect(self.finished_task)
        self.job.start()

    def progress(self, info):
        mode, n, _, path = info
        self.status.setText(f"{mode}  {n:,} 项    {path[-65:]}")

    def add(self, cols, ident=None):
        item = QTreeWidgetItem([str(x) for x in cols])
        for i, v in enumerate(cols):
            item.setToolTip(i, str(v))
        item.setData(0, Qt.UserRole, ident)
        self.view.addTopLevelItem(item)

    def finished_task(self, data, error):
        self.job = None
        self.busy(False)
        self.status.setText(error or (self.mode + "完成"))
        if self.mode != "检索":
            self.parentWidget().note(self.mode + "   " + (error or "完成"))
        if error:
            return
        if self.mode == "索引":
            ident, count, changes, issues = data
            self.refresh(ident)
            self.summary.setText(
                f"扫描 {count:,} 项，增量变更 {changes:,} 项，异常 {issues:,} 项"
            )
            self.browse()
        elif self.mode == "检索":
            self.report = None
            self.export.setEnabled(False)
            self.kind.setEnabled(False)
            self.view.clear()
            self.view.setHeaderLabels(
                ["相对路径", "状态", "类型", "位置 / 异常", "索引时间"]
            )
            for ident, root, rel, kind, size, reason, stamp in data[:500]:
                self.add(
                    [
                        rel,
                        self.states.get(ident, "索引过期"),
                        kind,
                        reason or root,
                        stamp,
                    ],
                    ident,
                )
            self.next.setEnabled(len(data) > 500)
            self.status.setText(
                f"第 {1 + self.offset // 500} 页   {min(500, len(data))} 项   /{self.prefix or ''}    ·   仅缓存，待复核"
            )
        else:
            self.report = data
            self.export.setEnabled(True)
            self.kind.setEnabled(True)
            self.kind.setCurrentIndex(0)
            self.summary.setText(
                f"已验证异卷副本 {data['verified']} 项    ·    异常 {len(data['errors'])} 项    ·    卷不同不保证设备不同"
            )
            self.filter()

    def filter(self):
        if not self.report:
            return
        f = self.kind.currentText()
        rows = self.report["rows"] + [
            [p, k, "异常", why, ""] for p, k, why in self.report["errors"]
        ]
        self.filtered = [
            r
            for r in rows
            if f == "全部结果"
            or f in r[1:3]
            or (f == "重复内容" and ("重复" in r[1] + r[3] or r[1] == "已验证异卷副本"))
            or (
                f == "未知或异常"
                and (r[1] in ("未知", "索引过期", "不可读") or r[2] == "异常")
            )
        ]
        self.offset = 0
        self.page(0)

    def page(self, delta):
        self.offset = max(0, self.offset + delta * 500)
        if self.report is None:
            self.query()
            return
        self.view.clear()
        self.view.setHeaderLabels(
            ["相对路径", "内容状态", "目录对比", "副本位置 / 异常", "SHA-256"]
        )
        for row in self.filtered[self.offset : self.offset + 500]:
            self.add(row)
        self.next.setEnabled(len(self.filtered) > self.offset + 500)
        self.prev.setEnabled(self.offset > 0)
        self.status.setText(
            f"第 {self.offset // 500 + 1} 页   ·   {len(self.filtered)} 条    ·    仅供复核，请勿自动清盘。"
        )

    def toggle(self):
        if self.job:
            self.job.stop.paused = not self.job.stop.paused
            self.pause.setText("继续" if self.job.stop.paused else "暂停")

    def cancel(self):
        if self.job:
            self.job.stop.set()

    def reject(self):
        if self.job:
            self.cancel()
        else:
            super().reject()
