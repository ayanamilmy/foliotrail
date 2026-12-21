# FolioTrail File History

**File History is a Time-Machine-style way to answer three questions: where am I now, what did this folder look like before, and how do I go back?** The storage model is a content-addressed DAG, but the Windows UI uses ordinary-language concepts only.

![File History timeline](assets/history-timeline.png)

## Open it

- Click the clock button in the navigation toolbar, or press `Ctrl+Shift+H`.
- History is opened for the active pane's current folder. Virtual views and archive views are not tracked.
- The first open records an **Initial state**. Later opens (and background checkpoints after file operations) append a saved record only when the folder actually changed.
- Click any node to preview that saved folder. **Clicking a node never writes to or deletes files in the tracked folder.**
- Double-click a folder in the preview to walk into it; use the up arrow in the folder breadcrumb to go back up inside that saved state.

## The three views

| Mode | What it shows |
|---|---|
| **Timeline** | Saved records of the current plan in newest-first order. ★ marks manually created restore points; a blue pill marks where you are now. |
| **Plans** | A left-to-right DAG of all plans. Shared ancestors, forks, merges and restore routes are visible as one tree. Select any node to preview its files. |
| **Compare** | Side-by-side difference between any two time points. Use the arrow controls on each picker to change either side, or swap them. Added, removed, changed and moved entries have distinct colours and symbols. |

The header always shows the **actual disk footprint** of the history store and the logical bytes saved by deduplication. History lives under:

```text
%LOCALAPPDATA%\FolioTrail\history\<24-character folder key>\
  history.redb          # DAG metadata, manifests, branches and restore journal (redb)
  objects\<xx>\<hash>   # SHA-256 content-addressed file payloads
  tmp\                  # short-lived restore backups (removed after success/failure)
```

The tracked folder is never used for metadata storage, so it does not contain a hidden `.git`-like directory.

## Safety promises

1. **Preview first.** Selecting a node, browsing a preview folder, entering Compare mode and opening the impact dialog are read-only with respect to the tracked folder.
2. **Automatic restore point before restore.** `HistoryStore::restore_snapshot` first writes a full incremental snapshot of the current folder as an `AutoRestorePoint`, then applies the selected state. Restored files come from the content-addressed objects; replaced and removed entries are moved into a temporary backup first.
3. **The restore itself can be undone.** The new restore record points at the automatic restore point. The preview then offers **Undo this restore**. Undo goes through the same impact-preview dialog and again creates an automatic point before applying.
4. **Destructive actions show impact first.**
   - Restore: counts of added/removed/changed/moved files and a scrollable path list; unchanged files are not rewritten.
   - Merge: predicted changes plus a warning for every file changed differently on both sides. You must choose which side wins before a conflicted merge can run.
   - Clean up old history: number of obsolete records and content objects, estimated bytes to reclaim, and any old undo buttons that will disappear.
5. **Rollback and crash recovery.** A failed apply restores files from its backup. A durable pending-restore journal makes the next open roll back to the automatic restore point if FolioTrail exits mid-restore. Both paths have regression tests.
6. **No silent unjournaled restore.** A restore that would change nothing is shown as a no-op dialog and cannot be confirmed.

## Incremental, deduplicated DAG

- Each saved record is a `Snapshot { id, parents: Vec<SnapshotId>, tree, created_ms, kind, stats, auto_point, … }`. Its tree is a manifest of relative path → kind/size/mtime/content hash. Manifests themselves are content-addressed and shared.
- File content is stored once by SHA-256. A new snapshot only creates manifest entries; unchanged files reuse their parent entry and are not even hashed again when size, millisecond timestamp and manifest entry agree.
- Identical files inside one folder share one object. A rename is detected by stable file identity where available, with identical-content matching as a cross-platform fallback, so renaming a directory does not double the history's storage.
- Restoring an older node normally starts a new branch (`Another plan`) from that node; the old line, including its automatic restore point, stays intact. If the target is already the tip of another plan (for example when undoing a restore), that plan becomes current again.
- Merges are three-way over a lowest common ancestor in the DAG. Clean changes combine automatically. Conflicting paths are surfaced before any write; the user chooses to keep the current side or take the other plan for all conflicts. A merge result has both parents and therefore forms a visible diamond in the branch tree.
- **Clean up old history** garbage-collects unreachable snapshots, manifests and content objects after abandoned plan pointers are removed, compacts the database, and reports the bytes finally returned. Unreachable undo links that pointed into the removed plan are cleared; a restore's undo point is otherwise treated as reachable and kept.

## User-facing vocabulary

| Internal concept | What the UI says |
|---|---|
| Commit / snapshot | 保存记录 / Saved record |
| Restore point | 还原点 / Restore point |
| Branch | 另一种方案 / Another plan |
| Checkout | 查看当时的文件夹 / Preview this folder |
| Diff | 查看变化 / Compare |
| Merge | 合并两个方案 / Merge plans |
| HEAD | 当前位置 / You are here |
| Revert / restore | 恢复到此时间点 / Restore this moment |
| Conflict | 两个版本都改过这个文件 / Both versions changed this file |
| Garbage collection | 清理旧历史 / Clean up old history |

## Merging plans

In **Plans** mode, select any node that is not the current tip, then choose **合并到当前方案 / Merge into current plan**.

- The dialog shows the two plan titles and predicted changes.
- If no file changed differently on both sides, confirm once; current files are auto-saved and the merge is applied.
- If paths conflict, the dialog lists them and requires a choice: **keep current on conflict** or **take the selected plan on conflict**. Both paths are previewed; nothing is written until confirmation.
- A clean merge with no new content, or re-merging an ancestor, opens a clearly marked no-op dialog with no confirm action.

## Limits to know

- The Windows native shell is the File History UI delivered in this change. `core-history` and the pure `core-state` history machine are shared and compile on other platforms, and the macOS bridge ignores the new history effects; an AppKit history window is not yet wired or tested.
- The tracked scope is the folder that was active when History was opened. Moving to a subfolder and opening History tracks that subfolder separately.
- File contents, relative paths, timestamps and the directory structure are preserved. ACLs, alternate data streams, sparse flags, hard-link relationships and extended attributes are not captured.
- Reparse points (symlinks, junctions and cloud placeholders) are never followed. Readable links are saved as link entries; unreadable reparse entries such as cloud placeholders are skipped consistently so history never hydrates them or treats them as ordinary folders.
- Symlink restore on Windows requires symlink creation privilege; a failed symlink creation rolls back. Cross-volume backup of a symlink is unsupported and also rolls back without losing the original.
- During a background scan the folder may change; a restore re-scans immediately before writing and refuses paths that appeared unexpectedly. Very large first snapshots necessarily take time, but all scanning, hashing, rendering data construction and restore work runs on worker threads away from the Win32 UI thread.
- History objects are stored unencrypted in the user profile. Anyone who can read that profile can read prior file contents, including files later deleted from the tracked folder. Clean up old history or remove the corresponding `%LOCALAPPDATA%\FolioTrail\history` folder if that is a concern.

## Verification

See [docs/dev/ACCEPTANCE.md](dev/ACCEPTANCE.md) for the exact commands, test counts, gallery scenes and the real Win32 smoke flow (preview-only → impact dialog → restore → undo). The gallery fixtures are deterministic synthetic data; the real-window test runs against an isolated temporary folder and profile.
