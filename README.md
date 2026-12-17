# FolioTrail 2.0 (Rust Native + Win32 Direct2D & macOS Swift/AppKit)

Native file manager, alpha build. Test with disposable files. [中文说明](README.zh-CN.md) · [Verified behavior and gaps](ACCEPTANCE.md)

Windows uses a native Direct2D window. Keep the three executables together. Start app-win.exe and pass two directory paths to choose both panes. No registration or default file manager changes are required.

> Note: The previous Python/PySide6 1.0 implementation is preserved intact on the `main` branch. This `v2-rust` branch implements the native architecture defined in [AGENTS.md](AGENTS.md), [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md), and [PARITY_MATRIX.md](PARITY_MATRIX.md).

## Workspace Architecture

```text
crates/
├── core-model/      # Pure types, FileId, VfsPath, StringArena/SoA DirectorySnapshot (#![forbid(unsafe_code)], zero OS/IO)
├── core-state/      # Pure deterministic dual-pane/tabs/selection/rename/palette UI state machine (#![forbid(unsafe_code)])
├── ui-tokens/       # Semantic Design Tokens (Dark/Light colors, 4px spacing, radii, density) shared by Win & Mac
├── core-vfs/        # Async VFS traits + LocalVfs (Win32 & POSIX/macOS) + StalledVfs (#![forbid(unsafe_code)])
├── core-ops/        # Verified staged copies, persistent UndoJournal, CycleGuard, Trash/Recycle Bin (#![forbid(unsafe_code)])
├── core-watch/      # Debounced overflow-resilient watcher + atomic-save coalescer (#![forbid(unsafe_code)])
├── core-index/      # Dual-mode instant search (Everything through es.exe / macOS Spotlight mdfind / Fast BFS) + async folder sizes
├── core-media/      # Bounded image decoding and LMDB preview cache (#![forbid(unsafe_code)])
├── core-plugin/     # Fuel-bounded WASM metadata preview host (#![forbid(unsafe_code)])
├── os-win/          # Isolated safe RAII Win32 wrappers (\\?\ long paths, FindFirstFileExW, StrCmpLogicalW, Restart Manager)
├── shell-host-win/  # Disposable COM and image worker, same user privileges
├── elev-worker-win/ # User-confirmed, mkdir-only UAC helper
├── app-win/         # Thin native Win32 + DXGI (iGPU preferred) + Direct2D/DirectWrite + Mica Alt shell
├── ui-gallery/      # Deterministic offscreen PNG snapshot generator for DESIGN_SYSTEM.md visual regression gate
└── ffi-mac/         # Panic-safe C-ABI static/dynamic library bridge for macOS Swift + AppKit
app-mac/             # Native macOS 14+ Swift + AppKit shell (NSVisualEffectView vibrancy, SF Symbols, tabular figures)
tests/
└── torture/         # Automated torture & benchmark suite (100k entries, >300 char paths, CJK/RTL/Emoji, 15s stall isolation)
```

## Phase 1: Build, Verify & Run (Windows 11, MSVC)

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p ui-gallery -- --out target/ui-snapshots
cargo build --release -p app-win -p shell-host-win -p elev-worker-win
.\target\release\app-win.exe "$PWD\crates" "$PWD\tests"
```

### Automated GUI Smoke Launch (Windows)

```powershell
python tests/torture/gui_windows.py target/release/app-win.exe
cargo test --release -p torture-suite --test disk -- --ignored
```

## Phase 2: Build & Run (macOS 14+, Apple Silicon / Intel)

Prerequisites: Rust toolchain (`rustup`) and Xcode Command Line Tools (`swift` 5.9+ on macOS 14+).

```bash
chmod +x app-mac/build-mac.sh
./app-mac/build-mac.sh
open target/FolioTrail.app
```

Or run cross-platform Rust tests + C-ABI bridge checks directly on macOS:

```bash
cargo test -p core-model -p core-state -p ui-tokens -p core-vfs -p core-ops -p core-watch -p core-index -p core-media -p ffi-mac
```

## Key Shortcuts (Windows / macOS)
- `Ctrl+K` / `⌘K`: Global Instant Search Command Palette (Everything through es.exe / Spotlight `mdfind` / recursive scan)
- `Ctrl+L` / `⌘L`: Edit address path bar (or launch terminal)
- `Ctrl+F` / `⌘F`: Inline filter current directory
- `Ctrl+B` / `⌘B`: Toggle sidebar · `Ctrl+\` / `⌘\`: Toggle dual-pane split
- `Space`: Asynchronous preview pane toggle
- `F2` (+ `Tab`/`Shift+Tab`): Stem-only inline rename & chained rename
- `Ctrl+T` / `⌘T` · `Ctrl+W` / `⌘W` · `Ctrl+Shift+T` / `⌘⇧T`: New / Close / Reopen closed tab
- `Alt+Left` / `⌘[` · `Alt+Right` / `⌘]` · `Alt+Up` / `⌘↑`: Back / Forward / Up to parent
- `Ctrl+C`/`X`/`V` (`⌘C`/`X`/`V`), `Ctrl+Z`/`Ctrl+Y` (`⌘Z`/`⌘⇧Z` WAL Undo/Redo), `Del`/`⌘⌫` (Trash), `Alt+Enter`/`⌘I` (Properties / Get Info)

## Windows operating notes

* Drop files on the opposite pane to copy. Ctrl+Shift+V imports physical files from the system clipboard as copies. Ctrl+V prefers the internal clipboard. Conflicts keep both versions.
* Ctrl+Shift+B builds a ZIP. Ctrl+Shift+E extracts a selected ZIP or TAR family archive into a new directory. Expanded content is limited to 64 GiB. Existing files cause an error.
* Ctrl+Shift+P pauses or resumes the first transfer at a progress checkpoint. Ctrl+Shift+K requests cancellation. Active OS calls, hashing and archive scans may delay cancellation.
* Ctrl+J reads up to 60 recent journal entries. Each row shows relative time, applied or undone state and up to three paths. Large rows are abbreviated.
* Shift+Delete requires Ctrl+Shift+Enter while the prompt and selection are current. Esc cancels. Permanent deletion is irreversible. Prefer the system recycle bin.
* A denied folder creation can request UAC approval for one empty New Folder. Check the destination in the second prompt. Elevated creation has no automatic undo.
* Optional preview extensions use an absolute FOLIOTRAIL_PREVIEW_WASM path. The module exports preview(i64) returning i64. Only file size is supplied. Imports are denied and execution has a fuel budget.

## Recovery

The default Windows profile is under %LOCALAPPDATA%\FolioTrail. Set FOLIOTRAIL_PROFILE to choose an isolated location. Keep undo.redb and the sibling .foliotrail-undo-* entries together. Undoing a copy retains the bytes there. A .foliotrail-part-* item is unpublished and may be incomplete. Check it against the source before manual recovery. Interrupted reservations are quarantined in the database. No automatic replay or byte-level resumption is attempted. Some failed batches can leave verified items without an undo record. ACLs, alternate streams and sparse layout are not guaranteed.
