# File history design note

1. **Crates touched**: new `core-history` (DAG, content-addressed incremental store, restore/merge/GC); `core-state` (pure history-screen state); `app-win` (Direct2D history screen, worker adapters); `ui-gallery` (visual scenarios). No unsafe code is added.
2. **Public contracts**: `HistoryStore` records content-deduplicated snapshots, exposes branch pointers and parent links, previews diffs/folders, plans and applies guarded restores, merges, and garbage-collects unreachable data. Restore always records an automatic restore point and returns an undo point.
3. **Unsafe impact**: None. All new Rust is safe; filesystem work stays off the Win32 UI thread.
4. **Parity / UX IDs**: OPS-05 (durable undo history) extended with Time-Machine-style file history; ordinary-language vocabulary replaces Git terms in the UI.
5. **Tests to add**: unchanged-file dedup and disk usage; rename + diff stats; preview never mutates; restore auto-point/undo; rollback on injected failure; merge with clean and conflicting files; GC + compaction; stale token UI protection; restore confirmation cannot be bypassed.
