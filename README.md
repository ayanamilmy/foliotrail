<div align="center">

<img src="docs/assets/logo.png" alt="FolioTrail Logo" width="112" height="112" />

# FolioTrail 2.0

**Ultra-fast, crash-proof native file manager powered by Rust + Native Swift/AppKit (macOS) & Win32 Direct2D (Windows).**

*No Electron. No WebView. Zero UI-thread I/O. Native speed & platform craft.*

[![CI](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml/badge.svg?branch=v2-rust)](https://github.com/ayanamilmy/foliotrail/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/ayanamilmy/foliotrail?include_prereleases&color=2563EB&label=Download)](https://github.com/ayanamilmy/foliotrail/releases)
[![Platforms](https://img.shields.io/badge/macOS%2014%2B%20%7C%20Windows%2011-native-0F172A?logo=apple)](https://github.com/ayanamilmy/foliotrail/releases)
[![Rust](https://img.shields.io/badge/Rust-1.80%2B-orange?logo=rust)](Cargo.toml)
[![License](https://img.shields.io/badge/License-MIT-34D399)](LICENSE)

[**简体中文**](README.zh-CN.md) · [**Download Latest Release**](https://github.com/ayanamilmy/foliotrail/releases) · [**Verified Behavior & Gaps**](ACCEPTANCE.md) · [**Design System**](DESIGN_SYSTEM.md) · [**Parity Matrix**](PARITY_MATRIX.md)

<br />

<img src="docs/assets/hero-macos-dark.png" alt="FolioTrail 2.0 macOS Dual-Pane Dark Mode with Git Badges and Syntax-Highlighted Preview" width="100%" />

</div>

---

## Why FolioTrail?

Modern file managers usually force an unfair trade-off: **native OS managers** (Finder / File Explorer) lack dual-pane workflows, instant search, Git status, archive browsing, and batch rename; **cross-platform replacements** rely on Electron or custom non-native UI toolkits that lose native vibrancy, Quick Look, drag-and-drop, and IME polish.

**FolioTrail refuses to compromise.** Every core engine (`core-model`, `core-state`, `core-vfs`, `core-ops`, `core-index`, `core-watch`, `core-media`, `core-plugin`) is written in **`#![forbid(unsafe_code)]` Rust**, while each OS gets a **thin, genuine native shell**:
- **macOS 14+**: Native **Swift + AppKit** (`NSVisualEffectView` vibrancy, SF Symbols, `QLThumbnailGenerator`, `PDFKit`, native `QLPreviewPanel`, kernel `EVFILT_VNODE` watcher, bidirectional Finder Drag & Drop, **简体中文 / English live switch**).
- **Windows 11**: Native **Win32 + Direct2D / DirectWrite / Mica Alt** with out-of-process COM sandbox (`shell-host-win`) and user-confirmed UAC helper (`elev-worker-win`).

### At-a-Glance Comparison

| Capability | **FolioTrail 2.0** | macOS Finder | Windows Explorer | Arke | RustyFiles |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **100% Native OS UI Shell** | **Swift/AppKit + Win32 Direct2D** | AppKit | WinUI/Win32 | GPUI (non-native) | Custom |
| **macOS + Windows Support** | **Both First-Class** | macOS only | Windows only | Windows / Linux | Windows (+ macOS beta) |
| **Zero-Freeze Async I/O & Per-Pane Isolation** | **Yes** | No | No | Yes | Yes |
| **Dual-Pane Split + Commander Keys (`Tab`/`F5`/`F6`)** | **Yes** | No | No | Yes | Yes |
| **Live Git Branch Pill & Folder Dirty Badges** | **Yes** | No | No | Partial | Yes |
| **Browse Archives as Folders (ZIP/TAR/TGZ) + In-Archive Preview** | **Yes** | No | Limited | No | Yes |
| **Visual Batch Rename with Single-Step WAL `⌘Z` Undo** | **Yes** (Two-phase swap-safe) | Basic | No | No | No |
| **Native Retina Thumbnails, PDFKit, Code Highlight & Quick Look** | **Yes** (`Space` / `⇧Space`) | Yes | Limited | No | Custom |
| **Dual-Mode Command Palette (Files `⌘K` + Commands `⌘⇧P`)** | **Yes** (Hybrid Fuzzy + Spotlight/Everything) | No | No | Search only | Yes |
| **Built-in Simplified Chinese & English UI** | **Yes** (Live Switch) | OS-wide | OS-wide | English | English |

<details>
<summary><strong>Preview Light Mode (Native macOS Vibrancy, Computed Folder Sizes & Syntax Highlighting)</strong></summary>
<br />
<img src="docs/assets/hero-macos-light.png" alt="FolioTrail 2.0 macOS Light Mode" width="100%" />
</details>

---

## Key Features

### 1. Sub-Millisecond Speed & Zero-Freeze Engine
- **Data-Oriented `StringArena` + SoA Storage**: Built for 100k–500k file directories with zero per-entry string allocations and natural numeric sorting.
- **Delta Revision Sync (`ffi-mac`)**: Arrow-key navigation and multi-selection transmit `<2 KB` diffs and repaint only visible rows (`<0.2ms`), never re-serializing giant folders.
- **Kernel-Level Live Watching**: Uses macOS `EVFILT_VNODE` (`DispatchSource`) and Windows `ReadDirectoryChangesW` with 75–85ms atomic-save coalescing — `0%` idle CPU, instant refresh when IDEs or terminals modify files.
- **Per-Pane Cancellation**: A stalled SMB/NAS volume in Pane A never slows down Pane B.

### 2. Crafted for Developers
- **Async Git Inspector**: Zero process spawns outside Git repos (`<0.1ms`). Inside repos, shows live branch, `↑ahead ↓behind`, dirty count, per-file `M`/`A`/`U`/`D`/`R`/`!`/`I` badges, and **propagates dirty status up to parent folders**.
- **Hybrid Fuzzy Search (`⌘K` / `Ctrl+K`) + Command Launcher (`⌘⇧P` / `>`)**: Merges instant local BFS fuzzy matching with macOS Spotlight (`mdfind`) / Windows Everything (`es.exe`), plus 24+ fuzzy-searchable commands.
- **Flattened Developer Context Menu**: One click to open in **Terminal**, **VS Code**, **Cursor**, or **Finder** — no buried submenus.

### 3. First-Class Archive VFS
- Double-click `.zip`, `.tar`, `.tar.gz`, `.tgz`, `.jar`, `.whl`, or `.epub` to browse inside like a native folder with full breadcrumbs, sorting, and filtering.
- Preview source code and text files **directly inside archives without extracting**.
- Extract here / to subfolder with strict **Zip-Slip path-traversal protection**, or compress any selection to ZIP with live throughput progress.

### 4. Rich Native Preview, Thumbnails & Gallery
- **Details (`⌘1`)**, **Retina Thumbnail Grid (`⌘2`)**, and **Filmstrip Gallery (`⌘3`)** powered by hardware-accelerated `QLThumbnailGenerator` caching.
- **Live Preview Pane (`Space`)**: High-res images with pixel dimensions, interactive `PDFKit` PDF rendering with page count, syntax-highlighted code with line numbers, and async `AVFoundation` video/audio duration.
- **Native macOS Quick Look (`⇧Space`)**: Full system `QLPreviewPanel` synced live as you arrow through files.

### 5. Crash-Proof File Ops & Atomic Batch Rename
- **Visual Batch Rename (`⌘⇧R` or `F2` with multi-select)**: Regex Find & Replace, Prefix/Suffix, Sequential Numbering, and Case Transforms with live conflict preview and collision-free two-phase commits (even `a.txt ↔ b.txt` swaps!).
- **Persistent WAL Undo/Redo (`⌘Z` / `Ctrl+Z`) & Operation Ledger (`Ctrl+J`)**: Backed by `redb` with staged copies, `CycleGuard` symlink-loop protection, and single-keystroke undo across folders and batch renames.
- **Native Bidirectional Drag & Drop + System Clipboard Sync**: Drag seamlessly between panes, into subfolders, onto breadcrumbs/sidebar bookmarks, or to and from Finder / VS Code / Chrome.

---

## Quick Start

### Option 1: Download Prebuilt Binary (Recommended)
Grab the latest release from [**GitHub Releases**](https://github.com/ayanamilmy/foliotrail/releases):
- **macOS (Apple Silicon, macOS 14+)**: Unzip `FolioTrail-macOS-arm64.zip` and drag `FolioTrail.app` into `/Applications`.
  > Note: Since alpha builds are ad-hoc signed, if macOS Gatekeeper warns on first launch, run `xattr -cr /Applications/FolioTrail.app` once.
- **Windows 11 (x64)**: Unzip `FolioTrail-Windows-x64.zip` (keep `FolioTrail.exe`, `shell-host-win.exe`, and `elev-worker-win.exe` together) and launch `FolioTrail.exe`.

### Option 2: Build from Source

#### macOS 14+ (Apple Silicon / Intel)
Prerequisites: Rust (`rustup`, 1.80+) and Xcode Command Line Tools (`swift` 5.9+).

```bash
git clone https://github.com/ayanamilmy/foliotrail.git
cd foliotrail
chmod +x app-mac/build-mac.sh
./app-mac/build-mac.sh
open target/FolioTrail.app
```

#### Windows 11 (MSVC)
```powershell
git clone https://github.com/ayanamilmy/foliotrail.git
cd foliotrail
cargo build --release -p app-win -p shell-host-win -p elev-worker-win
.\target\release\app-win.exe "$PWD\crates" "$PWD\tests"
```

---

## Keyboard Shortcuts

| Action | macOS | Windows |
| :--- | :--- | :--- |
| Global Instant File Search | `⌘K` | `Ctrl+K` |
| Command Launcher (`>`) | `⌘⇧P` | — |
| Inline Filter / Type-to-Filter | `⌘F` (or just type) | `Ctrl+F` |
| Edit Path / Launch Terminal | `⌘L` | `Ctrl+L` |
| Toggle Dual-Pane / Switch Pane | `⌘\` · `Tab` | `Ctrl+\` |
| Copy / Move to Other Pane | `F5` · `F6` | Drag to other pane |
| Views (Details / Grid / Gallery) | `⌘1` · `⌘2` · `⌘3` | Toolbar cycle |
| Inline Rename (Stem-only + Chain) | `F2` · `Tab` / `⇧Tab` | `F2` · `Tab` / `Shift+Tab` |
| Visual Batch Rename | `⌘⇧R` (or `F2` multi-select) | — |
| Preview Pane / Native Quick Look | `Space` · `⇧Space` | `Space` |
| Back / Forward / Up to Parent | `⌘[` · `⌘]` · `⌘↑` | `Alt+←` · `Alt+→` · `Alt+↑` |
| New / Close / Reopen Tab | `⌘T` · `⌘W` · `⌘⇧T` | `Ctrl+T` · `Ctrl+W` · `Ctrl+Shift+T` |
| Toggle Sidebar / Hidden Files | `⌘B` · `⌘⇧.` | `Ctrl+B` |
| Duplicate / Copy Path / Get Info | `⌘D` · `⌘⇧C` · `⌘I` | `Alt+Enter` |
| WAL Undo / Redo / Journal History | `⌘Z` · `⌘⇧Z` | `Ctrl+Z` · `Ctrl+Y` · `Ctrl+J` |
| Move to Trash / Permanent Delete | `⌘⌫` · `⌘⌥⌫` | `Del` · `Shift+Del` |

---

## Architecture

```mermaid
flowchart TB
    subgraph Shells["Thin Native OS Shells (Zero Direct File I/O)"]
        MAC["app-mac<br/>Swift + AppKit · Vibrancy · PDFKit · Quick Look"]
        WIN["app-win<br/>Win32 + Direct2D · DirectWrite · Mica Alt"]
        SH["shell-host-win / elev-worker-win<br/>Out-of-Process COM & UAC Sandboxes"]
    end

    FFI["ffi-mac (Panic-Safe C-ABI + Delta Revision Sync)"]
    OSW["os-win (Safe RAII Win32 / NTFS / Restart Manager)"]

    subgraph Core["Shared OS-Agnostic Rust Core (#![forbid(unsafe_code)])"]
        STATE["core-state<br/>Deterministic UI State Machine"]
        MODEL["core-model<br/>VfsPath (Local/Archive/UNC/WSL) · StringArena SoA"]
        TOKENS["ui-tokens<br/>Semantic Dark/Light Design Tokens"]
        VFS["core-vfs<br/>Async LocalVfs + Archive VFS (ZIP/TAR/GZ)"]
        OPS["core-ops<br/>Staged Copy · Two-Phase Batch Rename · redb WAL"]
        IDX["core-index<br/>Git Status Engine · Hybrid Fuzzy Search · Folder Sizes"]
        WATCH["core-watch · core-media · core-plugin<br/>Coalesced Watcher · LMDB Cache · Fuel-Bounded WASM"]
    end

    MAC --> FFI --> Core
    WIN --> Core
    WIN --> OSW
    WIN --> SH
```

---

## Testing, Alpha Status & Safety

FolioTrail 2.0 is currently in **active alpha** (`v2-rust` branch; the legacy Python/PySide6 1.0 codebase remains preserved on `main`). Please test first with disposable files before adopting it for mission-critical data.

- See [ACCEPTANCE.md](ACCEPTANCE.md) for the transparent verification ledger, torture-suite benchmarks, and known platform gaps.
- **Verification commands**:
  - macOS: `cargo test -p core-model -p core-state -p ui-tokens -p core-vfs -p core-ops -p core-watch -p core-index -p core-media -p core-plugin -p ffi-mac`
  - Windows: `cargo test --workspace` and `cargo run -p ui-gallery -- --out target/ui-snapshots`
- **Windows Recovery Note**: Default profile lives at `%LOCALAPPDATA%\FolioTrail` (override with `FOLIOTRAIL_PROFILE`). Keep `undo.redb` together with sibling `.foliotrail-undo-*` entries; interrupted `.foliotrail-part-*` files are left unpublished for manual verification.

---

## Contributing & License

Contributions, bug reports, and feature ideas are warmly welcomed! See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md).

Released under the [MIT License](LICENSE).
