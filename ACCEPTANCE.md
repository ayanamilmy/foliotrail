# Native branch verification ledger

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
