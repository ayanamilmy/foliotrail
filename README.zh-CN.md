<div align="center">

<img src="docs/assets/logo.png" alt="FolioTrail Logo" width="112" height="112" />

# FolioTrail 2.0 · Alpha

双栏文件管理器，分别使用 Swift/AppKit 和 Win32/Direct2D，共享 Rust 核心。

[English](README.md) · [下载测试版](https://github.com/ayanamilmy/foliotrail/releases) · [Acceptance](ACCEPTANCE.md)

<img src="docs/assets/FolioTrail-zh.gif" alt="FolioTrail Windows 实录，展示即时筛选、图片预览和右栏 ZIP 浏览" width="100%" />

</div>

## alpha.3 更新

[合并、恢复和可选 Windows 工具](benchmarks/USAGE.md) · [实测与限制](benchmarks/RESULTS.md)

两端均附带 trail 命令行工具，支持合并预览、校验和离线搜索。Mac 版位于 FolioTrail.app/Contents/Helpers。Windows 程序未签名，Mac 应用采用临时签名，未经 Apple 公证。

## 快速开始

在 [Releases](https://github.com/ayanamilmy/foliotrail/releases/tag/v2.0.0-alpha.3) 下载对应 ZIP 和同名 .sha256。先比对摘要，再用临时文件试用。摘要只能验证文件一致性。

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
