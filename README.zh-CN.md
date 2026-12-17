<div align="center">

<img src="docs/assets/logo.png" alt="FolioTrail Logo" width="112" height="112" />

# FolioTrail 2.0

**极速、永不卡死的原生双平台文件管理器 —— Rust 安全内核 + macOS 原生 Swift/AppKit & Windows 原生 Win32 Direct2D**

*拒绝 Electron，拒绝 WebView，主线程零磁盘 I/O，兼顾原生质感与极客效率。*

[![CI](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml/badge.svg?branch=v2-rust)](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ayanamilmy/foliotrail?include_prereleases&color=2563EB&label=立即下载)](https://github.com/ayanamilmy/foliotrail/releases)
[![Platforms](https://img.shields.io/badge/macOS%2014%2B%20%7C%20Windows%2011-原生构建-0F172A?logo=apple)](https://github.com/ayanamilmy/foliotrail/releases)
[![Rust](https://img.shields.io/badge/Rust-1.80%2B-orange?logo=rust)](Cargo.toml)
[![License](https://img.shields.io/badge/License-MIT-34D399)](LICENSE)

[**English**](README.md) · [**下载最新安装包**](https://github.com/ayanamilmy/foliotrail/releases) · [**验收与差距记录**](ACCEPTANCE.md) · [**设计规范**](DESIGN_SYSTEM.md) · [**功能对标清单**](PARITY_MATRIX.md)

<br />

<img src="docs/assets/hero-macos-zh-dark.png" alt="FolioTrail 2.0 macOS 简体中文深色双栏界面：实时 Git 分支胶囊、文件脏状态徽章与代码语法高亮预览" width="100%" />

</div>

---

## 为什么选择 FolioTrail？

系统自带的文件管理器（访达 / 资源管理器）常年缺少双栏分屏、极速搜索、Git 状态、压缩包直接浏览和批量重命名；而市面上许多第三方替代品要么基于 Electron 笨重耗电，要么使用非原生自绘框架，丢失了系统的毛玻璃质感、Quick Look 快速查看、原生双向拖拽和中文输入法体验。

**FolioTrail 选择全都要。** 核心引擎全部采用 **`#![forbid(unsafe_code)]` 纯安全 Rust** 编写，并为两大桌面系统分别打造**薄而纯粹的原生界面壳**：
- **macOS 14+**：原生 **Swift + AppKit**（`NSVisualEffectView` 毛玻璃、SF Symbols、`QLThumbnailGenerator` Retina 缩略图、`PDFKit` 交互式 PDF、原生 `QLPreviewPanel` 快速查看、内核级 `EVFILT_VNODE` 零轮询监听、与访达双向拖拽与剪贴板互通、**原生简体中文 / English 实时免重启切换**）。
- **Windows 11**：原生 **Win32 + Direct2D / DirectWrite / Mica Alt**，搭配进程外 COM 沙箱（`shell-host-win`）与用户确认的最小权限 UAC 助手（`elev-worker-win`）。

### 核心能力对比

| 功能特性 | **FolioTrail 2.0** | macOS 访达 | Windows 资源管理器 | Arke | RustyFiles |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **100% 系统原生 UI 引擎** | **Swift/AppKit + Win32 Direct2D** | AppKit | WinUI/Win32 | GPUI (非原生) | 自绘 |
| **macOS + Windows 双端原生支持** | **双端一等公民** | 仅 macOS | 仅 Windows | 仅 Win/Linux | Win (+ Mac Beta) |
| **永不卡死异步 I/O 与分栏隔离** | **支持** | 不支持 | 不支持 | 支持 | 支持 |
| **双栏分屏 + Commander 效率键 (`Tab`/`F5`/`F6`)** | **支持** | 不支持 | 不支持 | 支持 | 支持 |
| **实时 Git 分支胶囊 & 文件夹脏状态向上聚合** | **支持** | 不支持 | 不支持 | 部分 | 支持 |
| **压缩包当文件夹直接浏览 (ZIP/TAR/TGZ) + 包内预览** | **支持** | 不支持 | 有限支持 | 不支持 | 支持 |
| **可视化批量重命名 + 单步 WAL `⌘Z` 原子撤销** | **支持**（两阶段防交换冲突） | 基础 | 不支持 | 不支持 | 不支持 |
| **原生 Retina 缩略图、PDFKit、代码高亮与快速查看** | **支持**（`空格` / `⇧空格`） | 支持 | 有限支持 | 不支持 | 自绘 |
| **双模命令面板（搜文件 `⌘K` + 搜命令 `⌘⇧P`）** | **支持**（支持中英双语模糊检索） | 不支持 | 不支持 | 仅搜文件 | 支持 |
| **完整简体中文界面 & 一键切换中/英** | **支持**（默认中文） | 跟随系统 | 跟随系统 | 仅英文 | 仅英文 |

<details>
<summary><strong>点击查看浅色模式实机截图（原生毛玻璃、实时文件夹大小统计与代码高亮）</strong></summary>
<br />
<img src="docs/assets/hero-macos-light.png" alt="FolioTrail 2.0 浅色模式" width="100%" />
</details>

---

## 核心亮点

### 1. 亚毫秒级响应，告别转圈与假死
- **数据导向 `StringArena` + SoA 内存布局**：专为 10 万～50 万级大目录设计，零逐项堆字符串分配，内置自然数字排序。
- **版本号增量同步（Delta Sync）**：在超大目录中上下键移动或框选仅传输 `<2 KB` 增量状态并仅重绘可见行（`<0.2ms`）。
- **内核级文件实时监听**：macOS 基于 `EVFILT_VNODE`（`DispatchSource`）、Windows 基于 `ReadDirectoryChangesW` 并内置 75–85ms 原子保存事件合并，空闲 CPU 占用 `0%`，终端或 IDE 修改文件瞬间同步。
- **独立窗格取消令牌**：左栏访问慢速 NAS/SMB 时，右栏依旧保持丝滑 120Hz 响应。

### 2. 为开发者量身打造的日常体验
- **异步零阻塞 Git 引擎**：非 Git 目录零进程启动（`<0.1ms`）；进入 Git 仓库后自动在工具栏展示分支名、`↑领先 ↓落后` 与脏文件数，列表逐行标记 `M`/`A`/`U`/`D`/`R`/`!`/`I`，并**自动把脏状态聚合到父文件夹**，点击分支胶囊一键在仓库根目录打开终端。
- **双模极速面板（`⌘K` 搜文件 / `⌘⇧P` 或 `>` 搜命令）**：融合本地模糊 BFS 与 Spotlight（`mdfind`）/ Everything（`es.exe`），并内置 24+ 条支持中英文双语模糊检索的快捷命令。
- **扁平化右键菜单**：一键在 **终端 / VS Code / Cursor / 访达** 中打开，绝不层层折叠。

### 3. 压缩包虚拟文件系统（Archive VFS）
- 双击 `.zip`、`.tar`、`.tar.gz`、`.tgz`、`.jar`、`.whl`、`.epub` 即可像普通文件夹一样直接浏览、排序、筛选与面包屑跳转。
- **免解压直接预览包内代码和文本文件**。
- 右键一键解压到当前位置或子文件夹（内置严格 **Zip-Slip 路径穿越防护**），或一键将选中项压缩为 ZIP。

### 4. 原生富媒体预览与画廊视图
- **详细列表（`⌘1`）**、**Retina 缩略图网格（`⌘2`）**、**画廊胶片视图（`⌘3`）**，由系统硬件加速 `QLThumbnailGenerator` 异步解码缓存。
- **零延迟侧边预览栏（`空格`）**：高清图片（含像素分辨率）、`PDFKit` 交互式多页 PDF（含页数）、带行号的多语言代码语法高亮、音视频封面与时长。
- **系统原生快速查看（`⇧空格`）**：直接呼出 macOS `QLPreviewPanel`，方向键切换实时联动。

### 5. 事务级文件安全与原子批量重命名
- **可视化批量重命名（`⌘⇧R` 或多选后按 `F2`）**：支持正则查找替换、前后缀、序列编号、大小写与 `kebab`/`snake` 命名风格转换、实时冲突检测，底层采用两阶段防冲突提交（`a.txt ↔ b.txt` 互换也能无损完成），并支持**一键 `⌘Z` 整体原子撤销**。
- **持久化 WAL 撤销日志（`⌘Z` / `Ctrl+Z`）与操作历史（`Ctrl+J`）**：基于 `redb` 持久化存储、带校验的暂存复制、`CycleGuard` 防循环软链/联接点死循环。
- **原生双向拖拽与系统剪贴板同步**：支持跨栏拖拽、拖入子文件夹、拖到面包屑和边栏收藏夹、与访达/VS Code/浏览器互通，并支持边栏自定义收藏与移动硬盘安全推出。

---

## 快速上手

### 方式一：直接下载预编译版本（推荐）
前往 [**GitHub Releases**](https://github.com/ayanamilmy/foliotrail/releases) 下载对应平台压缩包：
- **macOS（Apple Silicon，macOS 14+）**：解压 `FolioTrail-macOS-arm64.zip`，将 `FolioTrail.app` 拖入「应用程序」即可使用。
  > 提示：测试版采用本地签名，如首次打开遇到系统未验证提示，在终端执行一次 `xattr -cr /Applications/FolioTrail.app` 即可。
- **Windows 11（x64）**：解压 `FolioTrail-Windows-x64.zip`（保持三个 `.exe` 在同一目录），直接运行 `FolioTrail.exe`，无需注册替换系统资源管理器。

### 方式二：从源码编译

#### macOS 14+
前置依赖：Rust 工具链（`rustup`，1.80+）与 Xcode 命令行工具（`swift` 5.9+）。

```bash
git clone https://github.com/ayanamilmy/foliotrail.git
cd foliotrail
chmod +x app-mac/build-mac.sh
./app-mac/build-mac.sh
open target/FolioTrail.app
```

#### Windows 11（MSVC）
```powershell
git clone https://github.com/ayanamilmy/foliotrail.git
cd foliotrail
cargo build --release -p app-win -p shell-host-win -p elev-worker-win
.\target\release\app-win.exe "$PWD\crates" "$PWD\tests"
```

---

## 常用快捷键速查

| 操作 | macOS | Windows |
| :--- | :--- | :--- |
| 全局极速搜文件 | `⌘K` | `Ctrl+K` |
| 命令启动器（中/英双语模糊检索） | `⌘⇧P`（或在搜索框输入 `>`） | — |
| 筛选当前目录 / 直接打字筛选 | `⌘F`（或直接敲字母） | `Ctrl+F` |
| 编辑地址栏 / 启动终端 | `⌘L` | `Ctrl+L` |
| 切换双栏分屏 / 切换焦点窗格 | `⌘\` · `Tab` | `Ctrl+\` |
| 复制 / 移动到另一栏 | `F5` · `F6` | 拖放到对侧窗格 |
| 切换视图（列表 / 网格 / 画廊） | `⌘1` · `⌘2` · `⌘3` | 工具栏切换 |
| 仅选文件名主干重命名 & 连续重命名 | `F2` · `Tab` / `⇧Tab` | `F2` · `Tab` / `Shift+Tab` |
| 可视化批量重命名（支持原子撤销） | `⌘⇧R`（或多选后按 `F2`） | — |
| 预览栏 / 系统原生快速查看 | `空格` · `⇧空格` | `空格` |
| 后退 / 前进 / 上层文件夹 | `⌘[` · `⌘]` · `⌘↑` | `Alt+←` · `Alt+→` · `Alt+↑` |
| 新建 / 关闭 / 恢复标签页 | `⌘T` · `⌘W` · `⌘⇧T` | `Ctrl+T` · `Ctrl+W` · `Ctrl+Shift+T` |
| 切换边栏 / 显示隐藏点文件 | `⌘B` · `⌘⇧.` | `Ctrl+B` |
| 创建副本 / 拷贝路径 / 显示简介 | `⌘D` · `⌘⇧C` · `⌘I` | `Alt+Enter` |
| WAL 撤销 / 重做 / 查看操作日志 | `⌘Z` · `⌘⇧Z` | `Ctrl+Z` · `Ctrl+Y` · `Ctrl+J` |
| 移到废纸篓 / 永久删除 | `⌘⌫` · `⌘⌥⌫` | `Del` · `Shift+Del` |

---

## 数据安全与测试说明

当前 `v2-rust` 分支处于积极演进的 **Alpha 阶段**（旧版 Python/PySide6 1.0 保存在 `main` 分支）。首次体验建议先使用测试文件目录，详细实测范围与已知限制请查看 [ACCEPTANCE.md](ACCEPTANCE.md)。

- **Windows 数据恢复说明**：默认配置与日志目录位于 `%LOCALAPPDATA%\FolioTrail`（可通过 `FOLIOTRAIL_PROFILE` 指定隔离目录）。请将 `undo.redb` 与同级 `.foliotrail-undo-*` 保留在一起；异常中断留下的 `.foliotrail-part-*` 未发布临时文件建议与源文件核实后再清理。
- **参与贡献**：欢迎提交 Issue 与 PR！请阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 与 [AGENTS.md](AGENTS.md)。

本项目基于 [MIT License](LICENSE) 开源。
