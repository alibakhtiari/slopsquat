# slopsquat

A fast, single-binary Rust CLI and GitHub Action that catches **AI-hallucinated / slopsquatted dependencies** (`npm`, `PyPI`, `crates.io`) and **hollow AI-generated tests** directly on pull request diffs.

![slopsquat demo](demo.gif)

## Features
- **PR-Diff Scoped**: Inspects only newly added manifests and source imports in your diff—fast, low-noise, and friendly to registry rate limits.
- **Three Ecosystems**: Verifies packages against **npm**, **PyPI**, and **crates.io** (catching nonexistent packages, newly registered typosquats, and suspiciously fresh low-download packages).
- **Tree-Sitter Hollow-Test Guard**: Flags assertionless tests, tautologies (`expect(true).toBe(true)`, `assert True`, `assert_eq!(1, 1)`), and empty test bodies across TypeScript/JS, Python, and Rust.
- **Modular & Low-Noise**: Auto-ignores stdlibs, relative paths, and workspace crates; toggle `--only deps` or `--only tests` independently.
- **CI Native**: Emits terminal tables, JSON, GitHub Actions annotations, and **SARIF 2.1.0** for GitHub Code Scanning.

## Installation

```bash
# Cargo
cargo install slopsquat

# Homebrew (once published)
brew install slopsquat
```

## GitHub Action

```yaml
name: Slopsquat Guard
on: [pull_request]

jobs:
  slopsquat:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - uses: alibakhtiari/slopsquat@v0
        with:
          diff: origin/${{ github.base_ref }}...HEAD
          format: sarif
```

## Quickstart

```bash
# Check changes against main
slopsquat check --diff origin/main...HEAD

# Check staged changes before committing
slopsquat check --staged

# Dependency verification only
slopsquat check --staged --only deps

# Air-gapped / cache-only dependency check (zero outbound HTTP requests)
slopsquat check --staged --only deps --offline --cache .slopsquat-cache.json

# Emit SARIF 2.1.0 for GitHub Code Scanning
slopsquat check --diff origin/main...HEAD --format sarif > slopsquat.sarif

# Record existing findings to a baseline, then fail only on new ones
slopsquat check --staged --write-baseline .slopsquat-baseline.json
slopsquat check --diff origin/main...HEAD --baseline .slopsquat-baseline.json
```

## Configuration (`slopsquat.toml`)

```toml
[deps]
enabled = true
fresh_days_threshold = 14
allow_scopes = ["@my-company/*"]
allow_packages = ["internal-sdk"]

[tests]
enabled = true
rules = ["ASSERTIONLESS_TEST", "TAUTOLOGICAL_ASSERT", "EMPTY_TEST_BODY", "SELF_MOCKING_TEST"]
```

## Exit Codes

| Code | Meaning |
|---|---|
| `0` | No findings above threshold |
| `1` | One or more slopsquat or hollow-test findings |
| `2` | Invalid config or runtime error |

## License

Licensed under the [MIT License](LICENSE-MIT).
