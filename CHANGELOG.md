# Changelog

All notable changes to `slopsquat` are documented in this file.

## [Unreleased]
### Changed
- Replaced `anyhow`, `thiserror`, `chrono`, `futures`, `strsim`, `toml`, and `wiremock` with lightweight zero-dep utilities (RFC 3339 parser, O(n) Damerau-Levenshtein distance-1 check, `Semaphore` + `JoinSet` bounded concurrency, flat/multi-line TOML parser, and manual error types) and switched Tokio to `current_thread` runtime (`6.5 MB` → `6.3 MB` release binary).
- Upgraded `.github/workflows/ci.yml` to a 3-OS `--locked` test matrix (`ubuntu-latest`, `macos-latest`, `windows-latest`) and migrated retired `macos-13` runner to `macos-15-intel` in `release.yml`.

### Fixed
- Skipped local Cargo `{ path = ... }` / `{ git = ... }` and `package.json` `workspace:` / `file:` / `link:` / `git+` dependencies, added `crates/*` workspace glob expansion, handled leading `::` in Rust `use` paths, and expanded Node/Python stdlib ignore lists.
- Added package-name URL safety validation, atomic cache persistence (`tmp` + `rename`), monotonic cache TTL checks, and deterministic finding ordering.
- Fixed binary-file header bleed and quoted paths in `diff.rs`, cross-platform `tests`/`__tests__` path detection and trailing-message tautologies (`assert_eq!(a, a, "msg")`, `assert 1 == 1, "msg"`, `expect(true).toBeTruthy()`) in `rules.rs`, and GitHub Actions annotation escaping (`%`, `\r`, `\n`) in `report.rs`.

### Added
- Expanded unit test coverage (`10` → `19`) and added CLI E2E test suite (`crates/slopsquat-cli/tests/cli_e2e.rs`, 22 total workspace tests).

## [0.1.0] - 2027-01-01
### Added
- PR-diff (`--diff`, `--staged`) and explicit-file scanner for manifests (`package.json`, `pyproject.toml`, `requirements*.txt`, `Cargo.toml`) and `tree-sitter` imports across JS/TS, Python, and Rust.
- Concurrent `npm`, `PyPI`, and `crates.io` verification (`NONEXISTENT`, `FRESH_PACKAGE`, `TYPOSQUAT_RISK`) with on-disk JSON caching and `slopsquat.toml` allowlists.
- Modular AST hollow-test guard (`ASSERTIONLESS_TEST`, `TAUTOLOGICAL_ASSERT`, `EMPTY_TEST_BODY`) with inline `slopsquat-ignore` directives and `--baseline` / `--write-baseline` support.
- Terminal, JSON, GitHub Actions annotation, and SARIF 2.1.0 output formats with deterministic exit codes (`0`/`1`/`2`).
- Composite GitHub Action (`action.yml`) with SHA-256 verified release binary download, CI workflow, release matrix workflow, and Charm VHS demo GIF.
