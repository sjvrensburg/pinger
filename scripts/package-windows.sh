#!/usr/bin/env bash
# Cross-build the Windows game and zip it with its assets (P6-07, docs/windows.md).
#
#   scripts/package-windows.sh [--out DIR]
#
# Needs mingw64-gcc (Fedora: dnf install mingw64-gcc) and the rustup target
# x86_64-pc-windows-gnu (listed in rust-toolchain.toml). Writes
# DIR/pinger-windows-x86_64/ (pinger.exe + assets/ + README.txt) and
# DIR/pinger-windows-x86_64.zip (default DIR: dist). Refuses to package git-lfs
# pointer files: run `git lfs pull` (or `git lfs checkout`) first.
set -euo pipefail
cd "$(dirname "$0")/.."

out="dist"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) out="${2:?--out needs a directory}"; shift 2 ;;
    -h|--help) sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "package-windows: unknown argument $1" >&2; exit 2 ;;
  esac
done

target=x86_64-pc-windows-gnu
command -v x86_64-w64-mingw32-gcc >/dev/null || {
  echo "package-windows: x86_64-w64-mingw32-gcc not found (Fedora: dnf install mingw64-gcc)" >&2
  exit 1
}
rustup target list --installed | grep -qx "$target" || rustup target add "$target"

# Every LFS-tracked asset must be the real file, not a pointer.
pointers=$(grep -rl --include='*' -m1 '^version https://git-lfs.github.com/spec/' assets || true)
if [[ -n "$pointers" ]]; then
  echo "package-windows: git-lfs pointers instead of files (run git lfs pull):" >&2
  echo "$pointers" >&2
  exit 1
fi

PINGER_GIT_SHA=$(git rev-parse --short HEAD) cargo build --release --target "$target" -p pinger --bin pinger
target_dir="${CARGO_TARGET_DIR:-target}"
exe="$target_dir/$target/release/pinger.exe"

name="pinger-windows-x86_64"
stage="$out/$name"
rm -rf "$stage" "$out/$name.zip"
mkdir -p "$stage"
cp "$exe" "$stage/pinger.exe"
x86_64-w64-mingw32-strip "$stage/pinger.exe"
# The game reads assets/ next to the executable. maps/ holds test fixtures only.
cp -r assets "$stage/assets"
rm -rf "$stage/assets/maps"
scripts/copy-licences.sh "$stage"
cp packaging/windows/RUNTIME-LICENSES.txt "$stage/licences/WINDOWS-RUNTIME.txt"
version=$(cargo metadata --no-deps --format-version 1 \
  | sed -n 's/.*"name":"pinger","version":"\([^"]*\)".*/\1/p' | head -n 1)
commit=$(git rev-parse --short HEAD)
cat > "$stage/README.txt" <<TXT
PINGER ${version} (${commit}), Windows x86_64 build

Run pinger.exe (F11: full screen). Keep the assets folder next to it: the game reads its shaders,
tunables, text, sounds and font from there. Headphones recommended.

Requirements: Windows 10 or 11, 64-bit; a GPU with Vulkan or Direct3D 12
(wgpu picks one); an audio output device (without one the game runs silent).

Settings are saved in %APPDATA%\\pinger (see the in-game settings menu).
Command-line options: pinger.exe --help

Free to play, copy, change, share and sell: see LICENSE.txt.
TXT
(cd "$out" && rm -f "$name.zip" && zip -qr "$name.zip" "$name")
echo "package-windows: $out/$name.zip ($(du -h "$out/$name.zip" | cut -f1))"
