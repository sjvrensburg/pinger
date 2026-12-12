#!/usr/bin/env bash
# Sparse-clone Bevy's examples and shader assets at the exact version we use,
# into target/bevy-ref (gitignored). Read these before writing render code:
#   target/bevy-ref/examples/shader/compute_shader_game_of_life.rs  (compute + RenderGraph schedule)
#   target/bevy-ref/examples/shader/gpu_readback.rs                 (Readback component)
#   target/bevy-ref/examples/shader_advanced/fullscreen_material.rs (post-process pass)
set -euo pipefail
cd "$(dirname "$0")/.."
version="$(cargo metadata --format-version 1 --locked 2>/dev/null \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="bevy"))' \
  || echo 0.20.1)"
dest="target/bevy-ref"
if [[ -d "$dest/.git" ]] && [[ "$(git -C "$dest" describe --tags 2>/dev/null)" == "v$version" ]]; then
  echo "bevy-ref already at v$version: $dest"; exit 0
fi
rm -rf "$dest"
git clone --quiet --depth 1 --filter=blob:none --sparse --branch "v$version" \
  https://github.com/bevyengine/bevy.git "$dest"
git -C "$dest" sparse-checkout set examples assets/shaders release-content
echo "bevy v$version reference checked out at $dest"
