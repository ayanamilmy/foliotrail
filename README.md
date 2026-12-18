<div align="center">

<img src="docs/assets/logo.png" alt="FolioTrail Logo" width="112" height="112" />

# FolioTrail 2.0 · Alpha

A dual-pane file manager with a shared Rust core, Swift/AppKit on Mac and Win32/Direct2D on Windows.

[简体中文](README.zh-CN.md) · [Download alpha builds](https://github.com/ayanamilmy/foliotrail/releases) · [Acceptance](ACCEPTANCE.md)

<img src="docs/assets/FolioTrail-en.gif" alt="FolioTrail on Windows — filter files, preview images and browse a ZIP in the second pane" width="100%" />

</div>

## What's new in alpha.3

[CLI, recovery and Windows opt-in tools](benchmarks/USAGE.md) · [Measurements and limitations](benchmarks/RESULTS.md)

Both platforms include the trail CLI for merge planning, verification and offline search. On macOS it lives in FolioTrail.app/Contents/Helpers. Windows binaries are unsigned. The Mac app is ad hoc signed and not notarized.

## Quick start

Download a ZIP and the matching .sha256 from [Releases](https://github.com/ayanamilmy/foliotrail/releases/tag/v2.0.0-alpha.3). Compare the digest and try disposable files first. A matching checksum only verifies consistency.

- Windows 11 x64 — extract the whole Windows ZIP. Keep both helpers beside FolioTrail.exe and run it.
- macOS 14+ — the prebuilt archive targets Apple Silicon. Unzip and drag FolioTrail.app into Applications. If blocked, check the provenance and signature or build from source.
- The animation shows Windows and the screenshot below shows macOS. Local testing covered a Windows 11 source build and a real-window rename. AppKit has not been tested on this machine. Only selected shared crates have been checked for Linux. There is no Linux desktop release.

## Working in two panes

Keep a project open on the left and inspect another folder or a ZIP, TAR or TGZ archive on the right. Archive views are read-only and support selected text previews. Extraction stops on existing files and may leave partial results. Alpha.3 can browse 7z and ISO via bsdtar. RAR depends on the installed reader and remains unverified.

<img src="docs/assets/hero-macos-dark.png" alt="FolioTrail 2.0 macOS Dual-Pane Dark Mode with Git Badges and Syntax-Highlighted Preview" width="100%" />

| Action | Windows | macOS |
|---|---|---|
| Address, filter, search | Ctrl+L, Ctrl+F, Ctrl+K | ⌘L, ⌘F, ⌘K |
| New tab, parent | Ctrl+T, Alt+↑ | ⌘T, ⌘↑ |
| Rename | F2 for stem editing | ⌘⇧R for batch preview |
| Undo, redo | Ctrl+Z, Ctrl+Y | ⌘Z, ⌘⇧Z |

Windows offers English and Chinese, Ctrl+J for recent operations and Ctrl+Shift+V to import physical files from the system clipboard. Ctrl+C and Ctrl+X also export a copy-only file list. Cross-volume moves are refused. Use copy and verify the result. Windows can use Everything through es.exe and falls back to directory scanning. The Mac app uses local scanning and Spotlight via mdfind, with Git status and Quick Look. Features differ across platforms.

## Recovery limits

Copies use staging and content checks. Undo retains copies as .foliotrail-undo-* siblings for redo. They still occupy space. Edited copies and nonempty new directories can prevent undo. Keep undo.redb and inspect .foliotrail-part-* before recovery. Interrupted undo reservations are quarantined. Failed batches can lack complete undo records. Permanent deletion is irreversible. Keep independent backups, particularly for permissions, alternate streams and cross-volume moves.

[Verification notes](ACCEPTANCE.md) distinguish enumeration, filter and sort, and complete copy tests. These measurements do not predict UI latency on other machines.

## Build from source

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
