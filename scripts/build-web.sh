#!/usr/bin/env bash
# Build the browser version into dist/web (Q329, docs/web.md): a folder of static files for any web
# server. It holds two programs; the page picks one.
#   scripts/build-web.sh            both builds
#   scripts/build-web.sh webgl2     only that one (the page then needs ?build=webgl2)
#   python3 -m http.server -d dist/web 8123     then open http://127.0.0.1:8123
# Needs: rustup target add wasm32-unknown-unknown
#        cargo install wasm-bindgen-cli --version <the wasm-bindgen version in Cargo.lock>
set -euo pipefail
cd "$(dirname "$0")/.."

builds=("$@")
[[ $# == 0 ]] && builds=(webgpu webgl2)
for build in "${builds[@]}"; do
  [[ $build == webgpu || $build == webgl2 ]] || { echo "build-web: no such build: $build" >&2; exit 2; }
done

want=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')
have=$(wasm-bindgen --version 2>/dev/null | cut -d' ' -f2 || true)
[[ "$want" == "$have" ]] || {
  echo "build-web: wasm-bindgen $want needed, found '${have:-none}': cargo install wasm-bindgen-cli --version $want" >&2
  exit 1
}
# Unquoted `grep -l` output: file names in assets/ have no spaces.
pointers=$(grep -rl -m1 '^version https://git-lfs.github.com/spec/' assets || true)
[[ -z "$pointers" ]] || { echo "build-web: git-lfs pointer files, run 'git lfs pull':" $pointers >&2; exit 1; }

target="${CARGO_TARGET_DIR:-target}"
out=dist/web
rm -rf "$out"
mkdir -p "$out"

# Side by side, each in its own target directory: they build the same crates with other features.
export RUSTFLAGS="-C target-feature=+simd128"
pids=()
for build in "${builds[@]}"; do
  CARGO_TARGET_DIR="$target/web-$build" cargo build --profile web \
    --target wasm32-unknown-unknown -p pinger --bin pinger --features "$build" &
  pids+=($!)
done
for pid in "${pids[@]}"; do wait "$pid"; done
for build in "${builds[@]}"; do
  wasm-bindgen --target web --no-typescript --remove-name-section --out-dir "$out/$build" \
    "$target/web-$build/wasm32-unknown-unknown/web/pinger.wasm"
done

# maps/ holds test fixtures only.
cp -r assets "$out/assets"
rm -rf "$out/assets/maps" "$out/assets/README.md"
scripts/copy-licences.sh "$out"
python3 - "$out" <<'PY'
# files.json: what the page fetches before the game starts, with sizes for the progress bar. The
# version in every address keeps a browser from mixing files of two releases.
import hashlib, json, pathlib, sys
out = pathlib.Path(sys.argv[1])
web = pathlib.Path("web")
first = [p for d in ("tuning", "text", "settings", "audio", "art") for p in sorted((out / "assets" / d).rglob("*"))
         if p.suffix in (".ron", ".wav", ".ogg", ".png", ".bin")]
programs = {p.parent.name: p for p in sorted(out.glob("*/pinger_bg.wasm"))}
digest = hashlib.sha256()
for p in [*first, *sorted(out.glob("web*/**/*.*")), *sorted(web.iterdir())]:
    digest.update(p.read_bytes())
version = digest.hexdigest()[:12]
files = [[p.relative_to(out).as_posix(), p.stat().st_size] for p in first]
sizes = {name: p.stat().st_size for name, p in programs.items()}
(out / "files.json").write_text(json.dumps({"files": files, "programs": sizes}))
for p in web.iterdir():
    (out / p.name).write_text(p.read_text().replace("@VERSION@", version))
print(f"dist/web, version {version}: {len(files)} files {sum(s for _, s in files) / 1e6:.1f} MB,",
      ", ".join(f"{n} {s / 1e6:.1f} MB" for n, s in sizes.items()))
PY
