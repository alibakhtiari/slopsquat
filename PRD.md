# PRD — `slopsquat`

## Product Overview
`slopsquat` is a fast, single-binary Rust CLI and GitHub Action that guards pull requests against two high-signal AI coding failure modes:
1. **Slopsquatted & Hallucinated Dependencies**: Extracts newly added imports and manifest packages from a PR diff and verifies them against live **npm**, **PyPI**, and **crates.io** registries (catching nonexistent packages, freshly registered typosquats, and suspicious metadata).
2. **Hollow / Tautological AI Tests**: Uses `tree-sitter` AST analysis on changed test files to flag assertionless tests, tautologies (`expect(true).toBe(true)`, `assert True`, `assert_eq!(1, 1)`), and tests that mock out the exact unit under test.

Both rule suites are independently toggleable and emit native **SARIF 2.1.0**, human-readable terminal tables, and GitHub Actions annotations.

## Problem Statement
AI coding assistants frequently invent plausible-sounding package names that attackers register on public registries ("slopsquatting") and generate passing-but-hollow test suites to satisfy coverage checks:
- Existing slopsquatting tools are fragmented across Python/Node runtimes, rarely support all three ecosystems (`npm`, `PyPI`, `crates.io`), and scan entire repositories—causing registry rate-limit errors and false positives on internal packages.
- Existing AI-slop test linters rely on brittle regexes that trigger high false-positive noise on valid smoke or type-level tests.

## Target Users
- Engineering teams reviewing AI-assisted PRs in TypeScript/JavaScript, Python, and Rust repositories.
- Security and DevEx engineers looking for a sub-second, zero-runtime-dependency GitHub Action emitting SARIF into GitHub Code Scanning.

## Core Capabilities (v0.1)

### 1. PR-Diff-Scoped Extraction
- Accepts a git diff range (`--diff origin/main...HEAD`), staged changes (`--staged`), or explicit file paths.
- Parses **manifests** (`package.json`, `pyproject.toml`, `requirements*.txt`, `Cargo.toml`) **and** newly added source **imports** (`*.ts`, `*.tsx`, `*.js`, `*.jsx`, `*.py`, `*.rs`) via `tree-sitter` so unlisted hallucinated imports are caught before install.

### 2. Multi-Registry Slopsquat Verification (`npm`, `PyPI`, `crates.io`)
- Concurrent, bounded-rate HTTP verification with on-disk response caching (`.slopsquat-cache.json` / XDG cache) and polite `User-Agent` headers.
- **Signals checked**:
  - `NONEXISTENT`: Package does not exist on the target registry (classic hallucination).
  - `FRESH_PACKAGE`: Published within configurable threshold (default `< 14 days`) with very low downloads/versions.
  - `TYPOSQUAT_RISK`: Small Damerau-Levenshtein edit distance to a bundled top-ecosystem package list combined with low age/downloads.
- **First-Class False-Positive Controls**:
  - Auto-ignores standard library modules (Python stdlib, Node builtins, Rust `std`/`core`/`alloc`), local relative imports, and workspace members (`workspaces` in `Cargo.toml`/`package.json`).
  - Supports private registry scopes and explicit allowlists in `slopsquat.toml`.

### 3. Modular Tree-Sitter Hollow-Test Guard
- Opt-in / independently configurable (`--only deps`, `--only tests`, or both by default).
- AST-accurate rules for **TypeScript/JS (Jest/Vitest)**, **Python (`pytest`/`unittest`)**, and **Rust (`#[test]`)**:
  - `ASSERTIONLESS_TEST`: Test function body contains zero assertion calls and no `#[should_panic]` / `pytest.raises` / `rejects.toThrow`.
  - `TAUTOLOGICAL_ASSERT`: Constant-to-constant assertions (`assert_eq!(1, 1)`, `expect(true).toBe(true)`, `assert True`, `assert x == x`).
  - `EMPTY_TEST_BODY`: Empty or comment-only test functions.
- Inline suppression comments (`// slopsquat-ignore: TAUTOLOGICAL_ASSERT`) and baseline file support (`--baseline`).

### 4. CI-Native Outputs & Exit Codes
- Formats: `--format terminal` (default), `--format sarif` (SARIF 2.1.0 for GitHub Code Scanning), `--format json`, `--format github` (workflow annotations).
- Deterministic exit codes: `0` (clean), `1` (findings at or above `--fail-on` severity), `2` (configuration/runtime error).
- Drop-in composite GitHub Action (`action.yml`) downloading the prebuilt static binary.

## Non-Goals (v0.1)
- Deep transitive lockfile vulnerability scanning (covered by `cargo-audit`, `npm audit`, Dependabot).
- Full static malware / sandbox execution of downloaded packages.
- LLM-in-the-loop PR code review.

## Workspace Architecture
```text
slopsquat/
├── Cargo.toml
├── action.yml                  # Drop-in GitHub Action
├── crates/
│   ├── slopsquat-core/         # Diff parser, tree-sitter extractors, registry clients, typosquat scorer, AST test rules, SARIF
│   └── slopsquat-cli/          # clap CLI entrypoint (`slopsquat`)
└── tests/
    └── fixtures/               # Sample diffs, manifests, and hollow-test fixtures across TS/Python/Rust
```

## Functional Delivery Plan
- **Diff & Manifest/Import Extractor**: Parse unified git diffs, workspace manifests, and `tree-sitter` imports across JS/TS, Python, and Rust while filtering stdlib/local/workspace references.
- **Registry Verification & Caching**: Implement bounded concurrent clients for `npm`, `PyPI`, and `crates.io` with disk caching, typosquat distance scoring, and `slopsquat.toml` allowlists.
- **Tree-Sitter Hollow-Test Suite**: Implement modular AST rules (`ASSERTIONLESS_TEST`, `TAUTOLOGICAL_ASSERT`, `EMPTY_TEST_BODY`) with inline ignore and baseline support.
- **SARIF, CLI & GitHub Action**: Ship SARIF 2.1.0 / GitHub annotation reporters, `action.yml`, prebuilt release binaries, and reproducible fixture tests.

## Acceptance Criteria
- Scanning a 50-file PR diff with warm cache completes in `< 500ms`.
- Zero false positives on standard library imports, workspace crates, and local relative paths across JS/TS, Python, and Rust test fixtures.
- SARIF 2.1.0 output validates cleanly against the SARIF schema and uploads to GitHub Code Scanning without errors.
- All unit and integration tests run 100% offline using mocked registry endpoints.
