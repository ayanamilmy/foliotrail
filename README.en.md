# FolioTrail 1.0

[中文](README.md) · [User guide](GUIDE.md) · [Test results](TESTS.md)

A local Qt desktop file manager with two panes, recoverable merges, an offline SQLite catalog and read-only disk comparison. The UI is in Chinese. No account, telemetry, publishing or remote indexing. Project code is MIT licensed. Dependencies retain their own licenses.

## Run

On Windows, extract the whole folder and launch FolioTrail.exe alongside _internal. On Linux x86-64, extract on a Linux filesystem and run `./FolioTrail/FolioTrail`. The local build was tested with Ubuntu under WSLg and Wayland. Use `QT_QPA_PLATFORM=wayland` if necessary. macOS requires a native source build and remains untested.

Use Python 3.12 or 3.13 in a virtual environment. Run the following in the repository root.

```sh
python -m pip install -r requirements.txt
python app.py
python -m unittest -v
python bench.py 20000
python -m pip install pyinstaller==6.22.3
python build.py
python smoke.py dist
```

Pass two paths to open a specific pair of folders. Otherwise the last session is restored. Set FOLIOTRAIL_DATA to relocate the local profile, including paths, history, checkpoints and indexes.

## Working with files

- Ctrl+T opens a tab, Ctrl+L edits the path, Ctrl+F searches recursively, Ctrl+Shift+F filters the current list. Ctrl+K opens the disk catalog. Space previews the selection, F2 renames it and Ctrl+M previews batch renames. Use the right-click menu for Open With and Properties.
- Drag to the opposite pane to copy into its current directory. Shift-drag requests a same-volume move. Ctrl+C/X/V work in the lists. Cross-application paste copies. Conflicts can be numbered, skipped or stopped. Delete requests system trash after confirmation.
- The queue supports pause and cancel. Retry replays the last failed operation after confirmation. Completed items may remain. Ctrl+Z and Ctrl+Y reverse or redo eligible single-file operations up to 16 MiB, after identity and hash checks. Undoing a copy moves it to a sibling .ft-undo-*.saved file. The original remains intact.
- Open 安全合并 to merge the two pane roots and optional extra sources. Select a new target outside all sources. Use 生成预览 to inspect the tree and conflicts. Confirm to copy. Equal files at identical relative paths share one output by default. All contributing sources are hashed again. Different versions are retained. Interrupted jobs can be loaded using 载入上次任务. Regenerate the preview and confirm. Resume compares the partial prefix, rechecks existing outputs and refuses changed manifests.
- Open 多盘检索与核验 to index a folder explicitly, search disconnected catalogs or reconnect the same directory. Choose 只读对比与核验 for live hashing. Only successful independent-volume content matches contribute to the verified count. A different volume may share the same physical device. Unknown or unreadable entries require investigation. Export JSON outside the scanned trees.

## Limits

Use trusted, stable local paths. Neither scans nor verification provide atomic filesystem snapshots. Only regular data streams and directory layout are copied. Permissions, alternate streams, timestamps and extended attributes are outside scope. Do not erase a disk solely on the strength of an index or this report. No automated disk erasure is provided.
