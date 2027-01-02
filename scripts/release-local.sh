#!/usr/bin/env bash
set -euo pipefail

# Build, package, and optionally upload slopsquat release binaries locally from macOS
# without spending GitHub Actions minutes.
#
# Usage:
#   ./scripts/release-local.sh
#   ./scripts/release-local.sh --tag v0.1.2 --upload
#   ./scripts/release-local.sh --targets aarch64-apple-darwin,x86_64-pc-windows-msvc
#   ./scripts/release-local.sh --dry-run

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

export CARGO_HOME="${CARGO_HOME:-/Users/alib/Workspace/cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-/Users/alib/Workspace/rustup}"
export PATH="/opt/homebrew/bin:${CARGO_HOME}/bin:${PATH}"

DEFAULT_TARGETS="aarch64-apple-darwin,x86_64-apple-darwin,x86_64-pc-windows-msvc,x86_64-unknown-linux-gnu"
TARGETS="$DEFAULT_TARGETS"
TAG=""
UPLOAD=0
DRY_RUN=0
SKIP_CHECKS=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tag) TAG="$2"; shift 2 ;;
    --targets) TARGETS="$2"; shift 2 ;;
    --upload) UPLOAD=1; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    --skip-checks) SKIP_CHECKS=1; shift ;;
    -h|--help) sed -n '3,11p' "$0"; exit 0 ;;
    v*) TAG="$1"; shift ;;
    *) echo "Unknown argument: $1" >&2; exit 2 ;;
  esac
done

if [[ -z "$TAG" ]]; then
  VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)"
  TAG="v${VERSION}"
fi

DIST_DIR="${ROOT_DIR}/dist/${TAG}"
echo "==> slopsquat local release: tag=${TAG}"
echo "==> targets: ${TARGETS}"
echo "==> output:  ${DIST_DIR}"

if [[ "$DRY_RUN" -eq 1 ]]; then
  echo "[dry-run] would run checks, build targets, package archives + sha256 into ${DIST_DIR}, upload=${UPLOAD}"
  exit 0
fi

if [[ "$SKIP_CHECKS" -eq 0 ]]; then
  echo "==> Running local fmt, clippy, and tests..."
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo test --workspace --locked
fi

mkdir -p "$DIST_DIR"
BUILT_FILES=()

setup_win_tools() {
  local shim_dir="/tmp/rust-win-tools"
  local sysroot
  sysroot="$("${CARGO_HOME}/bin/rustc" --print sysroot)"
  mkdir -p "$shim_dir"
  if command -v zig >/dev/null 2>&1; then
    printf '#!/bin/sh\nexec %s ar "$@"\n' "$(command -v zig)" > "${shim_dir}/llvm-ar"
    chmod +x "${shim_dir}/llvm-ar"
  fi
  ln -sf "${sysroot}/lib/rustlib/aarch64-apple-darwin/bin/rust-lld" "${shim_dir}/lld-link"
  export PATH="${shim_dir}:${PATH}"
}

IFS=',' read -r -a TARGET_ARRAY <<< "$TARGETS"
for target in "${TARGET_ARRAY[@]}"; do
  if ! rustup target list --installed | grep -qx "$target"; then
    echo "error: rustup target '${target}' is not installed. Run: rustup target add ${target}" >&2
    exit 1
  fi

  echo "==> Building ${target}..."
  case "$target" in
    aarch64-apple-darwin|x86_64-apple-darwin)
      cargo build --release --locked -p slopsquat-cli --target "$target"
      bin_path="target/${target}/release/slopsquat"
      archive="${DIST_DIR}/slopsquat-${TAG}-${target}.tar.gz"
      tar -czf "$archive" -C "$(dirname "$bin_path")" "$(basename "$bin_path")"
      ;;
    x86_64-pc-windows-msvc)
      setup_win_tools
      cargo xwin build --release --locked -p slopsquat-cli --target "$target"
      bin_path="target/${target}/release/slopsquat.exe"
      archive="${DIST_DIR}/slopsquat-${TAG}-${target}.zip"
      (cd "$(dirname "$bin_path")" && zip -q -9 "$archive" "$(basename "$bin_path")")
      ;;
    x86_64-unknown-linux-gnu)
      cargo zigbuild --release --locked -p slopsquat-cli --target "$target"
      bin_path="target/${target}/release/slopsquat"
      archive="${DIST_DIR}/slopsquat-${TAG}-${target}.tar.gz"
      tar -czf "$archive" -C "$(dirname "$bin_path")" "$(basename "$bin_path")"
      ;;
    *)
      echo "error: unsupported target '${target}'" >&2
      exit 1
      ;;
  esac

  (cd "$DIST_DIR" && shasum -a 256 "$(basename "$archive")" > "$(basename "$archive").sha256")
  BUILT_FILES+=("$archive" "${archive}.sha256")
done

echo "==> Packaged artifacts:"
ls -lh "${BUILT_FILES[@]}"

if [[ "$UPLOAD" -eq 1 ]]; then
  if gh release view "$TAG" >/dev/null 2>&1; then
    gh release upload "$TAG" "${BUILT_FILES[@]}" --clobber
  else
    gh release create "$TAG" "${BUILT_FILES[@]}" --title "slopsquat ${TAG}" --generate-notes
  fi
fi
