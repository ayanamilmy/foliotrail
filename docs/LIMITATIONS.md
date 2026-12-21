# Known Limitations & Safety Boundaries · 已知限制与安全边界

FolioTrail is currently an early preview (`v2.0.0-alpha.5`). This document consolidates all current platform gaps, testing scope, and data-safety caveats so you can evaluate the app transparently before using it on important files.

---

## 1. Signing & Release Status

- **Unsigned binaries**: Windows prebuilt executables are unsigned and may trigger Windows SmartScreen warnings. macOS Apple Silicon builds are ad-hoc signed and not notarized by Apple; Gatekeeper may block first launch unless you verify provenance/checksums or build from source.
- **Checksums**: Each release ships `.sha256` digests. A matching digest verifies archive integrity against the published file, not code signing or malware-free attestation.
- **Disposable data first**: Always test new preview releases on scratch/disposable directories and keep independent backups of important data.

## 2. Platform Parity & Verification Coverage

- **Windows 11 (`app-win`)**: Receives the newest GUI workflows first — dual-pane browsing, File History (timeline, DAG plans, compare, reversible restore), folder comparison & merge preview, Git stage/unstage, and the floating file-dialog assistant.
  - Note: The 15-second dialog assistant clip (`docs/assets/FolioTrail-Assistant-15s.mp4`) starts after dialog connection and was recorded under Wine against a local test dialog without live network upload. Native Windows field verification is tracked in [ROADMAP.md](../ROADMAP.md).
- **macOS 14+ (`app-mac`)**: Native Swift/AppKit shell with dual-pane browsing, archive viewing, Git badges, Spotlight search, Quick Look, and the bundled `trail` CLI (`FolioTrail.app/Contents/Helpers`).
  - File History and graphical folder merge are not wired into the AppKit UI yet (shared Rust crates compile cross-platform).
  - Prebuilt macOS bundles are built and tested in GitHub Actions macOS CI; not every local Windows-side release check runs on physical macOS hardware.
- **Linux**: Shared Rust crates and the `trail` CLI compile and pass CI tests on Linux. There is currently no Linux desktop GUI release.

## 3. File History Boundaries (Windows)

- **Checkpoint required**: File History can only recover states that were saved in an earlier checkpoint. It cannot reconstruct changes made before History was opened for that folder.
- **Storage & privacy**: Snapshots and SHA-256 content objects live under `%LOCALAPPDATA%\FolioTrail\history\` (never inside the tracked folder). Objects are stored unencrypted in your user profile; anyone who can read that profile can read prior versions, including files deleted from the tracked folder. Use **Clean up old history** or delete the history folder if needed.
- **Metadata scope**: Preserves file contents, relative paths, timestamps, and directory structure. Does **not** capture NTFS ACLs, alternate data streams (ADS), sparse flags, hard-link topology, or extended attributes.
- **Reparse points**: Symlinks, junctions, and cloud placeholders (e.g., OneDrive) are never traversed/hydrated. Symlink restore on Windows requires symlink-creation privilege.

See [docs/FILE_HISTORY.md](FILE_HISTORY.md) for full safety guarantees and storage details.

## 4. Copy, Undo & Recovery Limits

- **Staging & undo artifacts**: Copies stage to temporary paths and verify content. Undoing a copy keeps `.foliotrail-undo-*` sibling entries for redo (which still occupy disk space).
- **When undo may refuse or stay partial**:
  - Cross-volume moves are currently refused; use Copy and verify instead.
  - Editing a copied file or leaving a newly created directory non-empty can block undo.
  - Interrupted undo reservations are quarantined; keep `undo.redb` and inspect `.foliotrail-part-*` before manual recovery.
  - Partially failed batches may lack complete batch-level undo records.
  - **Permanent deletion is irreversible.**
- **Metadata on copy/merge**: The `trail` merge engine preserves file contents and directory layout only — not ACLs, alternate data streams, or macOS resource forks.

## 5. Folder Comparison, Archives & Git Scope

- **Content match ≠ independent backup**: Comparing by content verifies byte equivalence, not physical media independence (identical files can still reside on the same drive or share hard links). Never treat a comparison report as permission to erase originals.
- **Archives**: Archive views (`ZIP`, `TAR`, `TGZ`, plus `7z` and `ISO` via `bsdtar`) are read-only with selected text previews. Extraction stops if a target file already exists and may leave partial results. `RAR` depends on the system reader and remains unverified.
- **Git integration**: The native ignore matcher supports a subset of `.gitignore` syntax. Always review staged files before committing.
- **Benchmarks**: Measurements in [benchmarks/RESULTS.md](../benchmarks/RESULTS.md) and [docs/dev/ACCEPTANCE.md](dev/ACCEPTANCE.md) reflect specific local hardware and test fixtures and do not guarantee identical UI latency on all machines.

---

## 中文摘要

FolioTrail 当前仍处于早期预览阶段（`v2.0.0-alpha.5`），使用前请注意以下边界：

1. **签名与试用**：Windows 预编译包未签名，macOS 版为临时签名且未经 Apple 公证；请先用临时目录试用，并对重要文件保留独立备份。
2. **双端差异**：可视化文件历史、图形化目录对比合并与悬浮文件对话框助手目前仅在 Windows 端提供；macOS 端提供原生双栏、Quick Look、Git 徽章与内置 `trail` 命令行；Linux 仅支持共享核心与 `trail` CLI，暂无桌面端。对话框助手 15 秒演示录像基于 Wine 本地测试窗录制，欢迎在真机 Windows 上协助验证（见 [ROADMAP.md](../ROADMAP.md)）。
3. **文件历史边界**：需提前创建记录方可恢复；历史数据以未加密形式存于 `%LOCALAPPDATA%\FolioTrail\history\`；保留正文、路径与时间戳，不保留 ACL、备用数据流（ADS）及硬链接关系，不主动触发云占位符下载。
4. **复制、撤销与恢复**：跨盘移动会被拒绝（请改用复制并核验）；撤销复制会保留 `.foliotrail-undo-*` 占位供重做；副本被修改或目录非空时可能拒绝撤销；中断的批次会隔离并保留 `.foliotrail-part-*` 与 `undo.redb` 供人工核查；**永久删除不可恢复**。
5. **核对、归档与 Git**：内容核对仅证明字节一致，不证明物理存储介质独立，请勿据此直接删除原件；归档视图只读，解压遇同名文件会中止，RAR 尚未验证；自研 `.gitignore` 规则仍有兼容性限制，提交前请复核暂存列表。
