## Summary
Describe what this PR changes and why.

## Checklist
- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy ... --all-targets -- -D warnings` passes with zero warnings
- [ ] `cargo test` passes and new behavior/bugfixes include regression tests
- [ ] Zero `unsafe` added to `core-*` or `ui-tokens` crates
- [ ] Verified visually on macOS (`./app-mac/build-mac.sh`) and/or Windows (`ui-gallery`)
