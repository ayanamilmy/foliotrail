# AGENTS.md — Engineering Constitution & Agent Operating Manual (v2)

> **Project**: `FolioTrail` — A native, ultra-fast, crash-proof file manager designed to 100% replace Windows File Explorer (Phase 1) and macOS Finder (Phase 2).
> **Companion Specs (MANDATORY READING)**:
> - `DESIGN_SYSTEM.md` — Visual tokens, Mica/DirectWrite rendering, mandatory desktop chrome, and `ui-gallery` visual gate.
> - `PARITY_MATRIX.md` — 100% File Explorer feature parity, zero-frustration upgrades, and 10 invisible muscle-memory checks.
>
> **Primary Stack**:
> - **Phase 1 (Windows)**: Rust Workspace (Core) + Thin Native Win32 Shell (`Direct2D` / `DirectWrite` / `DirectComposition` + Win11 Mica Alt) + Out-of-Process COM/Shell Sandbox Host.
> - **Phase 2 (macOS)**: Native Swift + AppKit shell attaching to the same `core-*` crates via UniFFI / C-ABI.
>
> **Normative Keywords**: `MUST`, `MUST NOT`, `NEVER`, `ALWAYS` are hard invariants. Violating them fails review.

---

## 1. Non-Goals & Anti-Bloat Guardrails (READ FIRST)

Agents MUST NOT propose, scaffold, or merge any of the following:
- **NEVER** replace or kill Windows Taskbar, Start Menu, Desktop wallpaper/icons, or build a Dock.
- **NEVER** inject DLLs into third-party processes to hijack `IFileDialog` (Open/Save dialogs). Dialog integration MUST be an out-of-process, non-invasive overlay companion.
- **NEVER** add online license checks, telemetry, or background network calls without explicit user action.
- **NEVER** pull in Electron, WebView2, WinUI 3, or unpinned git-HEAD UI frameworks (e.g., unpinned Zed `gpui`).
- **NEVER** build distributed P2P sync databases in Core.
- **NEVER** omit mandatory desktop chrome (Back, Forward, **Up to Parent**, Refresh/Stop, Breadcrumb/Path bar, Status bar) defined in `DESIGN_SYSTEM.md`.

---

## 2. Workspace Architecture & Dependency Boundaries

All code MUST live inside strictly separated crates. Cross-layer leaks are forbidden.

```text
crates/
├── core-model/      # Pure types, FileId, VfsPath, Arena/SoA DirectorySnapshot (NO OS/IO)
├── core-state/      # Pure deterministic UI state machine: selection, focus, tabs, panes, drag, view memory, filter, context-menu layout (NO OS/IO)
├── core-vfs/        # Async VFS traits + local, archive (zip/7z/tar/rar), SMB/SFTP/WebDAV, MTP/ADB adapters
├── core-ops/        # High-throughput multi-queue copy/move/delete/rename engine, conflict resolver, WAL undo/redo
├── core-watch/      # Debounced, overflow-resilient FS watcher + atomic-save coalescing
├── core-index/      # Dual-mode instant search (Everything IPC / MFT / Spotlight) + async folder-size aggregation
├── core-media/      # Cancellable viewport-prioritized thumbnail/preview pipeline + LMDB persistent disk cache
├── core-plugin/     # Capability-scoped single-file sandbox module host (WASM / Worker)
├── ui-tokens/       # Semantic Design Tokens (colors, 4px spacing, radii, density presets) shared by Win & Mac
├── os-win/          # ONLY crate allowed to call Win32 / NTFS / Restart Manager / CfApi / Registry (isolated `unsafe`)
├── shell-host-win/  # Separate executable: out-of-process COM sandbox (flattened IContextMenu + IExplorerCommand, IThumbnailProvider, OLE helpers)
├── elev-worker-win/ # Separate executable: on-demand UAC elevated file-ops worker
├── app-win/         # Thin native Win32 windowing, Mica Alt, IME, high-DPI, iGPU Direct2D/DirectComposition rendering ONLY
└── ui-gallery/      # Deterministic offscreen PNG snapshot tool for visual regression verification
```

### Hard Dependency & Safety Rules
1. `core-model`, `core-state`, and `ui-tokens` MUST have **zero** OS dependencies (`windows`, `std::fs`, `tokio` are forbidden). Every interaction bug MUST be reproducible as a pure unit test in `core-state`.
2. `app-win` MUST NEVER call `std::fs`, `windows::Win32::Storage::FileSystem`, or blocking I/O directly. It ONLY dispatches `Action`s and renders immutable `ViewModel` snapshots using `ui-tokens`.
3. `unsafe` is **STRICTLY FORBIDDEN** (`#![forbid(unsafe_code)]`) in all `core-*` and `ui-tokens` crates. `unsafe` is ONLY permitted inside `os-win`, `shell-host-win`, `elev-worker-win`, and minimal Win32 windowing FFI in `app-win`, and MUST be wrapped in safe RAII abstractions with a `// SAFETY:` comment explaining every invariant.
4. **Phase 2 macOS Preservation**: NEVER leak Windows-only concepts (`HWND`, `HRESULT`, drive-letter assumptions, hardcoded `\` separators) into `core-*` or `ui-tokens`. Always use `VfsPath` and OS-agnostic traits so `app-mac` (Swift + AppKit via UniFFI) attaches cleanly in Phase 2.

---

## 3. Performance, Latency & Memory Invariants

- **50ms Instant Wake-Up**: Run a lightweight single-instance daemon/IPC listener (Windows Named Pipe; future macOS Unix Domain Socket) so pressing `Win+E` or opening a new tab renders its first interactive frame in `< 50ms`.
- **UI Thread 16ms Law**: Zero disk I/O, network calls, archive reads, `SHGetFileInfo`, icon extraction, thumbnail decoding, or synchronous IPC on the UI thread. Maintain 60–144Hz smooth frame pacing even when a pane is stalled on a dead SMB share.
- **Per-Pane Isolation**: Each split pane MUST have independent I/O cancellation tokens and task queues.
- **Data-Oriented Directory Storage (500k-Entry Budget)**:
  - NEVER store directory entries as `Vec<StructWithManyHeapStrings>`.
  - Use a flat contiguous `StringArena` (UTF-8 buffer + `(offset, len)` slices) + SoA metadata columns + `Vec<u32>` sorted/filtered index views.
  - Filtering/sorting 100,000 entries MUST complete in `< 20ms` with zero string reallocations.
- **GPU & Battery Hygiene**:
  - Prefer integrated GPU (`DXGI_GPU_PREFERENCE_MINIMUM_POWER`) by default so opening a folder NEVER wakes a laptop's discrete GPU.
  - Render strictly on-demand (dirty-rect / event-driven invalidation); idle CPU/GPU usage MUST be `~0%`.

---

## 4. Core Engine Contracts (High-Frequency Pain Points)

### 4.1 High-Throughput File Operations (`core-ops`)
- **NEVER** implement bulk copy as naive single-threaded `std::fs::copy`.
- Implement an async multi-queue transfer scheduler with adaptive concurrency by storage class (NVMe/SSD high concurrency, HDD low/sequential concurrency, Network throttled), large reusable I/O buffers, per-job Pause/Resume/Bandwidth-Limit, and visual conflict resolution.
- Preserve NTFS timestamps, attributes, ACLs, Alternate Data Streams (ADS), and sparse flags; track `(VolumeSerialNumber, FileId)` to prevent infinite symlink/junction recursion.
- Write every mutating operation (rename, move, trash, batch rename) to a local **WAL Undo Journal** so `Ctrl+Z` / `Ctrl+Y` works reliably across folders and sessions.
- On `ERROR_SHARING_VIOLATION` / `ERROR_LOCK_VIOLATION`, query Windows **Restart Manager API** to list locking process(es) with a safe unlock/retry flow.

### 4.2 Dual-Mode Search & Instant Folder Sizes (`core-index`)
- Windows: Auto-detect and connect to **Everything IPC** (zero duplicate memory) when available; seamlessly fall back to built-in **NTFS MFT / USN Journal** engine. (Phase 2 macOS: Spotlight `MDQuery`).
- Expose an async **Directory Size Aggregation** API so the Details view displays real folder sizes without blocking directory listing.

### 4.3 Interaction & UX State Machine (`core-state`)
- Implement all `PARITY_MATRIX.md` contracts deterministically:
  - Spacebar zero-latency preview (live-synced with arrow keys).
  - Type-to-filter directly inside the file list.
  - Per-directory persistent view/sort/density memory.
  - `F2` stem-only selection + `Tab`/`Shift+Tab` chained rename.
  - `Ctrl+X` cut-state dimming (50% opacity) + `Esc` cancel.
  - Flattened context-menu configuration (user-pinned Terminal/Editor actions at top, low-frequency 3rd-party items auto-collapsed).

### 4.4 Watcher Resilience (`core-watch`)
- `ReadDirectoryChangesW` buffer overflows (`ERROR_NOTIFY_ENUM_DIR`) MUST trigger an asynchronous coalesced diff-refresh—never silent stale state.
- **Atomic-Save Coalescing**: Debounce `write temp -> delete orig -> rename temp` sequences within `50–100ms` so selection, scroll position, and inline renames are NEVER lost when external editors save files.
- For SMB/network volumes without reliable change notifications, use passive focus-triggered diff polling with exponential backoff; NEVER spin up sleeping NAS drives.

### 4.5 Media & Preview Pipeline (`core-media`)
- Persist decoded thumbnails in a local **LMDB** cache keyed by `(FileId/PathHash, Size, Mtime, TargetDim)`.
- Viewport-prioritized queue: cancel stale decode jobs immediately on fast scroll.
- Built-in memory-safe Rust decoders run in isolated workers so Mark-of-the-Web (`Zone.Identifier`) downloaded files preview safely without invoking legacy COM handlers.

---

## 5. Windows System Engineering Rules (`os-win` / `shell-host-win`)

- **Out-of-Process COM Sandbox**: NEVER load third-party shell extensions (`IContextMenu`, `IExplorerCommand`, `IThumbnailProvider`, Icon Overlays) in-process inside `app-win`. Execute them in `shell-host-win.exe` over framed async IPC (`1500ms` timeout, silent respawn on hang/crash). Merge Win11 `IExplorerCommand` and legacy `IContextMenu` into a single flat menu (no two-layer "Show more options" nesting).
- **COM Apartment Discipline**: Explicitly document `STA` vs `MTA` on every COM-initializing thread; never pass raw STA pointers across threads without marshaling.
- **Paths & Special Namespaces**: Normalize local paths to `\\?\` (or `\\?\UNC\`); support WSL (`\\wsl.localhost`), Reparse Points, `$Recycle.Bin` (`$I`/`$R` binary parsing), and `CfApi` cloud status without triggering accidental hydration or mutating `LastAccessTime`.
- **Full OLE Drag & Drop**: Implement `IDataObject` / `IDropTarget` with `CF_HDROP`, `CFSTR_PREFERREDDROPEFFECT`, right-drag menu, and virtual streams (`CFSTR_FILEGROUPDESCRIPTORW` + `CFSTR_FILECONTENTS` via `IStream`).
- **CJK, IME & Collation**: Full TSF/IMM32 IME support (accurate candidate window positioning, zero ghost text on blur). Natural + Pinyin-aware sorting (`StrCmpLogicalW`).
- **Reversible Explorer Replacement & Packaging**: Register default handler strictly under `HKCU\Software\Classes` (100% reversible). Use a globally unique reverse-DNS `ProductCode` / `UpgradeCode` to prevent WinGet collisions.

---

## 6. Error Handling, Logging & Visual Compliance

- **NEVER** use `.unwrap()`, `.expect()`, or `panic!()` on filesystem data, user input, OS API returns, FFI boundaries, or corrupt media files.
- Use `thiserror` for structured domain errors and `tracing` for structured logs (zero `println!`/`dbg!`).
- **Visual Compliance**: All UI changes MUST follow `DESIGN_SYSTEM.md` (zero hardcoded hex colors, 4px grid, `tnum` tabular numerals, grayscale DirectWrite on Mica, mandatory Back/Forward/Up/Refresh chrome).

---

## 7. Mandatory Verification Gates

Before marking ANY task or PR complete, the agent MUST run and verify:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

1. **Bug Fix Rule**: Every bug fix MUST include a failing-then-passing regression test.
2. **Torture Suite (`tests/torture/`)**: Changes to `core-vfs`, `core-ops`, `core-watch`, `core-media`, or `os-win` MUST pass fixtures covering: 100k-file load/sort/filter, >300-char paths, CJK/RTL/Emoji names, circular symlinks/junctions, 10k-event watcher + atomic-save storms, corrupt media/archives, and 15-second stalled VFS backends.
3. **Visual Gate (`ui-gallery`)**: Changes to `app-win` or `ui-tokens` MUST run `cargo run -p ui-gallery -- --out target/ui-snapshots/` and verify all mandatory chrome and layouts against `DESIGN_SYSTEM.md`.

---

## 8. Agent Execution Workflow

1. **Read First**: Check `DESIGN_SYSTEM.md`, `PARITY_MATRIX.md`, and existing `core-*` traits before creating new abstractions.
2. **State the Contract**: Before editing >2 files, write a 5-line design note: crates touched, public traits changed, `unsafe` impact ("None" unless in OS crates), parity IDs addressed, and tests to add.
3. **Atomic Diffs**: Never mix refactoring, UI rendering, and Win32 FFI changes in one giant patch.
4. **Verify Honestly**: Run the exact commands in Section 7. NEVER claim tests pass without running them, and NEVER add `#[allow(clippy::...)]` without an explicit justification comment.