#!/usr/bin/env bash
# Watch a bot fly (P2-19): builds release, flies waypoint_pilot around the
# P2-04 test sector ring (A -> B -> chimney -> C -> D -> ramp -> A) over stdio,
# writes the replay to out/bot-seed<SEED>.pingrec, then opens the windowed
# replay viewer on it (keys: docs/controls.md, "Replay viewer").
#
#   scripts/watch-bot.sh [SEED]                  (default seed 16)
#   scripts/watch-bot.sh [SEED] --video OUT.mp4  render a video instead of a window
set -euo pipefail
cd "$(dirname "$0")/.."

seed=16
video=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --video) video="${2:?--video needs a file}"; shift 2 ;;
    -h|--help) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) seed="$1"; shift ;;
  esac
done

cargo build --release -p pinger --bin pinger
cargo build --release -p pinger_bots --example fly
target_dir="${CARGO_TARGET_DIR:-target}"
export BEVY_ASSET_ROOT="$PWD"

mkdir -p out
replay="out/bot-seed${seed}.pingrec"
echo "watch-bot: flying waypoint_pilot, seed $seed ..."
if ! "$target_dir/release/examples/fly" --game "$target_dir/release/pinger" \
    --briefing crates/pinger_bots/examples/test_sector_briefing.json \
    --seed "$seed" --replay "$replay" --verbose; then
  echo "watch-bot: the bot did not complete the route; showing what it did"
fi
[[ -f "$replay" ]] || { echo "watch-bot: no replay was written" >&2; exit 1; }

if [[ -n "$video" ]]; then
  scripts/replay-video.sh "$replay" "$video" 8
else
  echo "watch-bot: opening the replay viewer (on Wayland, env -u WAYLAND_DISPLAY keeps a hidden window running)"
  "$target_dir/release/pinger" --replay "$replay"
fi
