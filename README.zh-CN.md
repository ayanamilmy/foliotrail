<div align="center">

<img src="docs/assets/logo.png" width="84" alt="FolioTrail 图标" />

# FolioTrail

**用 Rust 打造的原生双栏文件管理器：内置文件夹时间机器（可视化分支历史）与按内容核对备份 — 零 Electron。**

[![CI](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml/badge.svg)](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ayanamilmy/foliotrail?include_prereleases&label=release)](https://github.com/ayanamilmy/foliotrail/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platforms](https://img.shields.io/badge/platform-Windows%2011%20%7C%20macOS%2014%2B-lightgrey)](https://github.com/ayanamilmy/foliotrail/releases)
[![Stack](https://img.shields.io/badge/built%20with-Rust%20%2B%20Win32%20Direct2D%20%2B%20Swift%20AppKit-orange)](#架构设计)

[**在线互动演示**](https://ayanamilmy.github.io/foliotrail/#zh) · [下载最新测试版](https://github.com/ayanamilmy/foliotrail/releases) · [English](README.md) · [文件历史指南](docs/FILE_HISTORY.md) · [命令行文档](benchmarks/USAGE.md) · [已知限制与安全边界](docs/LIMITATIONS.md)

<br />

<img src="docs/assets/FolioTrail-zh.gif" alt="FolioTrail Windows 原生双栏实录：即时筛选、图片预览与右栏直接浏览 ZIP" width="100%" />

</div>

> [!NOTE]
> FolioTrail 目前处于早期预览阶段（`v2.0.0-alpha.5`），桌面预编译包尚未签名。建议先在非关键目录体验，并阅读 [已知限制与安全边界](docs/LIMITATIONS.md) 了解双端进度与恢复规则。

---

## 为什么做 FolioTrail？

如今的现代文件管理器要么套壳 Electron / WebView 吃内存，要么只停留在基础浏览。FolioTrail 用**共享 Rust 核心**（全工作区禁用 `unwrap()` / `expect()` / `panic!`，零 UI 线程阻塞 I/O）分别驱动 **Windows（Win32 + Direct2D）** 与 **macOS（Swift + AppKit）** 原生界面，专注解决系统自带资源管理器一直没做好的三件事：

1. **给任何文件夹加上「可视化时间机器」（`Ctrl+Shift+H`）** — 底层是 SHA-256 内容寻址去重的 DAG，却不在目录里塞 `.git` 隐藏文件夹。像翻相册一样回看历史、像思维导图一样对比/合并不同整理方案，支持预览影响后恢复，且**恢复操作本身也能一键撤销**。*（Windows 原生界面已可用；共享核心已跨平台，macOS 界面规划中。）*
2. **按内容核对备份，不怕改名和挪目录（GUI + `trail` 命令行）** — 整理照片或换盘备份后，即使文件改了名、换了文件夹，也能按内容哈希精准识别「原位相同 / 改名或移位 / 同路径内容变更 / 原件丢失」，避免被表面一致的文件数和总大小误导。
3. **原生双栏效率工作流** — 独立双栏多标签、直接浏览压缩包（ZIP/TAR/TGZ/7z/ISO）、Git 分支与脏状态徽章、代码高亮预览，外加 Windows 悬浮文件对话框助手，解决网站只让选文件不让直接粘贴截图的痛点。

| 能力对比 | FolioTrail | 系统资源管理器 / Finder | Electron 文件管理器 | 传统文件夹对比工具 |
| :--- | :---: | :---: | :---: | :---: |
| **纯原生界面（零 Electron / WebView）** | ✅ Win32 Direct2D / AppKit | ✅ | ❌ | 因工具而异 |
| **双栏多标签 + 压缩包直接浏览** | ✅ | ❌ | 因工具而异 | ❌ |
| **可视化文件夹分支历史（不污染 `.git`）** | ✅ *（Windows）* | ❌ | ❌ | ❌ |
| **按内容核对（自动追踪改名与移位）** | ✅ GUI + CLI | ❌ | ❌ | 部分支持 |
| **MIT 开源** | ✅ | ❌ | 因工具而异 | 因工具而异 |

---

## 一、可视化文件历史：给普通文件夹加上撤销键与分支树

> **删掉 700 个文件，覆盖剩下 300 个。全部恢复，再撤销这次恢复。**

在 Windows 版中按 **`Ctrl+Shift+H`**（或点击工具栏时钟按钮），即可为当前目录开启**文件历史**。历史数据存放在 `%LOCALAPPDATA%\FolioTrail\history\`，绝不污染原目录，界面里也没有晦涩的 Git 术语：

- **只读时间线 & 分支树（DAG）**：点击任意历史节点或 ★ 手动还原点都只是只读预览，不会改动磁盘文件；可以在思维导图般的分支树上并存多种整理方案，并支持三方合并与冲突预览。
- **任意时间点双栏对比**：直观标出新增、移除、修改以及移动/重命名的文件变化。
- **可逆的安全恢复**：恢复前先列出所有受影响路径，确认后先为当前状态自动创建还原点，再通过持久化日志执行恢复；恢复后若后悔，可直接点 **撤销这次恢复**。
- **增量且去重**：未改动文件复用清单条目，相同内容按 SHA-256 只存一份，界面实时展示真实占用与去重节省的空间。

<div align="center">

[![观看 30 秒文件历史恢复与撤销实录](docs/assets/FolioTrail-Cover-CN.png)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-CN.mp4)

[观看 30 秒加速实录（MP4）](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-CN.mp4) · [观看原速实录（MP4）](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-RealTime.mp4) · [阅读文件历史完整指南](docs/FILE_HISTORY.md)

</div>

![深色模式下的文件历史时间线](docs/assets/history-timeline.png)

| 分支树：所有整理方案在同一张 DAG 上 | 任意两个时间点左右双栏对比 |
| :---: | :---: |
| ![文件历史分支树](docs/assets/history-branches.png) | ![文件历史对比模式](docs/assets/history-compare.png) |

<sub>*在 Windows 版中按 <b>F1</b> 即可使用内置虚拟照片目录零风险练习；工具栏支持一键中英文实时切换。*</sub>

---

## 二、按内容核对两个目录 & `trail` 只读命令行

> **两边各 1,000 个文件，连总字节数（19,000 B）都完全一样。备份真的齐了吗？**

换盘或整理照片时顺手改了名、分了类，传统按路径 diff 会冒出几百行红字。FolioTrail 按内容哈希逐项追踪，自动区分 **原位相同**、**改名或移位**、**内容不同** 和 **未找到的原件**——在下方样本中，一眼揪出被 10 个无关文件掩盖的 10 个改动文件和 10 份缺失原件。

<div align="center">

![按内容核对动画：600 个原位相同、380 个改名或移位、10 个内容不同、10 个原件未找到](docs/assets/Folder-check-ZH.gif)

</div>

### 零风险只读命令行（`trail`）

Windows 与 macOS 发布包均内置独立 `trail` 命令行工具（Linux 亦可直接源码编译），适合先做零风险只读核对、断盘索引检索以及先审后写的安全合并：

```sh
# 1. 只读按内容核对两个目录（输出结构化 JSON 报告）
trail compare ./old ./backup

# 2. 生成离线索引并跨盘审计，不触碰源文件
trail index old.json ./old
trail index backup.json ./backup
trail audit old.json backup.json

# 3. 先生成并人工审阅合并计划，再安全写入全新目录
trail plan merge-plan.json ./merged ./old ./backup
trail apply merge-plan.json <已审阅计划的SHA256>
trail verify merge-plan.json
```

**免安装直接在浏览器体验 1,000 文件样本（纯本地 SHA-256 计算、零上传）**：打开 [**在线互动演示**](https://ayanamilmy.github.io/foliotrail/#zh) 点击分类查看追踪路径，或直接选择本机两个文件夹做只读核对。需要完全断网复现可下载 [离线样本包 FolioTrail-Demo.zip](docs/demo/FolioTrail-Demo.zip?raw=1)（详见 [复现说明](docs/demo/README.md)）；完整命令参数见 [benchmarks/USAGE.md](benchmarks/USAGE.md)。

---

## 三、原生双栏工作流 & 文件对话框贴图助手

左栏保留当前工作目录，右栏打开目标备份或直接浏览 `ZIP`、`TAR`、`TGZ`、`7z`、`ISO` 归档内容，搭配实时 Git 分支胶囊、文件修改徽章与代码语法高亮预览。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-macos-zh-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-macos-light.png" />
  <img src="docs/assets/hero-macos-zh-dark.png" alt="FolioTrail macOS 简体中文深色双栏界面：Git 分支胶囊、文件状态徽章与语法高亮预览" width="100%" />
</picture>

### Windows 悬浮文件对话框助手：传截图不再往桌面存 `1.png`

遇到只给一个「选择文件」按钮、不支持直接粘贴截图的网站时，FolioTrail 的独立悬浮助手可无侵入连接标准 Windows「打开 / 保存」对话框（零 DLL 注入），按 `Ctrl+V` 即可把剪贴板图片直接填入文件框，或一键跳转到 FolioTrail 中已打开的目录，最后仍由你确认打开。

[看 15 秒实录（MP4）](docs/assets/FolioTrail-Assistant-15s.mp4?raw=1) · [验收记录](docs/acceptance/DIALOG_ASSISTANT_AND_COMPARE.md)

### 平台功能支持矩阵

| 核心能力 | Windows 11 (`Win32 / Direct2D`) | macOS 14+ (`Swift / AppKit`) | Linux (`CLI / Core`) |
| :--- | :---: | :---: | :---: |
| 共享 Rust 核心 & 非阻塞工作线程 I/O | ✅ | ✅ | ✅ |
| 双栏多标签、即时筛选与归档 VFS 浏览 | ✅ | ✅ | — |
| `trail` 命令行（按内容核对 / 离线索引 / 安全合并） | ✅ | ✅ *（位于 `.app/Contents/Helpers`）* | ✅ *（源码编译）* |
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

UI 渲染与文件 I/O 严格隔离，全 Rust Workspace 强制开启 `clippy::unwrap_used = "deny"`、`expect_used = "deny"` 与 `panic = "deny"`：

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

在 Windows 11 本机基准实测（10 万文件目录样本，i5-14500HX）中，窗口响应耗时约 **676 ms**，内存占用约 **151 MB RSS**，空闲 CPU **0.0%**。完整测试条件、原始日志与说明见 [benchmarks/RESULTS.md](benchmarks/RESULTS.md)。

---

## 快速开始

### 下载预编译包

前往 [**GitHub Releases**](https://github.com/ayanamilmy/foliotrail/releases) 下载对应压缩包及同名 `.sha256` 校验文件：

- **Windows 11 (x64)**：解压完整的 `FolioTrail-Windows-x64.zip`（保持两个辅助程序与 `FolioTrail.exe` 同目录），直接运行 `FolioTrail.exe`。
- **macOS 14+ (Apple Silicon)**：解压 `FolioTrail-macOS-arm64.zip` 并将 `FolioTrail.app` 拖入「应用程序」。测试版采用临时签名、未经 Apple 公证，如遇系统提示请核对校验和或通过下方源码自行构建。

### 从源码构建

<details open>
<summary><strong>Windows 11（MSVC + Rust 1.80+）</strong></summary>

```powershell
cargo build --locked --release -p core-ops -p app-win -p shell-host-win -p elev-worker-win
.\target\release\app-win.exe "$PWD\crates" "$PWD\tests"
```

</details>

<details>
<summary><strong>macOS 14+（Xcode Command Line Tools + Rust 1.80+）</strong></summary>

```sh
./app-mac/build-mac.sh
open target/FolioTrail.app
```

</details>

<details>
<summary><strong>仅构建 <code>trail</code> 命令行（Windows / macOS / Linux）</strong></summary>

```sh
cargo build --locked --release -p core-ops --bin trail
./target/release/trail --help
```

</details>

---

## 文档与参与贡献

- **安全与边界**：[已知限制与安全边界](docs/LIMITATIONS.md) · [私密报告安全漏洞](SECURITY.md)
- **功能文档**：[文件历史指南](docs/FILE_HISTORY.md) · [历史架构设计](docs/HISTORY_DESIGN.md) · [命令行文档](benchmarks/USAGE.md)
- **工程与路线**：[测试路线图](ROADMAP.md) · [版本记录](CHANGELOG.md) · [基准实测](benchmarks/RESULTS.md) · [验收记录](docs/dev/ACCEPTANCE.md) · [设计规范](docs/dev/DESIGN_SYSTEM.md) · [对齐目标](docs/dev/PARITY_MATRIX.md)
- **反馈与共建**：欢迎查看 [CONTRIBUTING.md](CONTRIBUTING.md) 或提交 [实机测试反馈](https://github.com/ayanamilmy/foliotrail/issues/new?template=field_test.md)。

## 开源协议

基于 [MIT License](LICENSE) 开源。
