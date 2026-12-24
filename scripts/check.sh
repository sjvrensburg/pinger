#!/usr/bin/env bash
# The gate every change must pass before commit. Agents: run this, not a subset.
#   scripts/check.sh          full check
#   scripts/check.sh --quick  skip the Bevy crate's tests (pure crates only)
set -euo pipefail
cd "$(dirname "$0")/.."

quick=0
[[ "${1:-}" == "--quick" ]] && quick=1

step() { printf '\n\033[1;32m==> %s\033[0m\n' "$*"; }

step "rustfmt"
cargo fmt --all -- --check

step "clippy (deny warnings)"
cargo clippy --workspace --all-targets -- -D warnings

step "clippy, dev feature (egui tooling)"
cargo clippy -p pinger --features dev --all-targets -- -D warnings

step "clippy, browser builds (Q329)"
for build in webgpu webgl2; do
  cargo clippy -p pinger --target wasm32-unknown-unknown --features "$build" -- -D warnings
done

if [[ $quick == 1 ]]; then
  step "tests (pure crates only)"
  cargo test --workspace --exclude pinger
else
  step "tests"
  cargo test --workspace
fi

step "licences of the libraries (Q341)"
scripts/third-party.sh --check

if command -v typos >/dev/null 2>&1; then
  step "typos"
  typos
else
  echo "(typos not installed; skipping spell check: cargo install typos-cli)"
fi

if [[ "${PINGER_GPU_TESTS:-0}" == "1" ]]; then
  step "GPU tests (PINGER_GPU_TESTS=1)"
  cargo test --workspace -- --ignored gpu_
fi

if [[ "${PINGER_AGENT_TESTS:-0}" == "1" ]]; then
  step "agent tests (PINGER_AGENT_TESTS=1)"
  cargo test --workspace --release -- --ignored agent_
fi

step "all checks passed"
