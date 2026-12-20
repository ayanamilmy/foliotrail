# Dialog assistant + dual-pane compare / merge — Windows verification ledger

Date: 2026-12-19. Base `034c27a`, branch `feature/dialog-assistant-and-audit`.
Scope: order B then A. No commits, pushes, registry changes, elevation, installation or network use by the product code.

## Build and runtime status

The local unsigned Windows x64 test build uses Rust 1.100.1, x86_64-pc-windows-gnullvm and LLVM-MinGW 20261215 UCRT. Keep the four executables together after extraction. Open FolioTrail.exe and select Dialog assistant in the toolbar. Test with disposable data only.

The isolated toolchain also checks Rust code for x86_64-pc-windows-msvc with LLVM-MinGW for native LMDB C objects. This is a type and lint check, not a native MSVC link. The local rebuild script relies on the prepared Mac host's target/win-env and target/cargo-home folders. The standard build on Windows requires neither folder.

## 悬浮助手快捷操作

1. 打开 FolioTrail 的文件对话框助手，勾选「本次运行启用助手」，在列表中连接目标「打开」或「另存为」对话框。
2. 在「目录位置」中点文件夹右侧的「跳转」，或选中目录再按 Enter。列表优先显示 FolioTrail 左右栏的当前目录，其次是已打开的其他标签页。最多显示四个目录。无法识别地址栏时请用「复制路径」。
3. 连接「打开」后，点击「填入剪贴板图片」，或让助手获得焦点再按 Ctrl+V。助手按需读取位图、生成本地临时 PNG 并填写文件名。若要先看图，切换到「剪贴板图片」页并选择预览。请核对目标窗口，最后手动确认打开。网页可能在确认后立即上传。
4. 测试时用非敏感图片。临时文件留在本机，超过 24 小时后在下一次启动时清理。「另存为」不提供图片填入。

On 2026-12-20, automated clicks drove both the four-click preview flow and the one-click shortcut against GetOpenFileNameW on Whisky Wine 7.7. Both start after attachment. The local fixture separately clicked Open and read the selected PNG. Both copies measured 106937 bytes with SHA-256 4d0f3718cef1139cb091e4e117529a0d217a681deadb6a695518469164840f9e. No network upload was performed. The video uses a separate capture build, with the same assistant logic. Native Windows checks the full filename. Wine checks the field length to avoid a cross-process WM_GETTEXT crash. This compatibility environment lacks the UI Automation address bar. Native folder navigation still needs Windows validation.

## Try the two-folder sample

Extract the whole archive to a writable local folder. Run `Try-Compare.cmd` or launch `FolioTrail.exe --compare LEFT RIGHT` with two absolute paths. The panel opens without scanning. Click **Check files** or **开始只读核对**. Expect 20 rows to review out of 1,000. Merge is optional and writes into a new directory. The browser-only example is in `FolioTrail-Demo/index.html`.

## What is verified

| Area | Status | Evidence |
|---|---|---|
| `core-ops` structured compare, cancellable scans, plan preview details | Verified | `cargo test -p core-ops` (see final command log). Fixture: 1000 + 1000 files of 19 bytes, 600 same-path/same-content, 380 relocated/renamed, 10 same-path different, 10 missing, 10 right-only; 980 matched, four classes 600/380/10/10; plan has 1400 regular files, 6 directories, 26,600 bytes; execution verifies and leaves both sources at 1000 files. |
| Hard links / identity, conflict plus elsewhere copy, Chinese + case-insensitive path, shared target | Verified | Unit tests `compare_hardlinks_never_count_as_a_second_copy`, `compare_unicode_case_and_shared_target` |
| Reject same / nested / virtual roots, symlink root, cancellation, changed source, cancelled merge, originals unchanged | Verified | Unit tests in `crates/core-ops/src/consolidate.rs` |
| Compare / merge and assistant reducers, default-off gate, modes, stale tokens, dedup, same-name, paging, invalid path recheck, temp-PNG state | Verified | `cargo test -p core-state` (`compare::tests`, `dialog_assistant::tests`) |
| Image limits + DIB header wrapping | Verified | `cargo test -p core-media imagekit` |
| Owned temporary PNG store (prefix-only cleanup, ownership, symlink root, oversize refusal) | Verified | `cargo test -p os-win temp_files` |
| Layout/hit tests for toolbar entries and the compare sheet and separate assistant window | Verified (pure geometry) | `cargo test -p app-win --lib`; see hardware gallery checks below |
| `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p torture-suite` | Verified | fmt and clippy passed; workspace tests: 153 passed, 0 failed, 2 explicitly ignored opt-in stress tests (100k disk pressure, one-million index). Torture: 16 passed, 2 ignored. `ui-gallery` on macOS is a no-op warning (no offscreen D2D renderer). |

## Windows x64 compatibility checks on macOS

* Whisky Wine 7.7 with DXVK rendered the main window and a separate 420 × 700 assistant. The assistant presented a frame and the smoke timer closed the process with exit code 0. The fixture showed 1,000 left and 621 right top-level entries, with relocated files in subdirectories. The default D3DMetal path returned E_NOTIMPL. The separate WARP gallery returned E_INVALIDARG. No compatibility DLLs are bundled.
* The release Windows CLI completed compare, plan, apply and verify on the 1,000 + 1,000 fixture. All 2,000 source files were byte-identical to the input ZIP, and the output had 1,400 files, 26,600 bytes and all distinct source contents. The first run exposed a 1 MiB stack allocation in the hash loop, now heap-allocated.
* 89 Windows tests passed across core-state (38), app-win (25), os-win (10), core-media (3), and core-ops (13), including a child process writing and reading a hidden Win32 Edit with a Unicode path. Both opt-in stress tests also passed separately on macOS.
* Run Smoke-Assistant.cmd after extraction to test the assistant frame on a Windows desktop. It launches the adjacent executable against the package folder and closes after 3.5 seconds. This checks presentation only. It does not enable dialog control or send keys.

* A separate 45-second GUI smoke run presented the actual comparison result with counts 600 / 380 / 10 / 10, unknown 0. The assistant is disabled by default. Tests on Wine exercised real common-dialog controls in an isolated test process, verified Unicode filename fill for Open, refusal on Save As, stale PID and detach behavior. The full UI Automation attachment test stopped at COM registration error 0x80040154. Production attachment still requires UI Automation.
* `ui-gallery --hardware` produced 22 offscreen PNGs using the Windows painter with DXVK and a CPU readback path. Images 17–22 use synthetic data. English and Chinese layouts were checked at 100% and 150%. The default WARP/WIC run is still required for Windows CI.
* Native checks available on an interactive Windows session include `cargo test -p os-win --lib -- --ignored common_dialog_round_trip` and `python tests/torture/assistant_windows.py target/debug/app-win.exe`. The former opens disposable Open and Save As dialogs. Native CI has not been triggered.

## Native Windows 11 verification still pending

The following compile for Windows. They still require runtime tests on Windows 11.

* `crates/os-win/src/dialog_assistant.rs` — UI Automation/Win32 adapter (enumerate, validate, attach, address-bar navigation, single filename fill, folder listing, recent downloads, staging path recheck).
* `crates/app-win/src/main.rs` — toolbar/input/effect wiring for the compare sheet and separate assistant window, clipboard CF_DIB/CF_DIBV5 read, temporary PNG creation and drag-out.
* `crates/app-win/src/paint.rs` — Direct2D drawing of the compare sheet and separate assistant window; `layout.rs` hit targets; `i18n.rs` strings.
* App-win Windows-only dependency features added to the cached `windows 0.58` crate: `Win32_System_Com`, `Win32_UI_Accessibility`, `Win32_UI_Input_KeyboardAndMouse`.

Host-side geometry tests cover edge placement, negative monitor coordinates, compact controls, minimum size, DPI scaling and the visibility policy. They do not exercise Win32 message dispatch.

## Windows manual checklist (must be run on Windows 11)

1. Build from the branch: `cargo build -p app-win -p shell-host-win -p elev-worker-win` and `cargo test --workspace`.
2. **Default off**: start app, open `对话框助手 / Dialog assistant` toolbar entry. Confirm the enable checkbox is off and "find dialog" does not enumerate anything until it is checked. Turn it on, then off again while a dialog is attached: the attachment must clear and further actions must not fire (manual; state reducer already has a test).
3. **Save As minimal loop**: open a deep folder in the left pane (for example `C:\临时\深层\中文目录`) → open Notepad → “另存为” (Save As) → return to FolioTrail, click `查找标准对话框`, select the Notepad dialog from the candidate list, choose the folder row, click `跳到此目录`. Confirm: the original dialog is the same window, the original filename is unchanged, the dialog is at the deep folder, and nobody has clicked “保存”. Click Save yourself. Record the actual result.
4. **Focus/stale handling**: repeat 3, but after selecting the dialog click another window before clicking `跳到此目录`. Expect a focus error, no navigation, the attachment cleared, and the `复制目录路径（备用）` path still usable. Also close the dialog before navigating; expect stale rejection.
5. **Permission mismatch**: run a file dialog in an elevated app, select it from the helper; expect an access error and explicit copy-path fallback. Do not elevate FolioTrail to make it pass.
6. **Open dialog single-select**: use Notepad “打开” or a browser file input dialog. Attach it, stage one file from a pane tab, click `填入打开文件框（单选）`. Confirm the field contains exactly that path and the dialog is still open; click Open yourself. Staging two files must not concatenate paths; use drag to a page drop zone or select manually.
7. **Browser local HTML**: open a local HTML page with a file drop zone/file input (no real upload). In an Open dialog, verify single-filename fill and cancel. Try staging two files and dragging from `暂存清单` to the page; if unsupported, confirm the clear degradation text and copy-path fallback. Do not upload anything.
8. **Chinese path, different DPI, multi-monitor**: repeat 3 with `中文/空格 目录`, at 100%, 150% and 200% scaling and on both monitors; resize the main window; check Esc closes only the assistant; check keyboard Up/Down selection and Tab cycling; check the dialog remains the same window and layout remains usable.
9. **Cancel/close**: start a scan with a large folder and click 取消; start a merge preview then cancel it; confirm the UI never says success. Close the sheet during a scan and confirm no late toast/result appears.
10. **Staging**: add the same file twice (must not duplicate), add two different files with the same basename (must flag 同名), delete one staged file and click `重新检查路径` (must mark 失效 and refuse filename fill), remove/clear items.
11. **Recent downloads**: click `加载最近下载文件`; confirm it reads only after that click. No background enumeration should happen.
12. **Clipboard image**: copy a small image, click `预览剪贴板图片`, confirm preview, click `生成临时 PNG`, verify the path is under `%LOCALAPPDATA%\FolioTrail\dialog-assistant-png\ft-dialog-*.png`. Drag it to a local drop target that is not an upload page, or use single filename fill on an Open dialog, then confirm the file still exists after closing the sheet. Do not use confidential content. Check that after 24h (or a synthetic old timestamp) only `ft-dialog-*.png` files in that folder are cleaned.
13. **Compare / merge**: open the dual pane with the two test directories (order says compare left against right). Click `核对与合并`, confirm no scan happens before `开始只读核对`; observe counts 1000/600/380/10/10 and the “not a cleanup permission” warning; toggle `只看没找到原内容`, browse categories, select a row and use `定位源` / `定位目标`; pick a **new** output folder, click `生成合并预览`, confirm the shown bytes/free space, conflict summary, and PageUp/PageDown rename/conflict pages; confirm only explicitly. Verify 1400 output files and both sources unchanged. Repeat with a source file changed after preview (must fail and not publish), a target folder that already exists (must fail), a tiny free-space quota (must fail), and cancel during merge (must not mark success). Save-As dialog mode must show “仅跳目录”; no write-back, overwrite or delete control exists.
14. **UI gallery / screenshots**: on Windows run `cargo run -p ui-gallery -- --out target/ui-snapshots/`; capture the compare sheet (result + plan preview) and standalone assistant window. No new gallery scenes were added in this round; the macOS host only verified that the command exits with the platform warning. Pixel/DPI/IME verification is pending.
15. `git diff --check`, `git status --short --branch`, ensure `target/TASK.md` is untouched and ignored.

## Known limits to state in acceptance

* The independent tool window has its own HWND and Direct2D renderer. Check that opening it leaves the current focus intact. Attach to a dialog, move it, minimize it, switch to an unrelated app, return, then close the dialog. Verify visibility, placement, disconnection, Esc, reopening, and main window shutdown. Visibility updates on a one-second timer.
* Navigation relies on the standard dialog's Alt+D/Ctrl+L address-bar shortcut, UIA ValuePattern and a verified focused edit before Enter. If the address bar is not identified, the feature stops and offers the explicit copy-path fallback. It never invokes the Open/Save button. The dialog must be foreground; the adapter raises it (SetForegroundWindow) and aborts if focus changes. This path is unverified on Windows.
* Dialog detection uses HWND class `#32770`, a filename control (`0x47c`), and Open/Save/打开/保存 captions. Other languages, non-standard or custom dialogs are not listed.
* Open dialogs support single filename fill only. Multi-select open and Save As do not accept filename fills; use the original dialog, drag-out where supported, or copy the folder path.
* Staging is in-session only (no persistence, no copying/upload), uses session path references. Recent downloads uses `%USERPROFILE%\Downloads` (Known Folder redirection / OneDrive redirects not followed). Settings currently persist only for the app session; default is off on every launch.
* Lists are capped: directory listing 200 entries, recent downloads 60, up to 3 dialog candidates, 8 staging rows, 4 places. Compare rows and browse files show 8 / 4 per page. The compare and assistant layouts have a compact branch below 640 DIP height; pure geometry tests cover a 920x560 DIP window (150% scaling on the 1380px default) and 150% offscreen captures were reviewed in the compatibility environment.
* Clipboard images accept CF_DIB/CF_DIBV5 up to 64 MiB, max 8192 px side, 256 MiB decode allocation, 64 MiB encoded PNG, preview edge 320. Only explicit clicks read it. Temp PNG retention is 24 hours from startup cleanup, per-user LocalAppData default; only `ft-dialog-*.png` regular files are removed by our cleanup.
* Compare scans fail whole on unreadable/reparse/cloud-placeholder entries instead of silently treating them as missing. Plan merge copies file content only (no ACL/ADS/resource forks/timestamps). Shared-target matches are not independent backups. Results are never a cleanup permission.
* Native Windows 11 UIA, clipboard, DPI, screenshots and real Open / Save As interactions remain unverified.
