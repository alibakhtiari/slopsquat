# Contributing to `slopsquat`

Contributions are welcome. Before opening a pull request, please run the local quality gates:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Guidelines
- Keep pure domain logic in `crates/slopsquat-core` and CLI argument wiring in `crates/slopsquat-cli`.
- Zero `unsafe`, `unwrap()`, or `expect()` in production code paths (`#[cfg(test)]` is exempt).
- All registry and extractor tests must run 100% offline using `wiremock` or local fixtures under `tests/fixtures/`.
- Add a focused regression test for every new rule, ecosystem parser, or false-positive fix.
