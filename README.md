<div align="center">

<img src="docs/assets/logo.png" width="84" alt="FolioTrail logo" />

# FolioTrail

**Native Rust dual-pane file manager with built-in folder Time Machine and content-aware backup verification — zero Electron.**

[![CI](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml/badge.svg)](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ayanamilmy/foliotrail?include_prereleases&label=release)](https://github.com/ayanamilmy/foliotrail/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platforms](https://img.shields.io/badge/platform-Windows%2011%20%7C%20macOS%2014%2B-lightgrey)](https://github.com/ayanamilmy/foliotrail/releases)
[![Stack](https://img.shields.io/badge/built%20with-Rust%20%2B%20Win32%20Direct2D%20%2B%20Swift%20AppKit-orange)](#architecture)

[**Live Interactive Demo**](https://ayanamilmy.github.io/foliotrail/#en) · [Download Releases](https://github.com/ayanamilmy/foliotrail/releases) · [简体中文](README.zh-CN.md) · [File History Guide](docs/FILE_HISTORY.md) · [CLI Reference](benchmarks/USAGE.md) · [Known Limitations](docs/LIMITATIONS.md)

<br />

<img src="docs/assets/FolioTrail-en.gif" alt="FolioTrail native dual-pane file manager on Windows — instant filtering, image preview and inline ZIP browsing" width="100%" />

</div>

> [!NOTE]
> FolioTrail is in active early preview (`v2.0.0-alpha.5`). Desktop binaries are currently unsigned — test on non-critical folders first and review [Known Limitations](docs/LIMITATIONS.md) for platform coverage and safety boundaries.

---

## Why FolioTrail?

Most modern file managers wrap a web browser (Electron / WebView) or stop at basic browsing. FolioTrail pairs a **shared Rust core** (zero `unwrap()` / `expect()` / `panic!`, non-blocking worker I/O) with **true native UIs** — **Win32 + Direct2D** on Windows and **Swift + AppKit** on macOS — to solve three problems Explorer and Finder still leave behind:

1. **Visual Folder Time Machine (`Ctrl+Shift+H`)** — Incremental, SHA-256 deduplicated branching history for *any* folder, with zero hidden `.git` clutter inside your directories. Preview past states, explore branches like a mind map, restore with full impact preview, and even **undo a restore**. *(Windows UI available now; shared Rust core ready, macOS UI planned.)*
2. **Content-Aware Folder Diff & Safe Merge (`trail` CLI + GUI)** — Compare two directories by file content instead of fragile paths. Track renamed/relocated files, catch silently modified duplicates, and spot truly missing originals — even when file counts and total byte sizes match.
3. **Native Dual-Pane Productivity** — Independent tabs and worker threads per pane, inline archive browsing (ZIP/TAR/TGZ/7z/ISO), Git branch & dirty-status badges, syntax-highlighted preview, and a Windows floating file-dialog assistant for pasting clipboard screenshots directly into `<input type="file">` dialogs.

| | FolioTrail | Explorer / Finder | Electron File Managers | Traditional Folder Diff |
| :--- | :---: | :---: | :---: | :---: |
| **Native UI (Zero Electron / WebView)** | ✅ Win32 Direct2D / AppKit | ✅ | ❌ | Varies |
| **Dual-pane tabs + inline archive VFS** | ✅ | ❌ | Varies | ❌ |
| **Branching folder history (no `.git` clutter)** | ✅ *(Win)* | ❌ | ❌ | ❌ |
| **Content-aware diff (tracks renamed/moved files)** | ✅ GUI + CLI | ❌ | ❌ | Partial |
| **Open source (MIT)** | ✅ | ❌ | Varies | Varies |

---

## 1. Visual File History — Time Machine for Any Folder

> **700 deleted. 300 overwritten. Restore all 1,000 files — then undo the restore.**

Press **`Ctrl+Shift+H`** (or click the toolbar clock icon) on Windows to open **File History** for the active folder. Under the hood it runs a content-addressed SHA-256 DAG stored outside your tracked directory (`%LOCALAPPDATA%\FolioTrail\history\`), presented in plain language without Git jargon:

- **Read-only Timeline & Plans (DAG)** — Click any saved record or ★ manual restore point to browse that folder state without touching files on disk. View alternate reorganization plans as a visual branch tree and three-way merge between them.
- **Side-by-Side Diff** — Inspect added, removed, changed, and moved/renamed entries between any two points in time.
- **Reversible Restores** — Restoring is never a blind one-click overwrite: FolioTrail previews every affected path, automatically checkpoints your current state first, applies changes via a durable journal, and lets you **Undo this restore** with the same preview.
- **Deduplicated Storage** — Unchanged files reuse prior manifest entries, and identical payloads are stored once by SHA-256, showing exact disk usage and space saved.

<div align="center">

[![Watch 30-second File History restore & undo demo](docs/assets/FolioTrail-Cover-EN.png)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-EN.mp4)

[Watch 30-second demo (MP4)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-EN.mp4) · [Unaccelerated recording (MP4)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-RealTime.mp4) · [Read the File History Guide](docs/FILE_HISTORY.md)

</div>

![File History timeline](docs/assets/history-timeline.png)

| Branch tree: every plan in one DAG | Side-by-side comparison across time points |
| :---: | :---: |
| ![File History branch tree](docs/assets/history-branches.png) | ![File History compare mode](docs/assets/history-compare.png) |

<sub>*File History screenshots are currently shown in Simplified Chinese locale; the Windows app supports live English/Chinese switching. Press <b>F1</b> in-app to try the guided virtual-photo tutorial.*</sub>

---

## 2. Content-Aware Folder Comparison & `trail` CLI

> **1,000 files on each side. Identical byte count (19,000 B). Is the backup actually complete?**

Path-based diff breaks the moment you reorganize or rename photos and documents on a backup drive. FolioTrail compares by content to separate **Same path**, **Moved / Renamed**, **Changed**, and **Missing** originals — surfacing the 10 modified files and 10 missing originals masked by 10 unrelated files in the sample below.

<div align="center">

![Content-aware folder comparison detecting 600 unchanged, 380 relocated, 10 changed, and 10 missing files](docs/assets/Folder-check-EN.gif)

</div>

### Zero-risk read-only CLI (`trail`)

Both Windows and macOS releases include the standalone `trail` CLI (and it builds directly on Linux as well) for read-only verification, offline drive cataloging, and reviewed non-overwriting merges:

```sh
# 1. Read-only content-aware folder comparison (structured JSON output)
trail compare ./old ./backup

# 2. Index drives once and audit backups offline without touching originals
trail index old.json ./old
trail index backup.json ./backup
trail audit old.json backup.json

# 3. Review a non-overwriting merge plan before writing anything
trail plan merge-plan.json ./merged ./old ./backup
trail apply merge-plan.json <REVIEWED_PLAN_SHA256>
trail verify merge-plan.json
```

**Try the 1,000-file sample right in your browser (zero install, zero uploads):** launch the [**Live Interactive Demo**](https://ayanamilmy.github.io/foliotrail/#en) to inspect categories or test your own two local folders client-side via Web Crypto SHA-256. Prefer an offline archive? Download [FolioTrail-Demo.zip](docs/demo/FolioTrail-Demo.zip?raw=1) or see the [reproduction guide](docs/demo/README.md). Full CLI options live in [benchmarks/USAGE.md](benchmarks/USAGE.md).

---

## 3. Native Cross-Platform Workspace & Dialog Assistant

Keep a project open in one pane while inspecting a backup folder or browsing inside a `ZIP`, `TAR`, `TGZ`, `7z`, or `ISO` archive in the other — with Git branch capsules, dirty-status badges, and syntax-highlighted previews.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-macos-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-macos-light.png" />
  <img src="docs/assets/hero-macos-dark.png" alt="FolioTrail native macOS AppKit dual-pane interface with Git badges and syntax-highlighted preview" width="100%" />
</picture>

### Windows Floating File-Dialog Assistant

Tired of saving screenshots as `1.png` on your Desktop just because a web form only accepts a file picker? FolioTrail's floating assistant attaches to standard Windows **Open / Save** dialogs (no DLL injection) so you can press `Ctrl+V` to fill a clipboard image or jump straight to an open FolioTrail tab in one click. You always confirm **Open** yourself.

[Watch the 15-second demo (MP4)](docs/assets/FolioTrail-Assistant-15s.mp4?raw=1) · [Verification notes](docs/acceptance/DIALOG_ASSISTANT_AND_COMPARE.md)

### Platform Feature Matrix

| Capability | Windows 11 (`Win32 / Direct2D`) | macOS 14+ (`Swift / AppKit`) | Linux (`CLI / Core`) |
| :--- | :---: | :---: | :---: |
| Shared Rust core & non-blocking I/O | ✅ | ✅ | ✅ |
| Dual-pane tabs, instant filter & archive VFS | ✅ | ✅ | — |
| `trail` CLI (content compare, audit, safe merge) | ✅ | ✅ *(in `.app/Contents/Helpers`)* | ✅ *(build from source)* |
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

FolioTrail keeps UI rendering strictly decoupled from filesystem I/O and enforces workspace-wide `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]`:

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

In local Windows 11 diagnostic probes (`100,000`-file fixture, i5-14500HX), FolioTrail reached a responsive window in **~676 ms** at **~151 MB RSS** with **0.0% idle CPU**. See full methodology, raw JSONL logs, and caveats in [benchmarks/RESULTS.md](benchmarks/RESULTS.md).

---

## Quick Start

### Download Prebuilt Binaries

Grab the latest ZIP and companion `.sha256` from [**GitHub Releases**](https://github.com/ayanamilmy/foliotrail/releases):

- **Windows 11 (x64)**: Extract the full `FolioTrail-Windows-x64.zip` (keeping helper binaries alongside `FolioTrail.exe`) and launch `FolioTrail.exe`.
- **macOS 14+ (Apple Silicon)**: Unzip `FolioTrail-macOS-arm64.zip` and drag `FolioTrail.app` into `/Applications`. Because preview builds are ad-hoc signed rather than notarized, inspect provenance/checksums or build from source below.

### Build from Source

<details open>
<summary><strong>Windows 11 (MSVC + Rust 1.80+)</strong></summary>

```powershell
cargo build --locked --release -p core-ops -p app-win -p shell-host-win -p elev-worker-win
.\target\release\app-win.exe "$PWD\crates" "$PWD\tests"
```

</details>

<details>
<summary><strong>macOS 14+ (Xcode Command Line Tools + Rust 1.80+)</strong></summary>

```sh
./app-mac/build-mac.sh
open target/FolioTrail.app
```

</details>

<details>
<summary><strong><code>trail</code> CLI only (Windows / macOS / Linux)</strong></summary>

```sh
cargo build --locked --release -p core-ops --bin trail
./target/release/trail --help
```

</details>

---

## Documentation & Community

- **Safety & Scope**: [Known Limitations](docs/LIMITATIONS.md) · [Security Policy](SECURITY.md)
- **Deep Dives**: [File History Guide](docs/FILE_HISTORY.md) · [History Design Note](docs/HISTORY_DESIGN.md) · [CLI Usage](benchmarks/USAGE.md)
- **Engineering & Testing**: [Testing Roadmap](ROADMAP.md) · [Changelog](CHANGELOG.md) · [Benchmarks](benchmarks/RESULTS.md) · [Acceptance Log](docs/dev/ACCEPTANCE.md) · [Design System](docs/dev/DESIGN_SYSTEM.md) · [Parity Targets](docs/dev/PARITY_MATRIX.md)
- **Get Involved**: Found a bug or want to test on your machine? Check [CONTRIBUTING.md](CONTRIBUTING.md) or [open a field-test report](https://github.com/ayanamilmy/foliotrail/issues/new?template=field_test.md).

## License

Released under the [MIT License](LICENSE).
