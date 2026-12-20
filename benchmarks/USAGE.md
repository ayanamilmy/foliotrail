# FolioTrail local alpha · local CLI

Close FolioTrail before applying a plan. Keep plans and indexes outside every source and target. They include absolute paths, hashes and metadata. Use absolute local paths with disposable files first. Each output must be new.

~~~powershell
.\trail.exe index old.json D:\Old
.\trail.exe index backup.json E:\Backup
.\trail.exe find report old.json backup.json
.\trail.exe refresh refreshed.json old.json F:\Old
.\trail.exe audit old.json backup.json
.\trail.exe plan job.json E:\Merged D:\Old D:\Projects
Get-Content -Raw job.json
.\trail.exe apply job.json <REVIEWED_SHA256>
.\trail.exe verify job.json
~~~

Replace the angle-bracket argument with the 64 hex characters printed at planning. Check the outputs and sources first. The hash confirms which bytes you reviewed. It does not authenticate an unknown plan. Use only your own plans.

* `compare SOURCE TARGET` is a read-only, structured JSON report. It classifies every source file as same path, relocated (first independent content match in relative-path order), different (same path, different bytes, even when the original bytes exist elsewhere), missing, or unknown (same file identity / non-file target). It reports shared target matches because one target is not an independent backup for every source. The dual-pane **核对与合并 / Compare & merge** toolbar entry shows the same report, filters, holds all-originals, and then previews the existing non-overwriting plan with real byte usage, conflicts and rename details. Merge is only after explicit review confirmation, uses `UndoJournal::merge`, and re-verifies the output. It never writes back, overwrites or deletes a source. Results are not permission to clean disks. A comparison failure is shown as incomplete, never as zero omissions. File content only: ACLs, ADS, resource forks and timestamps are not preserved.
* The first scan hashes every regular file. Refresh checks the same volume and directory identity, enumerates names and reuses hashes only when identity, timestamps and per-file USN match. Unsupported filesystems rehash. Full audits and merges reread data. An unreadable tree stops the audit. An offline search is historical only.
* Audit matches bytes under any name and rejects identical file identities. Independent files can still share a physical disk. No audit authorizes erasure. Keep independent backups. Symlinks, junctions and repeated hard links in one tree are rejected.
* A merge publishes only into a new sibling of its staging area. Identical versions share an output, distinct or case-conflicting versions receive suffixes. Illegal names stop planning. File data only, no ACLs, alternate streams or resource forks. Empty directories are included.
* Ctrl+C stops the CLI. If no final directory exists, run the same apply command with the printed absolute checkpoint directory as the final argument. It reads both sides of the existing prefix, copies verified bytes to fresh storage and streams the remaining bytes. Allow space for the entire result plus old staging. A damaged prefix requires restarting without the checkpoint. If the target exists, verify first. No automatic cleanup. Windows Ctrl+J shows unresolved batches. Never assume a failed batch wrote nothing.

## Windows opt-in tools

Run Get-FolioTrail.ps1 -Destination <new-folder> to stage the latest published build including prereleases. It makes an explicit HTTPS request and checks the companion digest. Nothing starts automatically. Check the signature yourself.

DirectoryHandler.ps1 -Action Enable sets the current user's Directory default verb only when no override exists. Use -Action Restore before moving the app. This does not replace Win+E or the desktop. The test uses -Action SelfTest with a random registry key.

## 中文摘要

关闭桌面端再执行合并。索引与计划放在来源和目标之外。find 可断盘查询，refresh 核对重连目录身份，audit 会重新读盘校验。相同内容的独立文件仍可能位于同一硬盘，禁止据此直接清盘。不可读即中止。先用 plan 预览，核对路径和冲突后，将输出的 SHA256 填入 apply。目标必须全新。只复制文件正文，不保留权限、备用流或资源叉。中断后可在原命令末尾追加打印的暂存目录，旧临时文件保留。目标已存在时先 verify。工具不会自动清理、替换现有程序或更改默认设置。


## Folder comparison demo

Use `FolioTrail.exe --compare "C:\Demo\old" "C:\Demo\backup"` to open the two-pane check. A scan requires a click. A merge requires separate preview and confirmation. [Reproduce the 1,000-file sample](../docs/demo/README.md).

The UI test harness can also pass `--smoke-exit-ms 45000` and set `FOLIOTRAIL_SMOKE_COMPARE=1` to run a read-only scan on two explicit test folders and fail on exit if a completed result was never painted. Never pass real data to a smoke test.
