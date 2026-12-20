<div align="center">

# FolioTrail

开源双栏文件管理器，支持 Windows 和 macOS。

[版本记录](CHANGELOG.md) · [路线图](ROADMAP.md) · [参与测试](CONTRIBUTING.md) · [私密报告漏洞](SECURITY.md)

**两边各 1,000 个文件，连总大小都一样。备份齐了吗？**

[English](README.md) · [下载离线样本](docs/demo/FolioTrail-Demo.zip?raw=1) · [桌面测试版](https://github.com/ayanamilmy/foliotrail/releases)

![样本核对动画，600 个原位相同，380 个改了路径，10 个内容不同，10 个找不到](docs/assets/Folder-check-ZH.gif)

</div>

FolioTrail 是一款用 Rust 构建的开源双栏文件管理器。这组样本的两边各有 19,000 字节。按内容核对后，380 个改过名字的文件找到了，**10 个同路径文件内容变了，另有 10 个没有匹配**。备份里多出的 10 个无关文件，刚好补齐了数量。

**先试一下，不用安装。** 解压[离线样本](docs/demo/FolioTrail-Demo.zip?raw=1)，用桌面浏览器打开 `index.html`。点击「改名或移位」查看去向，或选择压缩包里的 `old` 和 `backup` 重新核对。[查看复现步骤和限制](docs/demo/README.md)。网页只读，内容匹配无法证明有独立备份，请保留原件。

**动手改一下结果。** 把 `old/report-0991.txt` 复制到 `backup`，改名为 `found.txt`。重新选择两边目录再核对，「未找到」从 10 变成 9，「改名或移位」多出刚刚补回的文件。

### Windows · 网站只让选文件时，截图不用先存到桌面

[看 15 秒实录](docs/assets/FolioTrail-Assistant-15s.mp4?raw=1) · 连接「打开」框后，填入剪贴板图片从 4 次点击减到 1 次。最后由你确认打开。

助手会生成临时 PNG。视频从连接对话框后开始，录制环境为 Wine，使用本地测试窗口，未执行网络上传。[参与原生 Windows 验证](ROADMAP.md)。

Windows alpha.5 新增双栏核对、合并到新目录和独立文件对话框助手。[验收进度](docs/acceptance/DIALOG_ASSISTANT_AND_COMPARE.md) · [功能清单](ACCEPTANCE.md)。已发布版本的功能以发布说明为准。

<div align="center">

**删掉 700 个文件，覆盖剩下 300 个。全部恢复，再撤销这次恢复。**

[![删掉 700 个文件，覆盖剩下 300 个。全部恢复，再撤销这次恢复。](docs/assets/FolioTrail-Cover-CN.png)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-CN.mp4)

[播放 30 秒演示](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-CN.mp4) · [原速实录](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-RealTime.mp4)

</div>

## alpha.4 · 给文件夹加一个撤销键

Windows 实测中，我们先保存 1,000 帧 SVG 动画的历史，再模拟误删和覆盖。恢复后 1,000 个文件全部匹配，撤销恢复后 300 个新版也全部匹配。两次都逐一核对了文件名和 SHA-256。短片经过加速，实测分别约 100 秒和 81 秒。

按 **F1** 用虚拟照片练习，按 **Ctrl+Shift+H** 打开当前文件夹的历史。可以单独找回一个文件，也能沿分支图探索不同方案。Git 仓库可查看状态、暂存全部或取消全部暂存。自研忽略规则仍有兼容性限制，提交前请复核暂存内容。

文件历史目前仅支持 Windows，必须提前保存记录。请保留独立备份，先用临时文件试用。

[合并、恢复和可选 Windows 工具](benchmarks/USAGE.md) · [实测与限制](benchmarks/RESULTS.md)

两端均附带 trail 命令行工具，支持合并预览、校验和离线搜索。Mac 版位于 FolioTrail.app/Contents/Helpers。Windows 程序未签名，Mac 应用采用临时签名，未经 Apple 公证。

## 文件历史（Windows）

[使用说明](docs/FILE_HISTORY.md) · [设计说明](docs/HISTORY_DESIGN.md)

点击工具栏的时钟按钮或按 `Ctrl+Shift+H` 打开 **文件历史**。底层是内容寻址的 DAG，界面里没有 Git 术语。

- **时间线** 按从新到旧排列保存记录。点击任意记录或 ★ 手动还原点，只会预览当时的文件夹，不会改动现在的文件。
- **分支树** 像思维导图一样显示所有方案：共同起点、分叉、合并和恢复路线一目了然。选中另一种方案即可查看、对比或合并到当前方案。
- **对比** 左右并排显示任意两个时间点，新增、移除、修改、移动或重命名各有不同颜色与标记。
- **创建还原点** 收藏此刻状态；**清理旧历史** 会先列出将移除多少条旧记录和内容、释放多少空间，再让你确认。
- **恢复不是一键操作**：先展示完整的受影响文件清单和数量；确认后先把现在的文件自动保存为还原点，再应用所选状态。恢复本身也是历史中的一条记录，可直接点 **撤销这次恢复**，同样先预览影响。
- **增量且去重**：未变化的文件复用上一份清单条目，不重复读取和存储；相同内容按 SHA-256 只存一份。顶部始终显示历史记录实际占用的磁盘空间和去重节省的空间。

![深色模式下的文件历史时间线](docs/assets/history-timeline.png)

| 分支树：所有方案在同一张 DAG 上 | 左右双栏对比 |
|---|---|
| ![文件历史分支树](docs/assets/history-branches.png) | ![文件历史对比模式](docs/assets/history-compare.png) |

历史数据位于 `%LOCALAPPDATA%\FolioTrail\history\`，不会在被记录的文件夹里放入隐藏元数据。恢复前会把被替换或移除的文件移入临时备份，并写持久化日志；失败或中途崩溃会退回自动还原点。本次交付的文件历史界面在 Windows 原生外壳中，共享核心/状态可跨平台编译；macOS AppKit 历史窗口尚未接入。完整范围与限制见[使用说明](docs/FILE_HISTORY.md)。

<img src="docs/assets/FolioTrail-zh.gif" alt="FolioTrail Windows 实录，展示即时筛选、图片预览和右栏 ZIP 浏览" width="100%" />

## 快速开始

在 [Releases](https://github.com/ayanamilmy/foliotrail/releases/tag/v2.0.0-alpha.5) 下载对应 ZIP 和同名 .sha256。先比对摘要，再用临时文件试用。摘要只能验证文件一致性。

- Windows 11 x64 解压整个 Windows 包，保留两个助手程序，运行 FolioTrail.exe。
- macOS 14+ 的预编译包面向 Apple Silicon。解压后将 FolioTrail.app 拖到“应用程序”。如系统阻止打开，请核对来源与签名或自行构建。
- 动图为 Windows 实录，下方截图来自 macOS。Windows 11 曾完成本地源码构建和真实窗口重命名测试。未在本机验证 AppKit。Linux 仅检查过部分共享模块，没有桌面发行包。

## 双栏工作流

左栏保留项目，右栏查看另一个文件夹或 ZIP、TAR、TGZ 里的内容。支持部分文本预览。归档视图只读，解压遇到已有文件会中止，可能留下部分结果。alpha.3 通过 bsdtar 浏览 7z、ISO，RAR 由系统解码器决定，尚未验证。

<img src="docs/assets/hero-macos-zh-dark.png" alt="FolioTrail 2.0 macOS 简体中文深色双栏界面：实时 Git 分支胶囊、文件脏状态徽章与代码语法高亮预览" width="100%" />

| 操作 | Windows | macOS |
|---|---|---|
| 地址栏、当前目录筛选、搜索 | Ctrl+L、Ctrl+F、Ctrl+K | ⌘L、⌘F、⌘K |
| 新建标签、上级目录 | Ctrl+T、Alt+↑ | ⌘T、⌘↑ |
| 重命名 | F2 编辑主文件名 | ⌘⇧R 批量预览 |
| 撤销、重做 | Ctrl+Z、Ctrl+Y | ⌘Z、⌘⇧Z |

Windows 支持中英切换、Ctrl+J 查看近期操作、Ctrl+Shift+V 导入系统剪贴板的实体文件。Ctrl+C 和 Ctrl+X 也会向外部提供仅复制的文件列表。跨盘移动会被拒绝，请改用复制并核验。Windows 搜索可调用 Everything 的 es.exe，缺少工具时回退到目录扫描。macOS 使用本地扫描和 Spotlight 的 mdfind，提供 Git 状态和 Quick Look。两端功能有差异。

## 文件安全

复制先写临时路径并核对内容。撤销复制会保留同级 .foliotrail-undo-* 供重做，仍占用空间。副本被修改或目录非空时可能拒绝撤销。请保留 undo.redb，手工核对 .foliotrail-part-*。中断的撤销会隔离。部分失败的批次可能缺少整批撤销记录，永久删除不可恢复。请保留独立备份，尤其是涉及权限、备用流和跨盘移动时。

[验收记录](ACCEPTANCE.md) 区分目录枚举、筛选排序和完整复制的测试条件。基准不能代表所有硬件或界面响应时间。

## 从源码构建

Windows 11 · MSVC · Rust

~~~powershell
cargo build --locked --release -p core-ops -p app-win -p shell-host-win -p elev-worker-win
.\target\release\app-win.exe "$PWD\crates" "$PWD\tests"
~~~

macOS 14+ · Xcode Command Line Tools · Rust

~~~sh
./app-mac/build-mac.sh
open target/FolioTrail.app
~~~

[MIT](LICENSE) · [Contributing](CONTRIBUTING.md) · [Design](DESIGN_SYSTEM.md) · [Parity targets](PARITY_MATRIX.md)
