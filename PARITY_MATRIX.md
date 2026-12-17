# PARITY_MATRIX.md — 100% File Explorer Parity & Zero-Frustration Spec

> **Rule**: `FolioTrail` MUST NOT be considered a drop-in replacement for Windows File Explorer until every `[P0]` item below is implemented and verified. Agents MUST NOT silently drop desktop features in the name of minimalism.

---

## Domain 1: Windowing, Navigation & Tabs

| ID | Priority | Explorer Baseline (Mandatory) | Zero-Frustration Upgrade | Verification |
| :--- | :---: | :--- | :--- | :--- |
| `NAV-01` | `[P0]` | Back (`Alt+Left`), Forward (`Alt+Right`), **Up to Parent (`Alt+Up` / `Backspace`)**, Refresh (`F5`), Stop (`Esc`) | Back/Forward history dropdown on right-click/long-press; Refresh morphs into Cancel during slow SMB/NAS loads | `core-state` unit test + `ui-gallery` |
| `NAV-02` | `[P0]` | Multi-tab strip: new (`Ctrl+T`), close (`Ctrl+W`), reopen closed (`Ctrl+Shift+T`), tear-off to new window, drag-merge between windows | `< 50ms` single-instance wake-up on `Win+E` and new tab creation via Named Pipe IPC | Startup & IPC latency benchmark |
| `NAV-03` | `[P0]` | Interactive breadcrumb bar with sibling dropdown chevrons + editable path input (`Ctrl+L` / `Alt+D`) with autocomplete | Typing `cmd`, `wt`, `pwsh`, or shell commands directly in the address bar launches them in the current directory | Integration test |
| `NAV-04` | `[P0]` | Sidebar: Quick Access / Favorites, Home, This PC (drives with usage bars), Network, WSL, Cloud Drives, Safe Eject for removable drives | Offline-resilient bookmarks (disconnected NAS/USB stays muted, never vanishes or freezes UI) | Simulated offline volume test |
| `NAV-05` | `[P0]` | N/A (Explorer lacks native dual-pane) | Native Split Pane (`Ctrl+\`) with **independent tab strip and independent I/O thread per pane**; inactive pane selection visibly dimmed | Torture test (Pane A stalled SMB, Pane B 60fps) |
| `NAV-06` | `[P1]` | Dragging file over breadcrumb/tab switches target | Hovering a dragged item over any tab, breadcrumb segment, or folder auto-activates/expands after `500ms` | Interaction state test |

---

## Domain 2: Views, Sorting, Grouping & Columns

| ID | Priority | Explorer Baseline (Mandatory) | Zero-Frustration Upgrade | Verification |
| :--- | :---: | :--- | :--- | :--- |
| `VIEW-01` | `[P0]` | All view modes: Extra Large / Large / Medium / Small Icons, List, Details, Tiles, Content + `Ctrl+Wheel` smooth zoom | Per-folder persistent layout memory (unlimited, never resets) + optional auto-mode (Media Grid for photo dirs, Compact+Git for repos) | `core-state` persistence test |
| `VIEW-02` | `[P0]` | Sort by any column (Asc/Desc) + collapsible **Group By** headers | Windows natural + Chinese Pinyin-aware collation (`StrCmpLogicalW` + Pinyin), NEVER raw Unicode code-point order | CJK + numeric collation unit test |
| `VIEW-03` | `[P0]` | Customizable columns (resize, double-click auto-fit, reorder, add/remove EXIF/media/doc columns, header filter dropdown) | **Instant Folder Sizes** displayed directly in the Size column (via Everything IPC or built-in NTFS MFT aggregation) | `core-index` benchmark |
| `VIEW-04` | `[P0]` | Show/Hide file extensions, hidden files, item checkboxes; Status bar (total items, selected count + exact size, free disk space) | One-click toggle to hide `.dotfiles` (`.git`, `.DS_Store`); Tabular Figures (`tnum`) alignment on all numeric columns | `ui-gallery` visual check |

---

## Domain 3: Selection, File Operations & Undo

| ID | Priority | Explorer Baseline (Mandatory) | Zero-Frustration Upgrade | Verification |
| :--- | :---: | :--- | :--- | :--- |
| `OPS-01` | `[P0]` | Single/multi-select (`Ctrl`, `Shift`, marquee box, invert), Cut (`Ctrl+X`), Copy (`Ctrl+C`), Paste (`Ctrl+V`), Copy Path, Paste Shortcut | Cut items immediately render at **50% opacity** and restore on `Esc`; deterministic focus restoration after every action | `core-state` unit test |
| `OPS-02` | `[P0]` | Rename (`F2` + slow double-click), Trash (`Del`), Permanent Delete (`Shift+Del`), New Folder (`Ctrl+Shift+N`), New File (`ShellNew` templates) | `F2` selects stem only (excludes extension); `Tab` / `Shift+Tab` commits and jumps to next/previous item rename; visual/AI batch rename | `core-state` + IME test |
| `OPS-03` | `[P0]` | Left-drag (smart move/copy) + **Right-drag context menu** (Copy here / Move here / Create shortcut / Cancel) | Full OLE `IDataObject`/`IDropTarget` including virtual streams (`CFSTR_FILECONTENTS` from Chrome/7-Zip); auto-scroll near list edges | OLE drag integration test |
| `OPS-04` | `[P0]` | Copy/Move/Delete progress & conflict resolution | **High-throughput async multi-queue engine** (auto-tuned concurrency for SSD vs HDD vs Network), per-job Pause & Bandwidth Limit, visual side-by-side conflict resolver, NTFS metadata/ACL/ADS/symlink-cycle fidelity | 50k small-file copy benchmark + torture suite |
| `OPS-05` | `[P0]` | Undo (`Ctrl+Z`) / Redo (`Ctrl+Y`) | Persistent **WAL Transaction Log** supporting reliable multi-step and cross-folder undo/redo | `core-ops` WAL recovery test |
| `OPS-06` | `[P0]` | Locked file error handling | Query Windows **Restart Manager API** on `ERROR_SHARING_VIOLATION` to display exact locking process(es) with one-click unlock/retry | Locked-handle integration test |

---

## Domain 4: Search & Instant Filtering

| ID | Priority | Explorer Baseline (Mandatory) | Zero-Frustration Upgrade | Verification |
| :--- | :---: | :--- | :--- | :--- |
| `SRCH-01` | `[P0]` | In-folder search (`Ctrl+F`), filter by type/date/size/extension/content, search history | **Type-to-filter** directly in file list; **Dual-mode global instant search (`Ctrl+K`)** reusing Everything IPC if installed, else built-in NTFS MFT/USN engine | 1M-file query < 30ms |
| `SRCH-02` | `[P0]` | Network / SMB share search | Async SMB search with strict timeout circuit-breaker—never hangs or locks remote server directories | Stalled-VFS torture test |
| `SRCH-03` | `[P1]` | Saved searches | Optional, strictly local & off-by-default content/semantic search + Hazel-style folder automation rules | Local index unit test |

---

## Domain 5: Preview & Media Engine

| ID | Priority | Explorer Baseline (Mandatory) | Zero-Frustration Upgrade | Verification |
| :--- | :---: | :--- | :--- | :--- |
| `MED-01` | `[P0]` | Preview Pane (`Alt+P`), Details Pane (`Alt+Shift+P`), image rotate, set as wallpaper, print | **Zero-latency Spacebar Quick Preview** (arrow keys sync preview live); **MotW-safe sandboxed Rust decoders** restoring instant preview for downloaded files blocked by Win11 | MotW PDF/image preview test |
| `MED-02` | `[P0]` | Folder thumbnails for images, videos, documents | Viewport-prioritized cancellable decode pipeline + **LMDB persistent disk cache** (5,000+ images re-open in `0ms`); native RAW, HEIC, WebP/AVIF, PSD/AI, PDF, video hover-scrub, 3D models | 5,000-image scroll & cache benchmark |

---

## Domain 6: Archives & Disk Images

| ID | Priority | Explorer Baseline (Mandatory) | Zero-Frustration Upgrade | Verification |
| :--- | :---: | :--- | :--- | :--- |
| `ARC-01` | `[P0]` | Browse & extract ZIP/7z/TAR/RAR, compress selected files | Unified VFS treats archives as first-class folders with in-place preview/edit, multi-core extraction, and automatic GBK/UTF-8 filename encoding repair | Corrupt & CJK archive torture test |
| `ARC-02` | `[P1]` | Mount & Eject ISO / VHD / VHDX | One-click Mount/Eject via native Windows Virtual Disk API | Virtual disk test |

---

## Domain 7: Context Menus, Properties & Permissions

| ID | Priority | Explorer Baseline (Mandatory) | Zero-Frustration Upgrade | Verification |
| :--- | :---: | :--- | :--- | :--- |
| `SHL-01` | `[P0]` | Full context menu (Open, Open With, Send To, Pin, Share, Run as Admin, 3rd-party extensions) | **Out-of-process `shell-host-win.exe` COM sandbox** (1500ms timeout + silent respawn); **flattened menu** merging Win11 `IExplorerCommand` + legacy `IContextMenu` with user-pinned Terminal/Editor actions & collapsible clutter | Fault-injection hanging-COM test |
| `SHL-02` | `[P0]` | Properties (`Alt+Enter`): General, Security (NTFS ACLs), editable Details, Previous Versions, Digital Signatures, **Unblock (MotW)** | Fast native Properties sheet + one-click MotW Unblock + seamless **on-demand UAC elevation worker** for protected system folders | UAC & ACL test |

---

## Domain 8: Special Namespaces & System Integration

| ID | Priority | Explorer Baseline (Mandatory) | Zero-Frustration Upgrade | Verification |
| :--- | :---: | :--- | :--- | :--- |
| `SYS-01` | `[P0]` | Recycle Bin (original path, deletion date, Restore, Empty) | Direct `$Recycle.Bin` (`$I`/`$R`) binary parsing for instant load and exact restore | Recycle Bin parse/restore test |
| `SYS-02` | `[P0]` | WSL (`\\wsl.localhost`), BitLocker status/unlock, Network discovery, Cloud placeholders (OneDrive) | `CfApi` multi-cloud status badges (without triggering accidental hydration); fast read/write **Android MTP/ADB bridge** | CfApi & WSL path test |
| `SYS-03` | `[P0]` | Default file manager (`Win+E`, folder clicks) & Open/Save Dialogs | 100% reversible `HKCU` registration; **non-invasive Open/Save Dialog Overlay Companion** (zero DLL injection, zero anti-cheat/AV conflict) | Registry round-trip test |

---

## Mandatory "10 Invisible Muscle-Memory" Regression Checklist

Agents MUST explicitly verify all 10 before any release candidate:
1. Address bar `cmd` / `wt` / `pwsh` launches terminal in current directory.
2. `F2` selects filename stem only; `Tab` / `Shift+Tab` chains renames.
3. Right-mouse drag shows Copy / Move / Shortcut / Cancel menu.
4. `Ctrl+X` dims cut items to 50% opacity; `Esc` cancels cleanly.
5. Middle-click opens folder/sidebar item in new tab; Mouse XButton1/2 triggers on **button-up**.
6. Slow double-click renames without fighting normal double-click open.
7. `Alt+Enter` supports NTFS permissions and MotW "Unblock".
8. USB/removable drives have Safe Eject; ISO/VHD have Mount/Eject.
9. Dragging to list top/bottom edges auto-scrolls smoothly.
10. Open/Save dialog companion attaches cleanly without DLL injection.