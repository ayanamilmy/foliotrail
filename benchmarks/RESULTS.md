# FolioTrail local acceptance · 2026-12-18

Windows 11 build 22631, Intel i5-14500HX, 16 GB, Rust 1.100.1 MSVC, Python 3.13.7, psutil 7.2.0. Local work based on v2-rust 5cfc849. This report does not describe a published upgrade.

## Public package

Downloaded [alpha.2](https://github.com/ayanamilmy/foliotrail/releases/tag/v2.0.0-alpha.2) including both companion checksums. The observed SHA256 digests matched.

| File | SHA256 |
|---|---|
| FolioTrail-Windows-x64.zip | 89439f3e03194fc18bf0603a9779c7bb4273ee92f6b4edb0810d62fdddeeb4a7 |
| FolioTrail-macOS-arm64.zip | f250b3c83963f7b7f01b1e9224eaa1953aed19b57c7050c6cf35b45f6699e7c6 |

Extracted under a Chinese path. All three Windows executables returned NotSigned. A fresh process with redirected USERPROFILE, HOME, TEMP, TMP and app data, no CLI arguments and no FolioTrail settings reached a visible window responding to WM_NULL in 840.23 ms. RSS 141697024 bytes. Reopen 619.73 ms, RSS 142458880 bytes. Two-second idle samples 0.0% of a core. F5, End, F2, WM_CHAR, Enter renamed a temporary Chinese file and preserved its bytes on both runs. The initial Home-based harness selected an automatically created appdata directory in the disposable profile. Corrected the fixture selection before scoring. No blocking in-app dependency or setup dialog observed. Existing host dependencies, no VM reset, no cache flush, no browser SmartScreen test. This is a process-start probe and a separate functional check, not time to a fully painted listing.

macOS archive layout inspected only. Run mac_first_run.sh under a disposable account with DISPOSABLE_ACCOUNT=yes and the ZIP path. No Mac, AppKit runtime, Gatekeeper, Finder, certificate signing or notarization test here. Cross-checking Rust crates does not validate the native UI.

## Workloads and boundaries

The real-disk run started at eab142b. It generated 100000 physical files with decimal contents under a temporary directory, then enumerated, filtered and sorted 10000 matches. The transfer stage independently copied and verified 50000 files. It used the existing copy engine without a UI or journal. Total 1177.11 s including cleanup. Compiler and GUI workloads overlapped. The slow small-file result needs investigation before publishing any throughput claim. See [raw timing](disk.txt).

The [million-row test](million.txt) builds synthetic arena entries in memory. No million-file enumeration or volume-wide MFT claim. Stalled VFS in torture tests uses a simulated backend. A live offline SMB server was not tested.

The [window probe](window_probe.py) passes an identical disposable directory to three portable programs in sequence, polls for a responsive visible window at least 450 × 300, then samples CPU and RSS of its owning process. Window visibility can include onboarding. The probe cannot prove which folder finished rendering, and helpers are excluded. One sample per app and fixture, no cache resets or randomized order. These are diagnostic numbers only. Do not use as a ranking.

* Windows FolioTrail local build through a9ae49c, before the outbound drag change.
* [Arke v0.13.2](https://github.com/Koimsurai/Arke/releases/tag/v0.13.2) arke-0.13.2.exe SHA256 b502eac7cdc6e5ba76c9e73735e1626cf428c5a70b63474f16b0e678d7a21a98.
* [RustyFiles v1.3.0](https://github.com/gelenmedya/rustyfiles/releases/tag/v1.3.0) rustyfiles-win-Portable.zip SHA256 d3794dce3365acc2130569752a42f921f30f8eaf5d6c019ab0e83e9a2a09675b.
* Both portable downloads matched GitHub asset digests. Initial probe attempts had an Arke timeout, a GPU cache cleanup lock and an escaped launcher child. We closed the fixture process, added empty standard profile folders and tracked the exact new launcher child. See the pilot data. Redirected environment variables do not provide VM isolation.
* Explorer 10.0.22621.4745 warm Shell.Explore until its namespace reported one item took 3926.9398 ms during disk pressure. This uses a different endpoint and is excluded from the comparison. No other app was tested for copy, verification, full indexing or network loss.

### Observed window response

| Windows program | One file, ms | 100000 files, ms | RSS at 100000, bytes |
|---|---:|---:|---:|
| FolioTrail | 434.87 | 676.43 | 151011328 |
| Arke | 426.04 | 1456.79 | 167960576 |
| RustyFiles | 6257.00 | 1937.41 | 188923904 |

[One file](window-one.jsonl) · [100000 files](window-100k.jsonl) · [Pilot failures](pilot.jsonl). One file favored Arke in this sample, the large directory favored FolioTrail for window response. The different order of magnitude between RustyFiles runs deserves a retest. Some programs were still busy when sampled. The late CPU field labelled idle_cpu_one_core is a two-second sample five seconds after the window responded. It is not evidence that the program had reached steady state. Compiles and other test processes overlapped. No statistical conclusion or speed claim follows.

## Local ZIP validation

Commit fbef0e4 with SHA256 3D97FB2D70E836FDCBB3F72D09905E6454D2C047B516F1B61DF51FEFB4995AF9 for the locally packaged Windows ZIP. Extracted into a second Chinese path. [First run and restart](first-run.jsonl) 874.88 ms and 649.14 ms. Fresh settings and explicit two-pane tests both passed file rename and byte checks. No default association changed. The registry test used a random key outside Classes.

The CLI process test rejected a second same-length source changed from old to NEW with the original mtime restored. A deliberately unwritable journal previously allowed publication before returning an error. After reserving the journal first, the same test reported failure without creating the target. We terminated a 64 MiB merge process and reused 19922944 checked prefix bytes on retry. Offline find, per-file USN refresh, wrong-root refusal, changed-target detection and audit passed. No physical power interruption was attempted.

Final workspace gates passed with 65 tests, zero failures and two opt-in workloads run separately. Gallery generated six images. Checked navigation controls, address and status bars, dual panes, themes and transfer view. The gallery uses fixture data. Rust cross-checks for core-ops, core-index, core-watch, core-plugin and core-state targeted aarch64-apple-darwin and x86_64-unknown-linux-gnu. The Windows drag test bound an actual shell IDataObject and queried CF_HDROP for a Unicode file. A physical drop into a different program has not been measured.

## Reproduce on a disposable Windows account

Use a new output directory each run. The test probes close the launched programs. Do not have a previous instance running.

~~~powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p ui-gallery -- --out target/ui-snapshots/
cargo build --release --locked -p core-ops -p app-win -p shell-host-win -p elev-worker-win
$env:FT_TEST_REPORT="$PWD/disk-run.txt"
cargo test --release -p torture-suite --test disk -- --ignored
$env:FT_MILLION_REPORT="$PWD/million-run.txt"
cargo test --release -p torture-suite --test million -- --ignored
python benchmarks/windows_first_run.py target/release/app-win.exe
python tests/torture/gui_windows.py target/release/app-win.exe
python benchmarks/merge_recovery.py target/release/trail.exe
./benchmarks/explorer.ps1
$env:FT_PROBE_COUNT=100000
python benchmarks/window_probe.py $folio $arke $rusty
~~~

Set the last three variables to official executable paths or the identified FolioTrail build. Repeat with FT_PROBE_COUNT=1. Verify package digests before running.

## Remaining engineering limits

* P0. Windows and Mac Rust bridge reserve copy/move batches. Interrupted batches are inspection-only. No automatic replay, byte continuation for ordinary GUI transfers, complete WAL for every mutation, real power-loss test or end-to-end virtual stream drop. The external OLE route is copy-only with a 1.5 s worker deadline. System clipboard round trips and the real default association remain untested. The isolated registry test covers a Directory verb, not Win+E.
* P1. Refresh uses per-file NTFS USN where available and still walks directories. No volume-wide MFT engine. System bsdtar listing and head preview tested with generated 7z and ISO, no RAR sample, no extraction for these formats. No new SFTP/WebDAV, full SMB management, tab tear-off, full multimedia, locale parity or automatic signed installer. Update staging is explicit and side by side.
* P2. See [CLI usage](USAGE.md). Full rehash for verification, replay of verified prefixes into new storage, extra disk cost and retained staging. No complete graphical merge or offline catalog, unconditional rollback, physical-device independence guarantee or native macOS parity.
* P3. Results cover only the measured operations and hardware above. No cross-product claims of superiority.
