# Native branch verification ledger

## Dialog assistant + compare / merge (2026-12-19, pending Windows verification)

The assistant now has its own Win32 window and renderer. Host tests on macOS passed (152 passed, 2 ignored). Cross-target checks include all Windows MSVC targets and an x64 GNU/LLVM release build. Windows runtime, UI Automation and visual checks remain pending. See [the checklist](docs/acceptance/DIALOG_ASSISTANT_AND_COMPARE.md).

## Alpha.4 verification

The Windows workspace passed 136 tests with two opt-in stress tests skipped. The graph layout tests include 100,000 synthetic records. The F1 virtual practice session and Windows stage-all dialog were exercised in isolated folders. The recorded restore and undo matched 1,000 and 300 file names and SHA-256 hashes respectively. No macOS File History UI is included. Earlier milestone notes below describe intermediate builds. Raw local logs and desktop captures are omitted for privacy.

## Design note
1. core-state and core-ops own confirmation, receipts and journal state. os-win, app-win and ffi-mac adapt shell effects.
2. New contracts cover confirmation actions, durable reservations, bounded worker frames and capability checks. Existing VFS entry points remain compatible.
3. Unsafe additions are confined to Windows OS and shell wrappers. Rust core crates forbid unsafe.
4. Priority IDs are OPS-02/03/04/05, SHL-01/02, SRCH-01/02, MED-01/02, ARC-01 and NAV-05.
5. Regressions cover lost files, refused replay, crash recovery, IPC interruption, invalid data, live isolation and UI actions.

## Initial review at a3f6896
Both supplied cases failed before changes. Undo recursively removed the edited copy and the file added to a new directory, returning success. Both passed after c8dfc11 along with three additional batch, identity and reparse tests. Windows and Mac route through the shared engine. Mac also records ZIP creation.

## Windows verification on 2026-12-17

Windows 11 build 22631, x86_64 MSVC, rustc 1.100.1. Source base a3f6896, fast-forwarded from fa1dac6. Tests use temporary fixtures. No installation, default-handler changes or push. The older Python release has a separate implementation. Its merger and offline catalog do not exist in this native build.

| Check | Observed result |
|---|---|
| cargo fmt --all -- --check | Passed |
| cargo clippy --workspace --all-targets -- -D warnings | Passed |
| cargo test --workspace | 55 passed. The long disk benchmark runs separately |
| cargo run -p ui-gallery -- --out target/ui-snapshots/ | Six generated scenes reviewed. Back, forward, up, refresh, path, status, tabs, focus, transfer drawer and CJK labels visible. Fixtures use synthetic data |
| cargo build --release -p app-win -p shell-host-win -p elev-worker-win | Windows MSVC optimized binaries |
| python tests/torture/gui_windows.py target/release/app-win.exe | Actual Win32 message loop. The harness posts F5, Home, F2, text and Enter to its own window. Before the fix original.txt became original.txtnew. After the fix new.txt retained the original bytes and the other pane stayed empty |
| cargo test --release -p torture-suite --test disk -- --ignored | Two physical runs. Initial listing 71.97 ms, filter and size sort 5.15 ms, copy and verify 245.94 s. Staged version created 100k files in 74.33 s, listed them in 79.60 ms, filtered to 10k and sorted in 3.56 ms, copied and verified 50k in 378.85 s. Sampled peak working set about 166 MiB for the test process. Concurrent compiles during second run. Measurements predate the history display change. No cold-start, GPU, frame-time or controlled throughput claim |
| Fault tests | Separate process exited with code 77 during a reserved undo. Restart refused ambiguous replay. Shell worker delay was injected and timed out at 1500 ms. Malformed input terminated a worker. A fresh process answered and queried a real temporary file via COM |
| Torture | Real 300+ character paths, CJK/RTL/emoji, directory junction cycle, 10k actual renames and a subsequent live notification. Separately generated 10k events exercise coalescing. The 15-second stalled backend is simulated and cancelled early. Corrupt media, archive path and collision cases tested |
| cargo check --target TARGET -p core-ops -p core-watch -p core-index -p core-state -p core-plugin | Passed for x86_64-unknown-linux-gnu and aarch64-apple-darwin. No AppKit build, Mac GUI, Linux GUI or CI run here |

## Feature review against PARITY_MATRIX.md

A partial row lists the available path and the remaining gap. A state test does not establish end-to-end UI parity.

| ID | Evidence and limits |
|---|---|
| NAV-01 | Navigation actions, parent and refresh/stop chrome. Mouse side-button state tested |
| NAV-02 | Tabs and reopen state tested. Full tear-off and cross-window tab gestures unverified |
| NAV-03 | Breadcrumb and address edit, terminal dispatch test. Sibling dropdown incomplete |
| NAV-04 | Local volumes, home and sidebar. Full Quick Access management incomplete |
| NAV-05 | Independent pane loads and stale-token tests. No measured 16 ms guarantee |
| NAV-06 | Opposite-list drop target works in state tests. Breadcrumb and tab hover switching missing |
| VIEW-01 | Details and grid rendered. Full Explorer mode set and per-folder persistence missing |
| VIEW-02 | Snapshot sort and filter tested. Collapsible grouping incomplete |
| VIEW-03 | Asynchronous sizes with incomplete results suppressed. Column customization incomplete |
| VIEW-04 | Filter and hidden flags in model. Full Explorer visibility and checkbox settings missing |
| OPS-01 | Selection, cut dimming, Escape, pane drag state. Marquee and external clipboard ownership incomplete |
| OPS-02 | F2 tested on Windows. New folder, recycle request, explicit permanent-delete confirmation. No live destructive or UAC approval tests. Permanent deletion and extraction still have path races under concurrent hostile replacement |
| OPS-03 | Pane copy, WM_DROPFILES and CF_HDROP import. No full outbound OLE, virtual streams, preferred move effect or right-drag menu |
| OPS-04 | Two local and one remote job permits, checkpoint pause/cancel, throttled UI updates, keep-both, SHA-256 staging. No bandwidth slider, per-device adaptation, byte resume, complete retry/conflict UI, ADS, sparse or ACL guarantee. Cross-volume moves lack verified transactional rollback |
| OPS-05 | Durable reservations and copy redo, batch preflight, changed-content and identity refusal. Interrupted reservations quarantined. Forward mutations lack full prelogging, atomic batch recovery and automatic resumption. Ctrl+J shows recent entries in a read-only paged Windows dialog. Persistence of the source path and undone status is tested. Dialog interaction unverified. Retained items take space. A failed batch may leave unjournaled results |
| OPS-06 | Restart Manager diagnostics exist. Unlock and retry workflow incomplete |
| SRCH-01 | Local filter, recursive cancellable search and size aggregation. Optional es.exe helper and macOS mdfind untested. No direct Everything protocol, MFT/USN, saved offline catalog or incremental drive reconciliation |
| SRCH-02 | UNC via Windows paths. No live remote test, transport timeout or full remote adapters for SFTP, WebDAV, ADB and MTP |
| SRCH-03 | Saved queries missing |
| MED-01 | Text and bounded image preview with cancellation. Image worker and LMDB round-trip tested. No complete details pane |
| MED-02 | Preview cache keyed by identity, path, size, modification and edge. Full viewport thumbnail scheduling, video and document thumbnails incomplete |
| ARC-01 | ZIP/TAR/TGZ browsing and extraction, ZIP creation. Windows shortcuts and Mac source wiring. ZIP round trip tested. No 7z or RAR adapter |
| ARC-02 | ISO and VHD mount/eject missing |
| SHL-01 | Disposable STA worker, bounded frames and filtered command subset. No restricted-token isolation or full extension coverage. Same-user code remains trusted |
| SHL-02 | Native properties dispatch. Permissions and unblock UI not exercised |
| SYS-01 | Recycle request via OS. No bin namespace browser, restore history or purge |
| SYS-02 | WSL paths normalized. No verified BitLocker, CfApi, safe eject or cloud hydration safeguards |
| SYS-03 | No manager takeover performed. Reversible registration, single-instance Win+E daemon and installer identity incomplete |

## Muscle-memory checks and other boundaries

1. Terminal address actions pass a dispatch test.
2. Stem selection and Tab chaining pass state tests. Real Windows text replacement passes.
3. Right-drag options missing.
4. Cut dimming and Escape pass state tests. Exact alpha unmeasured.
5. Side buttons pass state tests. Middle-click coverage partial.
6. Slow-click rename unverified.
7. Properties action wired. Security tab and unblock untested.
8. Removable media and virtual disk actions incomplete.
9. Drag-edge scrolling incomplete.
10. Open/Save companion absent. No injection or system shell replacement.

The WASM host accepts one optional numeric preview annotation with no imports. Custom columns and a plugin manager are absent. UAC uses a fixed operation, an absolute sibling executable and an exit status. No unrestricted privileged service exists. The helper validates local names and checks directory handles. Approval, signed distribution and adversarial race testing remain outstanding. The Windows gallery is illustrative. Real GUI coverage is limited to the recorded messages. Mac native behavior and accessibility require separate hardware verification.

## File History verification on 2026-12-18

Design note: `docs/HISTORY_DESIGN.md`. User guide and limits: `docs/FILE_HISTORY.md`. No `unsafe` was added; all scanning, hashing, diff construction, apply/rollback and GC run on blocking worker threads. New shared crates are `core-history` (DAG + content-addressed store) and the pure `core-state` history reducer.

| Check | Observed result |
|---|---|
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --workspace --all-targets -- -D warnings` | Passed |
| `cargo test --workspace` | 132 passed, 0 failed, 2 ignored after ignore semantics + DAG + tutorial overlay; exact log `docs/acceptance/evidence/triple-workspace-tests.txt` |
| `core-git` tests | 13 passed (isolated temp git CLI as oracle only): previous 10 plus ignore-aware status/stage_all tests (nested .gitignore, negation, directories, info/exclude, global excludesFile, tracked .env, ignored .env, ignoreCase/XDG fallback, refusal on invalid ignore leaves index untouched). Log `docs/acceptance/evidence/git-ignore-tests.txt`; limitations in [GIT.md](docs/acceptance/GIT.md) G2c |
| `history_perf` core microbenchmark | Isolated temp files, Windows release. Pass 1 stopped rewriting+fsyncing existing objects; pass 2 added a per-store verified-object cache (plan/restore/export still freshly re-hash with `verify_blob_file`) and stack hash buffers. 1000 files ×3 samples median: unchanged sync 308 ms, incremental 306 ms, plan 546 ms, apply 1048 ms (initial baseline 1906/2039/4146/16562 ms). Still far: 10000-file 2 samples ranged first snapshot 20.5–84.3 s, unchanged 3.7–21.0 s, plan 5.4–6.3 s, apply 9.7–10.8 s; high run-to-run variance, no Arke/UI/Mac data. Raw JSON/logs + method `docs/acceptance/PERF.md`, evidence `history-perf-final-*.json` |
| Git write UI (`G2b`) | Windows real-window smoke against an isolated temp Git repo: “Git actions…” button opens a staging dialog with scope/impact text; “Stage all changes” stages modified + untracked paths and refreshes counts (git status checked, worktree/HEAD unchanged); “Unstage all” resets all staged paths to HEAD in index while leaving worktree edits (git diff/index checks). Screenshots `docs/assets/history-git-write-dialog.png`, `history-git-staged-all.png`, `history-git-unstaged-all.png`; log `docs/acceptance/evidence/git-write-ui-smoke.txt`. Limits: only explicit stage-all/unstage-all; no commit message, per-path staging, branch, merge/conflict UI, preview tree, persistent protection point or fault injection |
| `core-history` tests | 30 passed: previous plus Git metadata exclusion (`.git` is never captured, previewed, restored or merged; nested `.git` and manifest read filtering covered); pinned/undo-link-safe GC, explicit forget-links, selective and transactional restore regressions remain |
| `core-state` history tests | 25 passed total; plus tutorial 5-step/back/reset/exit pure state machine and no OS effects |
| `app-win` library tests | 11 passed; plus tutorial overlay button hits, blocking of underlying clicks, and footer reopen hit test |
| `cargo run -p ui-gallery -- --out target/ui-snapshots/` | 14 PNG snapshots generated; added `14_history_git_readonly.png` showing the localized read-only Git summary subtitle; `13_history_gc_forget_links.png`, pin, recovery and restore-impact scenes retained. Copies under `docs/assets/history-*.png` |
| `python tests/torture/history_gui_windows.py target/debug/app-win.exe work/history-live-gc-toggle` | Passed after P0-5 against the real Win32 message loop in an isolated temporary folder/profile (10 screenshots): first open, external change/reopen, old preview, impact dialog, tokenized confirm, auto point, undo, manual point, default safe cleanup preview/dismiss; exit 0. Log `docs/acceptance/evidence/gc-forget-live-smoke.txt` |
| `python tests/torture/history_single_file_gui_windows.py target/debug/app-win.exe work/history-live-pin` | Passed after P0-3 with pin step: clicked `☆ 固定`, button becomes `★ 已固定`, toast states cleanup keeps it and its path, disk unchanged, selection remains; then clicked report.txt preview row and confirmed single-file recovery: only `report.txt` returned to BEFORE, `brand_new.txt`/`keep.txt` stayed and unselected deleted `old_only.txt` stayed absent; exit 0. Log `docs/acceptance/evidence/p0-green-live-pin.txt` (same as `p0-green-live-single-file.txt`); screenshots `docs/assets/history-live-pin-point.png`, `docs/assets/history-live-single-file-plan.png`, `docs/assets/history-live-single-file-result.png` |
| `python tests/torture/history_git_readonly_gui_windows.py target/debug/app-win.exe work/history-live-git-readonly` | Passed after Git read-only UI: isolated temp Git repo with staged/unstaged/untracked each 1; real window shows read-only summary line and no `.git` in history list; app leaves `.git/index`, `.git/HEAD` bytes and `git status --porcelain` unchanged; exit 0. Log `docs/acceptance/evidence/git-readonly-live-smoke.txt`; screenshot `docs/assets/history-live-git-readonly.png`. Ordinary non-Git history smoke also passes (`git-exclusion-regress-smoke.txt`) |
| `cargo build --release -p app-win` + same native smoke against `target/release/app-win.exe` | **Pre-P0 baseline only:** release build and isolated native smoke passed before the P0 transaction rewrite. Release has not been re-run after P0; the post-P0 smoke above is debug only |
| Isolated profile | History files were created only under the temporary `LOCALAPPDATA\FolioTrail\history`; no metadata folder was placed in the tracked folder |

Limits found or not covered after G1c and the performance baseline: the File History window is wired only into the Windows native shell. `ffi-mac` compiles with the shared reducer/effect enum and intentionally ignores the history effects; no AppKit history screen was built or tested here. ACLs/ADS/hard links are not captured; uncommon Windows attributes and links/reparse points block destructive replace as unknown-fidelity items (save-as remains), but ADS detection has no dedicated test. Windows symlink restore requires privilege. Pinned points and undo/restore/merge references are GC roots by default; safe GC never clears live undo links. The cleanup dialog has an explicit forget-undo-links toggle; that toggle and branch-deletion reclamation lack a dedicated real-window flow; storage budget and naming restore points remain absent. Native Git (`core-git`) has a pure-Rust read-only reader + a read-only Windows history summary subtitle (async, generation-filtered, no cancel of underlying scan yet), `.git` is excluded from all core-history scans and old-manifest reads, and **core-only explicit** `stage_paths`/`unstage_paths`/`commit`/`create_branch` plus **clean-only** `switch_branch` (requires completely clean worktree/index/no untracked/conflict; plain regular files only; index+HEAD lock, in-memory backup, atomic file replace, rollback attempts; no persistent protection point). There is a **Windows explicit Git staging dialog for stage-all/unstage-all only** (scope text, success counts refreshed; no commit message, branch, merge/conflict UI), **no impact preview/persistent automatic protection point, no branch delete/rename/safe merge/conflict handling**, no fault injection for crash windows/rollback failure, no `gix` pin (registry unreachable/no cache), and git filters/autocrlf/.gitignore/index v4/reftable/alternates/SHA-256 remain unsupported or untested (see GIT.md). Only a core-history temp microbenchmark baseline exists (`docs/acceptance/PERF.md`): no Arke/RustyFiles/Finder comparison, no UI cold-start/frame/100k/search/dir-switch/background snapshot/dirty-Git measurements, no Mac numbers; 10k-file sync is tens of seconds and far from target. Return-now/viewing is a text+button partial improvement, not a DAG redesign. Real process-kill UI restart, release re-run after P0, very large scans, hostile concurrent mutation outside injected failures, Mac AppKit, complete native Git writes/integration, Arke benchmarks and beginner tutorial have not been verified. See [P0.md](docs/acceptance/P0.md), [GIT.md](docs/acceptance/GIT.md), [PERF.md](docs/acceptance/PERF.md), [PARITY.md](docs/acceptance/PARITY.md) and [HARD_GOAL.md](docs/acceptance/HARD_GOAL.md).

### 2026-12-18 晚间三项限定（结果与限制）

- ① Git ignore-aware untracked status / stage_all 重验 / 不可靠拒绝：core-git 13 通过，见 GIT.md G2c。
- ② DAG 真实界面增量：缩放/平移/主线折叠/定位当前/键盘/裁剪/更大节点/可见性过滤；见 P0.md 晚间三项限定、`docs/assets/history-graph-controls.png`。不是完整精美 DAG。
- ③ 新手练习：共享 core-state 5 步状态机 + Windows 自绘叠加层（虚拟照片、高亮主按钮、结果/进度/上一步/重置/退出）；见 P0.md、`docs/assets/history-tutorial.png`。尚未绑定真实历史控件或 Mac 真机；首次提示/Help 菜单/人测未完成。
