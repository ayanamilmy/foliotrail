# FolioTrail 2.0 (Rust Native + Win32 Direct2D & macOS Swift/AppKit)

Ultra-fast, crash-proof native file manager designed to replace Windows File Explorer (Phase 1) and macOS Finder (Phase 2).

> Note: The previous Python/PySide6 1.0 implementation is preserved intact on the `main` branch. This `v2-rust` branch implements the native architecture defined in [AGENTS.md](AGENTS.md), [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md), and [PARITY_MATRIX.md](PARITY_MATRIX.md).

## Workspace Architecture

```text
crates/
├── core-model/      # Pure types, FileId, VfsPath, StringArena/SoA DirectorySnapshot (#![forbid(unsafe_code)], zero OS/IO)
├── core-state/      # Pure deterministic dual-pane/tabs/selection/rename/palette UI state machine (#![forbid(unsafe_code)])
├── ui-tokens/       # Semantic Design Tokens (Dark/Light colors, 4px spacing, radii, density) shared by Win & Mac
├── core-vfs/        # Async VFS traits + LocalVfs (Win32 & POSIX/macOS) + StalledVfs (#![forbid(unsafe_code)])
├── core-ops/        # Transactional file ops, WAL UndoJournal, CycleGuard, Trash/Recycle Bin (#![forbid(unsafe_code)])
├── core-watch/      # Debounced overflow-resilient watcher + atomic-save coalescer (#![forbid(unsafe_code)])
├── core-index/      # Dual-mode instant search (Everything IPC / macOS Spotlight mdfind / Fast BFS) + async folder sizes
├── core-media/      # Viewport-prioritized thumbnail cache key & MotW-safe header sniffer (#![forbid(unsafe_code)])
├── core-plugin/     # Capability-scoped plugin host contract (#![forbid(unsafe_code)])
├── os-win/          # Isolated safe RAII Win32 wrappers (\\?\ long paths, FindFirstFileExW, StrCmpLogicalW, Restart Manager)
├── shell-host-win/  # Out-of-process COM / shell extension sandbox executable
├── elev-worker-win/ # On-demand UAC elevated worker executable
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
cargo run -p app-win -- C:\ C:\Windows
```

### Automated GUI Smoke Launch (Windows)

```powershell
cargo run -p app-win -- --smoke-exit-ms 1200 C:\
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
- `Ctrl+K` / `⌘K`: Global Instant Search Command Palette (Everything IPC / Spotlight `mdfind` / Fast Index)
- `Ctrl+L` / `⌘L`: Edit address path bar (or launch terminal)
- `Ctrl+F` / `⌘F`: Inline filter current directory
- `Ctrl+B` / `⌘B`: Toggle sidebar · `Ctrl+\` / `⌘\`: Toggle dual-pane split
- `Space`: Zero-latency preview pane toggle
- `F2` (+ `Tab`/`Shift+Tab`): Stem-only inline rename & chained rename
- `Ctrl+T` / `⌘T` · `Ctrl+W` / `⌘W` · `Ctrl+Shift+T` / `⌘⇧T`: New / Close / Reopen closed tab
- `Alt+Left` / `⌘[` · `Alt+Right` / `⌘]` · `Alt+Up` / `⌘↑`: Back / Forward / Up to parent
- `Ctrl+C`/`X`/`V` (`⌘C`/`X`/`V`), `Ctrl+Z`/`Ctrl+Y` (`⌘Z`/`⌘⇧Z` WAL Undo/Redo), `Del`/`⌘⌫` (Trash), `Alt+Enter`/`⌘I` (Properties / Get Info)
