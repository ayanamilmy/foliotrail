# Contributing to FolioTrail

You can help without building the desktop app. 中文或英文均可。

1. Try the [live interactive demo](https://ayanamilmy.github.io/foliotrail/) or the [offline sample](docs/demo/README.md). Copy `old/report-0991.txt` into `backup` as `found.txt`. Reselect both folders and compare. Expect 381 relocated and 9 missing.
2. For Windows testing, pick one [roadmap case](ROADMAP.md). Search [existing reports](https://github.com/ayanamilmy/foliotrail/issues) before adding a [compatibility result](https://github.com/ayanamilmy/foliotrail/issues/new?template=field_test.md). Use synthetic data. [Report vulnerabilities privately](SECURITY.md).
3. For code changes, branch from `v2-rust`, include a minimal regression test and describe the platforms actually tested in your PR. Separate UI, filesystem and platform changes when possible.

### Check the comparison without a GUI

From the repository root with stable Rust, Python 3 and Node 20 or newer, run the following on macOS or Linux. On Windows, use python and target/debug/trail.exe.

```sh
cargo build --locked -p core-ops --bin trail
python3 tests/torture/folder_demo.py --test target/debug/trail
node tests/torture/folder_demo.mjs
python3 tests/torture/folder_demo.py --check-pack docs/demo/FolioTrail-Demo.zip
```

## Architecture Rules (Read First)

Before opening a PR, please skim [docs/dev/DESIGN_SYSTEM.md](docs/dev/DESIGN_SYSTEM.md), [docs/dev/PARITY_MATRIX.md](docs/dev/PARITY_MATRIX.md), and the [engineering guide](docs/dev/AGENTS.md):

1. **Zero `unsafe` in Core**: All `core-*` and `ui-tokens` crates enforce `#![forbid(unsafe_code)]`.
2. **Zero Panics on User/FS Data**: Workspace clippy denies `.unwrap()`, `.expect()`, `panic!()`, `dbg!`, and `println!`.
3. **Pure State Machine**: `core-model`, `core-state`, and `ui-tokens` have zero OS/IO dependencies so every interaction bug can be reproduced as a fast deterministic unit test.
4. **No UI-Thread I/O**: All filesystem, Git, archive, thumbnail, and search operations run asynchronously off the main thread with cooperative cancellation.

## Local Verification

### macOS
```bash
cargo fmt --all -- --check
cargo clippy -p core-model -p core-state -p ui-tokens -p core-vfs -p core-ops -p core-watch -p core-index -p core-media -p core-plugin -p ffi-mac --all-targets -- -D warnings
cargo test -p core-model -p core-state -p ui-tokens -p core-vfs -p core-ops -p core-watch -p core-index -p core-media -p core-plugin -p ffi-mac
./app-mac/build-mac.sh
```

### Windows
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p ui-gallery -- --out target/ui-snapshots
```
