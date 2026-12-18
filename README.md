<div align="center">

<img src="docs/assets/logo.png" alt="FolioTrail Logo" width="112" height="112" />

# FolioTrail 2.0 · Alpha

A dual-pane file manager with a shared Rust core, Swift/AppKit on Mac and Win32/Direct2D on Windows.

[简体中文](README.zh-CN.md) · [Download alpha builds](https://github.com/ayanamilmy/foliotrail/releases) · [Acceptance](ACCEPTANCE.md)

**700 deleted. 300 overwritten. Restore all 1,000 files, then undo the restore.**

[![700 deleted. 300 overwritten. Restore all 1,000 files, then undo the restore.](docs/assets/FolioTrail-Cover-EN.png)](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-EN.mp4)

[Watch the 30-second demo](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-EN.mp4) · [Real-time recording](https://raw.githubusercontent.com/ayanamilmy/foliotrail/v2-rust/docs/assets/FolioTrail-RealTime.mp4)

</div>

## Alpha.4 · Undo an entire folder

We saved a checkpoint of 1,000 SVG frames on Windows, deleted 700 and overwrote the rest. Restoring brought back all 1,000 originals. Undoing the restore brought back the 300 edits. We checked every filename and SHA-256 hash both times. The short video compresses roughly 100 seconds of restoration and 81 seconds of undo.

Press **F1** to practice with virtual photos or **Ctrl+Shift+H** to open the active folder's history. Recover one file, explore branches or compare two versions. Git repositories also offer status, stage-all and unstage-all. Review staged changes before committing because the native ignore matcher supports a subset of Git syntax.

File History requires an earlier checkpoint and is currently available on Windows only. Keep an independent backup and try disposable files first.

[CLI, recovery and Windows opt-in tools](benchmarks/USAGE.md) · [Measurements and limitations](benchmarks/RESULTS.md)

Both platforms include the trail CLI for merge planning, verification and offline search. On macOS it lives in FolioTrail.app/Contents/Helpers. Windows binaries are unsigned. The Mac app is ad hoc signed and not notarized.

## File history on Windows

[File History guide](docs/FILE_HISTORY.md) · [Design note](docs/HISTORY_DESIGN.md)

FolioTrail now keeps a Time-Machine-style history of the active folder behind a real content-addressed DAG. Click the clock button in the toolbar or press `Ctrl+Shift+H` to open **File history**.

- **Timeline** shows saved records newest first. Clicking any record or ★ manual restore point only previews that folder; it never changes the files on disk.
- **Plans** shows the full branch tree as a mind map. Selecting another plan offers Preview, Compare and Merge into the current plan.
- **Compare** shows any two time points side by side, with added, removed, changed and moved entries in distinct colours.
- **Create restore point** stars the current state. **Clean up old history** previews exactly how many obsolete records/objects and how many bytes it will remove before you confirm.
- **Restore** is never one click: FolioTrail first lists every affected path, automatically saves the current folder as a new restore point, then applies the selected state. The restore itself appears in history and has an **Undo this restore** action that goes through the same preview.
- **Incremental, deduplicated storage**: unchanged files reuse their previous manifest entry, and identical file contents are stored once by SHA-256. The header reports actual disk usage and the logical bytes saved by deduplication.

![File History timeline in dark mode](docs/assets/history-timeline.png)

| Branch tree: every plan in one DAG | Side-by-side comparison |
|---|---|
| ![File History branch tree](docs/assets/history-branches.png) | ![File History compare mode](docs/assets/history-compare.png) |

The history store lives under `%LOCALAPPDATA%\FolioTrail\history\` and never writes metadata into the tracked folder. Restores use a durable journal and a temporary backup; a failure or crash rolls back to the automatic restore point. The Windows shell is the history UI delivered here; the shared core/state are portable, while the AppKit window is not wired yet. Scope and limitations are listed in the [guide](docs/FILE_HISTORY.md).

<img src="docs/assets/FolioTrail-en.gif" alt="FolioTrail on Windows — filter files, preview images and browse a ZIP in the second pane" width="100%" />

## Quick start

Download a ZIP and the matching .sha256 from [Releases](https://github.com/ayanamilmy/foliotrail/releases/tag/v2.0.0-alpha.4). Compare the digest and try disposable files first. A matching checksum only verifies consistency.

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
