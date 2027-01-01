# AGENTS.md — `slopsquat` Engineering & Agent Guide

## Mission & Scope Discipline
`slopsquat` is a fast, single-binary Rust CLI and GitHub Action that checks PR diffs for AI-hallucinated/slopsquatted dependencies (`npm`, `PyPI`, `crates.io`) and hollow/tautological AI tests using `tree-sitter` AST analysis.

**Hard Scope Gate:** Keep checks deterministic, fast, and PR-diff-scoped. Do NOT add LLM-judge API calls, full-repo transitive CVE databases, or dynamic package execution.

## Workspace Layout
```text
slopsquat/
├── AGENTS.md
├── PRD.md
├── README.md
├── Cargo.toml
├── action.yml
├── crates/
│   ├── slopsquat-core/         # Git diff parser, tree-sitter extractors, registry clients, test rules, SARIF emitter
│   └── slopsquat-cli/          # clap CLI entrypoint (`slopsquat`)
└── tests/
    └── fixtures/               # Offline TS, Python, and Rust fixtures
```

## Architecture & Module Boundaries
- **`slopsquat-core`** owns git diff parsing, `tree-sitter` import/test extraction, registry HTTP clients, typosquat scoring, cache persistence, `slopsquat.toml` config, and output formatters (JSON/SARIF/GitHub annotations).
- **`slopsquat-cli`** is a thin `clap` shell handling arguments, terminal rendering, and exit-code mapping.

## Critical Invariants
1. **Low False-Positive Discipline:**
   - Never flag standard library modules (Node builtins, Python stdlib, Rust `std`/`core`/`alloc`), relative imports, or local Cargo/npm workspace members as missing packages.
   - Keep dependency checks (`deps`) and test quality checks (`tests`) independently toggleable via CLI flags and `slopsquat.toml`.
2. **Polite & Resilient Registry Access:**
   - Enforce bounded concurrency (e.g., max 8 in-flight requests), per-request timeouts, retry-with-backoff on HTTP `429`/`5xx`, and a clear `User-Agent` header (required by `crates.io` crawler policy).
   - Cache positive/negative lookups locally with configurable TTL so repeated CI/local runs avoid rate limits.
   - Never fail a build with a false `NONEXISTENT` finding if a registry request timed out or returned `5xx`; report a network warning/error distinctly.
3. **AST Accuracy Over Regex:**
   - All import extraction and hollow-test detection must use `tree-sitter` queries—never fragile regexes on source code.
4. **Error Handling & Code Hygiene:**
   - Use `thiserror` in `slopsquat-core` and `anyhow` in `slopsquat-cli`.
   - Zero `unwrap()` or `expect()` outside `#[cfg(test)]`.
   - Deterministic exit codes: `0` clean, `1` policy finding, `2` operational/config error.
   - All tests must run 100% offline using `wiremock` for registry responses.
   - Keep naming domain-specific and clean—avoid generic labels like `stage`, `phase`, or `wave` in modules, files, or headings.

## Build, Lint & Test Commands
```bash
# Format & lint
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

# Run all tests (offline)
cargo test --workspace

# Build release binary
cargo build --release -p slopsquat-cli
ls -lh target/release/slopsquat
```

## Verification Checklist Before Completing Work
- [ ] `cargo fmt --all -- --check` passes cleanly.
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes with zero warnings.
- [ ] `cargo test --workspace` passes all offline unit, AST, registry-mock, and SARIF snapshot tests.
- [ ] Exit codes (`0`, `1`, `2`) are verified by integration tests.
- [ ] Registry HTTP errors (`429`/`5xx`/timeout) never produce false `NONEXISTENT` findings.
