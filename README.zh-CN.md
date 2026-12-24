<div align="center">

<img src="docs/assets/logo.png" width="84" alt="FolioTrail 图标" />

# FolioTrail

**两边各 1,000 个文件，连总字节数（19,000 B）都完全一样——但其实有 10 份原件丢了。**

按文件内容追踪改名、移位、暗改和遗漏的原件，不怕整理完备份盘心里发虚。<br />
内置于零 Electron 的原生 Rust 双栏文件管理器（Windows & macOS），并附带跨平台只读 `trail` 命令行。

[![CI](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml/badge.svg)](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ayanamilmy/foliotrail?include_prereleases&label=release)](https://github.com/ayanamilmy/foliotrail/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platforms](https://img.shields.io/badge/platform-Windows%2011%20%7C%20macOS%2014%2B%20%7C%20Linux%20CLI-lightgrey)](https://github.com/ayanamilmy/foliotrail/releases)

[**在线互动体验（纯本地浏览器，零上传）**](https://ayanamilmy.github.io/foliotrail/#zh) · [下载桌面测试版](https://github.com/ayanamilmy/foliotrail/releases) · [English](README.md) · [文件历史指南](docs/FILE_HISTORY.md) · [已知限制与安全边界](docs/LIMITATIONS.md)

<p>
  <code>brew install --cask ayanamilmy/tap/foliotrail</code> &nbsp;·&nbsp; <code>scoop bucket add foliotrail https://github.com/ayanamilmy/scoop-bucket &amp;&amp; scoop install foliotrail</code>
</p>

<br />

![按内容核对动画：600 个原位相同、380 个改名或移位、10 个内容不同、10 个原件未找到](docs/assets/Folder-check-ZH.gif)

</div>

> [!NOTE]
> FolioTrail 目前处于早期预览阶段（`v2.0.0-alpha.5`）。无需安装即可在浏览器直接体验 1,000 文件核对（严格 CSP 零上传），或运行只读 `trail` 命令行。桌面预编译包暂未签名，请先在非关键目录试用并查阅 [已知限制与安全边界](docs/LIMITATIONS.md)。

---

## 一、按内容核对两个目录：在线 Demo & `trail` 只读命令行

换硬盘或整理照片时顺手改了名、分了目录，传统按路径 diff 会冒出几百行红字；如果只看“文件总数”和“总字节数”，**只要备份里多出几个无关文件，表面总数就能刚好凑齐**（上方样本中，10 个无关文件刚好让两边同为 `1,000` 个文件、`19,000` 字节）。

FolioTrail 直接按文件内容哈希穿透路径差异，一眼标出 **原位相同**、**改名或移位**、**内容变动** 和 **缺失原件**——支持在 [**在线互动演示**](https://ayanamilmy.github.io/foliotrail/#zh)、Windows 桌面界面以及跨平台独立命令行 **`trail`** 中使用：

```console
$ trail compare ./old ./backup
1,000 files checked  ✓ 600 identical  ↪ 380 relocated  ! 10 modified  ✗ 10 missing
Source: ./old
Target: ./backup

Modified (10):
  ! /report-0981.txt
  ...

Missing (10):
  ✗ /report-0991.txt
  ...

Relocated (380):
  ↪ /report-0601.txt -> /rearranged/new-0601.txt
  ...
```

通过管道重定向或传入 `--json` 时，自动输出完整结构化 JSON 供脚本与自动化审计使用；同时提供断盘离线检索（`trail index` / `trail audit`）与先审后写的安全合并（`trail plan` / `trail apply` / `trail verify`）。完整命令见 [benchmarks/USAGE.md](benchmarks/USAGE.md)，离线断网样本见 [FolioTrail-Demo.zip](docs/demo/FolioTrail-Demo.zip?raw=1)（[复现说明](docs/demo/README.md)）。

---

## 二、可视化文件历史：给任意文件夹装上时间机器（`Ctrl+Shift+H`）

> **删掉 700 个文件，覆盖剩下 300 个。全部恢复，再撤销这次恢复。**

在 Windows 版中按 **`Ctrl+Shift+H`**（或点击工具栏时钟按钮），即可为当前目录开启**文件历史**。底层是存储在原目录外部（`%LOCALAPPDATA%\FolioTrail\history\`）的 SHA-256 内容寻址去重 DAG——**绝不在你的文件夹里塞 `.git` 隐藏目录**，界面里也没有晦涩术语：

- **只读时间线 & 分支树（DAG）**：点击任意历史节点或 ★ 手动还原点都只是只读预览，不碰磁盘；不同整理方案像思维导图一样并存，支持三方合并与冲突预览。
- **任意时间点双栏对比**：直观标出新增、移除、修改以及移动/重命名的文件变化。
- **可逆的安全恢复**：恢复前先列出所有受影响路径，确认后先为当前状态自动创建还原点，再通过持久化日志执行恢复；恢复完若反悔，可直接点 **撤销这次恢复**。
- **增量去重省空间**：未改动文件复用清单条目，相同内容按 SHA-256 全盘只存一份，顶部实时展示真实占用和去重省下的空间。

<div align="center">

[![观看 30 秒文件历史恢复与撤销实录](docs/assets/FolioTrail-Cover-CN.png)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-CN.mp4)

[观看 30 秒加速实录（MP4）](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-CN.mp4) · [观看原速实录（MP4）](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-RealTime.mp4) · [文件历史完整指南](docs/FILE_HISTORY.md)

</div>

![深色模式下的文件历史时间线](docs/assets/history-timeline.png)

| 分支树：所有整理方案在同一张 DAG 上 | 任意两个时间点左右双栏对比 |
| :---: | :---: |
| ![文件历史分支树](docs/assets/history-branches.png) | ![文件历史对比模式](docs/assets/history-compare.png) |

<sub>*在 Windows 版中按 <b>F1</b> 可直接进入内置虚拟照片目录零风险练习；工具栏支持一键中英文实时切换。*</sub>

---

## 三、零 Electron 原生双栏文件管理器 & 对话框贴图助手

FolioTrail 用**共享 Rust 核心**驱动 **Windows（Win32 + Direct2D）** 与 **macOS（Swift + AppKit）** 纯原生界面，支持独立双栏多标签、非阻塞工作线程 I/O、压缩包直读（`ZIP`、`TAR`、`TGZ`、`7z`、`ISO`）、Git 分支与脏状态徽章以及代码高亮预览。

<img src="docs/assets/FolioTrail-zh.gif" alt="FolioTrail Windows 原生双栏实录：即时筛选、图片预览与右栏直接浏览 ZIP" width="100%" />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-macos-zh-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-macos-light.png" />
  <img src="docs/assets/hero-macos-zh-dark.png" alt="FolioTrail macOS 简体中文深色双栏界面：Git 分支胶囊、文件状态徽章与语法高亮预览" width="100%" />
</picture>

### Windows 悬浮文件对话框助手：传截图告别满桌面 `1.png`

遇到只给一个「选择文件」按钮、不支持直接粘贴截图的网站时，FolioTrail 的独立悬浮助手可无侵入连接标准 Windows「打开 / 保存」对话框（零 DLL 注入），按 `Ctrl+V` 直接把剪贴板图片填入文件框，或一键跳转到 FolioTrail 中已打开的目录，最后仍由你确认打开。

[看 15 秒实录（MP4）](docs/assets/FolioTrail-Assistant-15s.mp4?raw=1) · [验收记录](docs/acceptance/DIALOG_ASSISTANT_AND_COMPARE.md)

### 平台功能支持矩阵

| 核心能力 | Windows 11 (`Win32 / Direct2D`) | macOS 14+ (`Swift / AppKit`) | Linux (`CLI / Core`) |
| :--- | :---: | :---: | :---: |
| 共享 Rust 核心 & 非阻塞工作线程 I/O | ✅ | ✅ | ✅ |
| `trail` 命令行（按内容核对 / 离线索引 / 安全合并） | ✅ | ✅ *（位于 `.app/Contents/Helpers`）* | ✅ *（源码编译）* |
| 双栏多标签、即时筛选与归档 VFS 浏览 | ✅ | ✅ | — |
| Git 状态徽章与代码 / 图片预览 | ✅ *（支持一键暂存/取消）* | ✅ *（支持 Quick Look）* | — |
| 快速全局搜索 | ✅ Everything (`es.exe`) + 扫描 | ✅ Spotlight (`mdfind`) + 扫描 | — |
| 可视化文件历史（时间线 / DAG 分支树 / 可撤销恢复） | ✅ | 🚧 核心已就绪，AppKit 界面规划中 | — |
| 图形化目录核对与合并预览 | ✅ | 🚧 通过 `trail` 命令行使用 | — |
| 悬浮文件对话框助手（剪贴板贴图 / 快捷跳转） | ✅ | — | — |

<details>
<summary><strong>常用快捷键（Windows & macOS）</strong></summary>

| 操作 | Windows | macOS |
| :--- | :--- | :--- |
| 地址栏、当前目录筛选、全局搜索 | `Ctrl+L`、`Ctrl+F`、`Ctrl+K` | `⌘L`、`⌘F`、`⌘K` |
| 新建标签、返回上级目录 | `Ctrl+T`、`Alt+↑` | `⌘T`、`⌘↑` |
| 重命名 / 批量预览 | `F2`（仅选主文件名） | `⌘⇧R`（批量预览） |
| 撤销、重做 | `Ctrl+Z`、`Ctrl+Y` | `⌘Z`、`⌘⇧Z` |
| 文件历史 / 新手练习 / 近期操作 | `Ctrl+Shift+H` / `F1` / `Ctrl+J` | — |

</details>

---

## 架构设计

UI 渲染与文件 I/O 严格隔离，核心 Crate 强制 `#![forbid(unsafe_code)]`，全 Workspace 禁用 `clippy::unwrap_used`、`expect_used` 与 `panic`：

```text
┌─────────────────────────────┐    ┌────────────────────────────────┐
│       Windows 原生外壳       │    │         macOS 原生外壳          │
│   app-win (Win32/Direct2D)  │    │   app-mac (Swift / AppKit)     │
│   shell-host-win (COM 沙箱)  │    │   ffi-mac (C-ABI 静态库)        │
│   elev-worker-win (按需提权)  │    └───────────────┬────────────────┘
└──────────────┬──────────────┘                    │
               └─────────────────┬─────────────────┘
                                 ▼
┌───────────────────────────────────────────────────────────────────┐
│                      共享 Rust 核心工作区                          │
│  core-state · core-model · core-vfs · core-ops（含 trail CLI）     │
│  core-history (SHA-256 DAG) · core-git · core-index · core-watch  │
│  core-media · core-plugin · ui-tokens                             │
└───────────────────────────────────────────────────────────────────┘
```

在 Windows 11 本机基准实测（10 万文件目录样本，i5-14500HX）中，窗口响应约 **676 ms**，内存约 **151 MB RSS**，空闲 CPU **0.0%**。完整测试条件与原始日志见 [benchmarks/RESULTS.md](benchmarks/RESULTS.md)。

---

## 快速开始

### 一行命令安装（同时装好桌面端 + `trail` 命令行）

**macOS 14+（Apple Silicon · Homebrew）：**

```sh
brew install --cask ayanamilmy/tap/foliotrail
```

**Windows 11（x64 · Scoop）：**

```powershell
scoop bucket add foliotrail https://github.com/ayanamilmy/scoop-bucket
scoop install foliotrail
```

### 手动下载预编译压缩包

也可前往 [**GitHub Releases**](https://github.com/ayanamilmy/foliotrail/releases) 下载对应压缩包及同名 `.sha256` 校验文件：

- **Windows 11 (x64)**：解压完整的 `FolioTrail-Windows-x64.zip`（保持两个辅助程序与 `FolioTrail.exe` 同目录），运行 `FolioTrail.exe`。
- **macOS 14+ (Apple Silicon)**：解压 `FolioTrail-macOS-arm64.zip` 并将 `FolioTrail.app` 拖入「应用程序」。测试版采用临时签名、未经 Apple 公证，如遇系统提示请核对校验和或自行构建。

### 从源码构建

<details open>
<summary><strong>仅构建 <code>trail</code> 命令行（Windows / macOS / Linux）</strong></summary>

```sh
cargo build --locked --release -p core-ops --bin trail
./target/release/trail compare ./old ./backup
```

</details>

<details>
<summary><strong>Windows 11 桌面端（MSVC + Rust 1.80+）</strong></summary>

```powershell
cargo build --locked --release -p core-ops -p app-win -p shell-host-win -p elev-worker-win
.\target\release\app-win.exe "$PWD\crates" "$PWD\tests"
```

</details>

<details>
<summary><strong>macOS 14+ 桌面端（Xcode Command Line Tools + Rust 1.80+）</strong></summary>

```sh
./app-mac/build-mac.sh
open target/FolioTrail.app
```

</details>

---

## 文档与参与贡献

- **安全与边界**：[已知限制与安全边界](docs/LIMITATIONS.md) · [私密报告安全漏洞](SECURITY.md)
- **功能文档**：[文件历史指南](docs/FILE_HISTORY.md) · [历史架构设计](docs/HISTORY_DESIGN.md) · [命令行文档](benchmarks/USAGE.md)
- **工程与路线**：[测试路线图](ROADMAP.md) · [版本记录](CHANGELOG.md) · [基准实测](benchmarks/RESULTS.md) · [验收记录](docs/dev/ACCEPTANCE.md) · [设计规范](docs/dev/DESIGN_SYSTEM.md) · [对齐目标](docs/dev/PARITY_MATRIX.md)
- **反馈与共建**：欢迎查看 [CONTRIBUTING.md](CONTRIBUTING.md)、参与 [Discussions](https://github.com/ayanamilmy/foliotrail/discussions) 或提交 [实机测试反馈](https://github.com/ayanamilmy/foliotrail/issues/new?template=field_test.md)。

## 开源协议

基于 [MIT License](LICENSE) 开源。
