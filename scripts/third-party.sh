#!/usr/bin/env bash
# packaging/THIRD-PARTY.txt: the licences of the Rust libraries inside the packages (Q341).
#   scripts/third-party.sh          write it again (after a change of dependencies; needs `cargo install cargo-about`)
#   scripts/third-party.sh --check  only see that it names every library the packages contain
set -euo pipefail
cd "$(dirname "$0")/.."
file=packaging/THIRD-PARTY.txt

if [[ "${1:-}" != "--check" ]]; then
  cargo about generate --locked --fail -m crates/pinger/Cargo.toml -c packaging/third-party/about.toml \
    --features webgpu,webgl2 packaging/third-party/about.hbs | sed -e 's/\r$//' -e 's/[[:space:]]*$//' > "$file.new"
  # Authors' e-mail addresses are of no use here.
  sed -E '/^  [A-Za-z0-9_-]+ [0-9]/s/ <[^>]*>//g' "$file.new" > "$file"
  rm "$file.new"
fi

packed() { # TARGET [FEATURES]: "name version" of every library in that build
  cargo tree --locked -p pinger -e normal --target "$1" --features "${2:-}" --prefix none -f '{p}' \
    | grep -v "($PWD" | sed -E 's/^([^ ]+) v([^ ]+).*/\1 \2/' | sort -u
}
missing=$(comm -23 \
  <({ packed x86_64-pc-windows-gnu; packed x86_64-unknown-linux-gnu
      packed wasm32-unknown-unknown webgpu; packed wasm32-unknown-unknown webgl2; } | sort -u) \
  <(sed -nE 's/^  ([A-Za-z0-9_-]+ [0-9][^ ]*).*/\1/p' "$file" | sort -u))
if [[ -n "$missing" ]]; then
  printf 'third-party: %s does not name these; run scripts/third-party.sh:\n%s\n' "$file" "$missing" >&2
  exit 1
fi
echo "third-party: $file names every library in the packages"
