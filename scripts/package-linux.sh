#!/usr/bin/env bash
# Build the Linux game as one file, an AppImage (Q338, docs/linux.md).
#
#   scripts/package-linux.sh [--out DIR]
#
# Needs podman (or docker) and mksquashfs. The game is compiled in a container
# with an old C library, so it also runs on systems older than this one; the
# container uses this machine's Rust toolchain and downloaded crates. Writes
# DIR/PINGER-x86_64.AppImage (default DIR: dist). Refuses to package git-lfs
# pointer files: run `git lfs pull` (or `git lfs checkout`) first.
set -euo pipefail
cd "$(dirname "$0")/.."

out="dist"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) out="${2:?--out needs a directory}"; shift 2 ;;
    -h|--help) sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "package-linux: unknown argument $1" >&2; exit 2 ;;
  esac
done

# The program in front of the file system in every AppImage: it mounts the rest and starts AppRun.
runtime_url="https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64"
runtime_sha="2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"

engine=$(command -v podman || command -v docker) || {
  echo "package-linux: podman or docker is needed" >&2; exit 1; }
command -v mksquashfs >/dev/null || {
  echo "package-linux: mksquashfs not found (Fedora: dnf install squashfs-tools)" >&2; exit 1; }

# Every LFS-tracked asset must be the real file, not a pointer.
pointers=$(grep -rl -m1 '^version https://git-lfs.github.com/spec/' assets || true)
if [[ -n "$pointers" ]]; then
  echo "package-linux: git-lfs pointers instead of files (run git lfs pull):" >&2
  echo "$pointers" >&2
  exit 1
fi

target_dir=$(realpath -m "${CARGO_TARGET_DIR:-target}")/appimage
mkdir -p "$target_dir" "$out"

runtime="$target_dir/runtime-x86_64"
if ! echo "$runtime_sha  $runtime" | sha256sum --check --status 2>/dev/null; then
  curl -fsSL -o "$runtime" "$runtime_url"
  echo "$runtime_sha  $runtime" | sha256sum --check --quiet
fi

# Compile: the sources read-only, no network, this user's own files outside.
cargo fetch --locked --target x86_64-unknown-linux-gnu
image="pinger-linux-build"
"$engine" build -q -t "$image" packaging/linux >/dev/null
as_me=(--user "$(id -u):$(id -g)")
[[ "$engine" == *podman ]] && as_me=(--userns=keep-id)
"$engine" run --rm --network=none --security-opt label=disable "${as_me[@]}" \
  -v "$PWD:/src:ro" -v "$target_dir:/build" \
  -v "${CARGO_HOME:-$HOME/.cargo}/registry:/cargo/registry" \
  -v "$(rustc --print sysroot):/rust:ro" \
  -e HOME=/tmp -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/build -e PATH=/rust/bin:/usr/bin:/bin \
  -e PINGER_GIT_SHA="$(git rev-parse --short HEAD)" \
  -w /src "$image" cargo build --release --locked --offline -p pinger --bin pinger

# The file system: the program with its assets beside it.
dir="$target_dir/AppDir"
rm -rf "$dir"
mkdir -p "$dir/usr/bin"
cp "$target_dir/release/pinger" "$dir/usr/bin/pinger"
strip "$dir/usr/bin/pinger"
cp -r assets "$dir/usr/bin/assets"
rm -rf "$dir/usr/bin/assets/maps" # test fixtures
cp packaging/linux/AppRun packaging/linux/pinger.desktop packaging/icon/pinger.png "$dir/"
ln -s pinger.png "$dir/.DirIcon"
scripts/copy-licences.sh "$dir"
cp packaging/linux/RUNTIME-LICENSES.txt "$dir/"

package="$out/PINGER-x86_64.AppImage"
squash="$target_dir/pinger.squashfs"
rm -f "$squash"
mksquashfs "$dir" "$squash" -root-owned -noappend -comp zstd -Xcompression-level 19 -quiet -no-progress
cat "$runtime" "$squash" > "$package"
chmod +x "$package"

newest=$(objdump -T "$dir/usr/bin/pinger" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -n 1)
echo "package-linux: $package ($(du -h "$package" | cut -f1)), needs $newest"
