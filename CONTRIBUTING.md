# Contributing to FolioTrail

Thank you for helping build a faster, crash-proof native file manager for macOS and Windows!

## Architecture Rules (Read First)

Before opening a PR, please skim [AGENTS.md](AGENTS.md), [DESIGN_SYSTEM.md](DESIGN_SYSTEM.md), and [PARITY_MATRIX.md](PARITY_MATRIX.md):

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
