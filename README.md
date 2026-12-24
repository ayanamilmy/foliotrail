<div align="center">

<img src="docs/assets/logo.png" width="84" alt="FolioTrail logo" />

# FolioTrail

**Both folders contain 1,000 files. Both are exactly 19,000 bytes. But 10 originals are missing.**

Find missing, modified, and relocated files by content — even after renaming or reorganizing entire folders.<br />
Ships as a native Rust dual-pane file manager (Windows & macOS, zero Electron) and standalone `trail` CLI.

[![CI](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml/badge.svg)](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ayanamilmy/foliotrail?include_prereleases&label=release)](https://github.com/ayanamilmy/foliotrail/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platforms](https://img.shields.io/badge/platform-Windows%2011%20%7C%20macOS%2014%2B%20%7C%20Linux%20CLI-lightgrey)](https://github.com/ayanamilmy/foliotrail/releases)

[**Try the Interactive Demo (Browser, Zero Uploads)**](https://ayanamilmy.github.io/foliotrail/#en) · [Download Desktop Preview](https://github.com/ayanamilmy/foliotrail/releases) · [简体中文](README.zh-CN.md) · [File History Guide](docs/FILE_HISTORY.md) · [Known Limitations](docs/LIMITATIONS.md)

<p>
  <code>brew install --cask ayanamilmy/tap/foliotrail</code> &nbsp;·&nbsp; <code>scoop bucket add foliotrail https://github.com/ayanamilmy/scoop-bucket &amp;&amp; scoop install foliotrail</code>
</p>

<br />

![Content-aware folder comparison detecting 600 unchanged, 380 relocated, 10 modified, and 10 missing files](docs/assets/Folder-check-EN.gif)

</div>

> [!NOTE]
> FolioTrail is in active early preview (`v2.0.0-alpha.5`). You can test the 1,000-file check right now in your browser (strict CSP `connect-src 'none'`, zero uploads) or run the read-only `trail` CLI. Desktop binaries are currently unsigned — test on non-critical folders first and see [Known Limitations](docs/LIMITATIONS.md).

---

## 1. Content-Aware Backup Check — Browser Demo & `trail` CLI

Path-based diff breaks the moment you rename or reorganize photos and documents on a backup drive, and matching file counts or total byte sizes can still hide missing originals (in the sample above, 10 unrelated files make both sides total `1,000` files and `19,000` bytes).

FolioTrail hashes file contents to separate **identical**, **relocated/renamed**, **modified**, and **missing** files — available directly in the [Live Interactive Demo](https://ayanamilmy.github.io/foliotrail/#en), the Windows GUI, and the standalone cross-platform **`trail`** CLI:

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

When piped or passed `--json`, `trail compare` outputs a structured JSON report for scripts and audits. It also includes offline drive cataloging (`trail index` / `trail audit`) and reviewed, non-overwriting merges (`trail plan` / `trail apply` / `trail verify`). See [benchmarks/USAGE.md](benchmarks/USAGE.md) for full CLI docs, or grab the [offline demo kit](docs/demo/FolioTrail-Demo.zip?raw=1) ([reproduction steps](docs/demo/README.md)).

---

## 2. Visual Folder Time Machine — Undo an Entire Folder (`Ctrl+Shift+H`)

> **700 deleted. 300 overwritten. Restore all 1,000 files — then undo the restore.**

Press **`Ctrl+Shift+H`** (or click the toolbar clock icon) on Windows to open **File History** for the active folder. Under the hood it runs a content-addressed SHA-256 DAG stored outside your tracked directory (`%LOCALAPPDATA%\FolioTrail\history\`) — **zero `.git` clutter** and plain-language UI:

- **Read-only Timeline & Plans (DAG)** — Click any saved record or ★ manual restore point to browse past folder states without touching disk. Keep multiple reorganization plans side by side as a visual branch tree and three-way merge them.
- **Side-by-Side Diff** — Inspect added, removed, modified, and moved/renamed entries between any two points in time.
- **Reversible Restores** — Every restore previews every affected path, automatically checkpoints your current state first, applies via a durable rollback journal, and lets you **Undo this restore** with the same preview.
- **Deduplicated Storage** — Unchanged files reuse manifest entries and identical payloads are stored once by SHA-256, showing exact disk usage and space saved.

<div align="center">

[![Watch 30-second File History restore & undo demo](docs/assets/FolioTrail-Cover-EN.png)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-EN.mp4)

[Watch 30-second demo (MP4)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-EN.mp4) · [Unaccelerated recording (MP4)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-RealTime.mp4) · [File History Guide](docs/FILE_HISTORY.md)

</div>

![File History timeline](docs/assets/history-timeline.png)

| Branch tree: every plan in one DAG | Side-by-side comparison across time points |
| :---: | :---: |
| ![File History branch tree](docs/assets/history-branches.png) | ![File History compare mode](docs/assets/history-compare.png) |

<sub>*File History screenshots are currently shown in Simplified Chinese locale; the Windows app supports live English/Chinese switching. Press <b>F1</b> in-app to practice safely on a built-in virtual photo set.*</sub>

---

## 3. Native Dual-Pane File Manager (Zero Electron)

FolioTrail pairs a **shared Rust core** with **true native OS UIs** — **Win32 + Direct2D** on Windows and **Swift + AppKit** on macOS — with independent tabs, non-blocking worker I/O, inline archive browsing (`ZIP`, `TAR`, `TGZ`, `7z`, `ISO`), Git branch/dirty badges, and syntax-highlighted previews.

<img src="docs/assets/FolioTrail-en.gif" alt="FolioTrail native dual-pane file manager on Windows — instant filtering, image preview and inline ZIP browsing" width="100%" />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-macos-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-macos-light.png" />
  <img src="docs/assets/hero-macos-dark.png" alt="FolioTrail native macOS AppKit dual-pane interface with Git badges and syntax-highlighted preview" width="100%" />
</picture>

### Windows Floating File-Dialog Assistant

Tired of saving screenshots as `1.png` on your Desktop just because a web form only accepts a file picker? FolioTrail's floating assistant attaches to standard Windows **Open / Save** dialogs (zero DLL injection) so you can press `Ctrl+V` to fill a clipboard image or jump straight to an open FolioTrail tab in one click. You always confirm **Open** yourself.

[Watch the 15-second demo (MP4)](docs/assets/FolioTrail-Assistant-15s.mp4?raw=1) · [Verification notes](docs/acceptance/DIALOG_ASSISTANT_AND_COMPARE.md)

### Platform Feature Matrix

| Capability | Windows 11 (`Win32 / Direct2D`) | macOS 14+ (`Swift / AppKit`) | Linux (`CLI / Core`) |
| :--- | :---: | :---: | :---: |
| Shared Rust core & non-blocking I/O | ✅ | ✅ | ✅ |
| `trail` CLI (content compare, audit, safe merge) | ✅ | ✅ *(in `.app/Contents/Helpers`)* | ✅ *(build from source)* |
| Dual-pane tabs, instant filter & archive VFS | ✅ | ✅ | — |
| Git status badges & code/image preview | ✅ *(+ stage/unstage all)* | ✅ *(+ Quick Look)* | — |
| Fast search integration | ✅ Everything (`es.exe`) + scan | ✅ Spotlight (`mdfind`) + scan | — |
| Visual File History (Timeline / DAG / Undo restore) | ✅ | 🚧 Core ready, AppKit UI planned | — |
| GUI Folder Compare & Safe Merge | ✅ | 🚧 Via `trail` CLI | — |
| Floating Open/Save Dialog Assistant | ✅ | — | — |

<details>
<summary><strong>Keyboard shortcuts (Windows & macOS)</strong></summary>

| Action | Windows | macOS |
| :--- | :--- | :--- |
| Address bar, filter, global search | `Ctrl+L`, `Ctrl+F`, `Ctrl+K` | `⌘L`, `⌘F`, `⌘K` |
| New tab, parent folder | `Ctrl+T`, `Alt+↑` | `⌘T`, `⌘↑` |
| Rename / batch preview | `F2` (stem editing) | `⌘⇧R` (batch preview) |
| Undo, redo | `Ctrl+Z`, `Ctrl+Y` | `⌘Z`, `⌘⇧Z` |
| File History / guided practice / recent ops | `Ctrl+Shift+H` / `F1` / `Ctrl+J` | — |

</details>

---

## Architecture

UI rendering is strictly decoupled from filesystem I/O, core crates enforce `#![forbid(unsafe_code)]`, and the entire Rust workspace denies `clippy::unwrap_used`, `clippy::expect_used`, and `clippy::panic`:

```text
┌─────────────────────────────┐    ┌────────────────────────────────┐
│   Windows Native Shell      │    │      macOS Native Shell        │
│   app-win (Win32/Direct2D)  │    │  app-mac (Swift / AppKit)      │
│   shell-host-win (COM box)  │    │  ffi-mac (C-ABI staticlib)     │
│   elev-worker-win (UAC)     │    └───────────────┬────────────────┘
└──────────────┬──────────────┘                    │
               └─────────────────┬─────────────────┘
                                 ▼
┌───────────────────────────────────────────────────────────────────┐
│                    Shared Rust Core Workspace                     │
│  core-state · core-model · core-vfs · core-ops (+ trail CLI)      │
│  core-history (SHA-256 DAG) · core-git · core-index · core-watch  │
│  core-media · core-plugin · ui-tokens                             │
└───────────────────────────────────────────────────────────────────┘
```

In local Windows 11 diagnostic probes (`100,000`-file fixture, i5-14500HX), FolioTrail reached a responsive window in **~676 ms** at **~151 MB RSS** with **0.0% idle CPU**. Full methodology and raw logs live in [benchmarks/RESULTS.md](benchmarks/RESULTS.md).

---

## Quick Start

### Install via Package Manager (Desktop App + `trail` CLI)

**macOS 14+ (Apple Silicon — Homebrew):**

```sh
brew install --cask ayanamilmy/tap/foliotrail
```

**Windows 11 (x64 — Scoop):**

```powershell
scoop bucket add foliotrail https://github.com/ayanamilmy/scoop-bucket
scoop install foliotrail
```

### Download Prebuilt ZIPs

Or grab the latest ZIP and companion `.sha256` directly from [**GitHub Releases**](https://github.com/ayanamilmy/foliotrail/releases):

- **Windows 11 (x64)**: Extract the full `FolioTrail-Windows-x64.zip` (keeping helper binaries alongside `FolioTrail.exe`) and launch `FolioTrail.exe`.
- **macOS 14+ (Apple Silicon)**: Unzip `FolioTrail-macOS-arm64.zip` and drag `FolioTrail.app` into `/Applications`. Because preview builds are ad-hoc signed rather than notarized, inspect provenance/checksums or build from source below.

### Build from Source

<details open>
<summary><strong><code>trail</code> CLI only (Windows / macOS / Linux)</strong></summary>

```sh
cargo build --locked --release -p core-ops --bin trail
./target/release/trail compare ./old ./backup
```

</details>

<details>
<summary><strong>Windows 11 Desktop (MSVC + Rust 1.80+)</strong></summary>

```powershell
cargo build --locked --release -p core-ops -p app-win -p shell-host-win -p elev-worker-win
.\target\release\app-win.exe "$PWD\crates" "$PWD\tests"
```

</details>

<details>
<summary><strong>macOS 14+ Desktop (Xcode Command Line Tools + Rust 1.80+)</strong></summary>

```sh
./app-mac/build-mac.sh
open target/FolioTrail.app
```

</details>

---

## Documentation & Community

- **Safety & Scope**: [Known Limitations](docs/LIMITATIONS.md) · [Security Policy](SECURITY.md)
- **Deep Dives**: [File History Guide](docs/FILE_HISTORY.md) · [History Design Note](docs/HISTORY_DESIGN.md) · [CLI Usage](benchmarks/USAGE.md)
- **Engineering & Testing**: [Testing Roadmap](ROADMAP.md) · [Changelog](CHANGELOG.md) · [Benchmarks](benchmarks/RESULTS.md) · [Acceptance Log](docs/dev/ACCEPTANCE.md) · [Design System](docs/dev/DESIGN_SYSTEM.md) · [Parity Targets](docs/dev/PARITY_MATRIX.md)
- **Get Involved**: Check [CONTRIBUTING.md](CONTRIBUTING.md), join [Discussions](https://github.com/ayanamilmy/foliotrail/discussions), or [open a field-test report](https://github.com/ayanamilmy/foliotrail/issues/new?template=field_test.md).

## License

Released under the [MIT License](LICENSE).
