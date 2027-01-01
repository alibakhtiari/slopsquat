# Changelog

All notable changes to `slopsquat` are documented in this file.

## [0.1.0] - 2027-01-01
### Added
- PR-diff (`--diff`, `--staged`) and explicit-file scanner for manifests (`package.json`, `pyproject.toml`, `requirements*.txt`, `Cargo.toml`) and `tree-sitter` imports across JS/TS, Python, and Rust.
- Concurrent `npm`, `PyPI`, and `crates.io` verification (`NONEXISTENT`, `FRESH_PACKAGE`, `TYPOSQUAT_RISK`) with on-disk JSON caching and `slopsquat.toml` allowlists.
- Modular AST hollow-test guard (`ASSERTIONLESS_TEST`, `TAUTOLOGICAL_ASSERT`, `EMPTY_TEST_BODY`) with inline `slopsquat-ignore` directives and `--baseline` / `--write-baseline` support.
- Terminal, JSON, GitHub Actions annotation, and SARIF 2.1.0 output formats with deterministic exit codes (`0`/`1`/`2`).
- Composite GitHub Action (`action.yml`) with SHA-256 verified release binary download, CI workflow, release matrix workflow, and Charm VHS demo GIF.
