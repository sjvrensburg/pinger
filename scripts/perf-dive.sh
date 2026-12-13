#!/usr/bin/env bash
# Measure whole dives (P6-07): the completionist flies one dive through the dive flow
# (title -> briefing -> dive -> debrief) in a headless-gpu game rendering at SIZE, paced at
# 60 updates per second so the GPU idles between frames as behind vsync, with --perf-log.
# Then the log is summarised (scripts/perf-summary.py, dive rows only). Release build.
#
#   scripts/perf-dive.sh [--sector test|generated] [--seed S] [--size WxH] [--out DIR]
#
# Defaults: generated sector, seed 1, 1920x1080 (the minimum spec's resolution), out/perf/<sector>.
# The windowed game logs the same columns with `pinger --perf-log FILE` (the window must be
# visible: a compositor that stops presenting a hidden window stops the game).
set -euo pipefail
cd "$(dirname "$0")/.."

sector="generated"
seed=1
size="1920x1080"
out=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --sector) sector="${2:?--sector needs test or generated}"; shift 2 ;;
    --seed) seed="${2:?--seed needs a number}"; shift 2 ;;
    --size) size="${2:?--size needs WxH}"; shift 2 ;;
    --out) out="${2:?--out needs a directory}"; shift 2 ;;
    -h|--help) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "perf-dive: unknown argument $1" >&2; exit 2 ;;
  esac
done
[[ -n "$out" ]] || out="out/perf/${sector}-s${seed}-${size}"

cargo build --release -p pinger --bin pinger
cargo build --release -p pinger_playtest --bin pinger-soak
target_dir="${CARGO_TARGET_DIR:-target}"
export BEVY_ASSET_ROOT="$PWD"

"$target_dir/release/pinger-soak" --dives 1 --sector "$sector" --seed "$seed" \
  --headless gpu --screen-size "$size" --pace-hz 60 --out "$out" --record || true
echo
scripts/perf-summary.py "$out/perf.csv" --state Dive --skip 3
