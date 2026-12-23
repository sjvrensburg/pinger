#!/usr/bin/env bash
# Q326: talking-head clips for the bottle's lines, the exit's and the reworded alarms, then
# bake takes and clips into the game. Every take is under 6.5 s. About 42 GB of
# working memory. Takes: scripts/moss/render-q326.py.
# Usage: render-q326-clips.sh [render|bake]   (default: both)
set -euo pipefail
cd "$(dirname "$0")/../.."
phase=${1:-both}
portrait=${MOSS_PORTRAIT:-out/moss-portrait-2026-12-18/moss-seed2.png}
# A fresh checkout can use the shipped portrait when the original render
# is not available. Set MOSS_PORTRAIT to reproduce a particular source take.
if [[ ! -f "$portrait" ]]; then
    portrait=assets/art/comms/moss.png
fi
portrait_name=$(basename "$portrait")
portrait_stem=${portrait_name%.*}
B="An older man with a headset"
T=out/moss-q326/game
declare -A prompt=(
    [air_warning]="$B speaks slowly and gravely into the microphone, weary, small head movements."
    [air_critical]="$B speaks fast and urgently, tense, leaning toward the microphone, eyes wide."
    [bottle_waiting]="$B speaks calmly but gravely into the microphone, weary, small head movements."
    [exit_found]="$B speaks with relief into the microphone, a hint of a smile, eyebrows raised."
    [bottle_called]="$B speaks firmly and urgently into the microphone, tense, small head movements."
    [bottle_aboard]="$B speaks with tired relief into the microphone, exhales, small head movements."
    [air_warning_last]="$B speaks slowly and gravely into the microphone, weary, very still."
    [air_critical_last]="$B speaks fast and urgently, tense, leaning toward the microphone, eyes wide."
    [co2_critical]="$B speaks fast and urgently, tense, leaning toward the microphone, eyes wide."
    [battery_critical]="$B speaks fast and urgently, tense, leaning toward the microphone, eyes wide."
)
ids="bottle_called bottle_waiting bottle_aboard exit_found air_warning air_critical air_warning_last air_critical_last co2_critical battery_critical"
for id in ${MOSS_IDS:-$ids}; do
    tag="q326-$id"
    clip="out/moss-video-2026-12-18/$tag/${portrait_stem}_output.mp4"
    if [[ "$phase" != bake && ! -f "$clip" ]]; then
        frames=$(python3 - "$T/$id.wav" <<'PY'
import math, sys, wave
with wave.open(sys.argv[1]) as w:
    seconds = w.getnframes() / w.getframerate()
assert seconds <= 6.5, "split long takes at sentence pauses before rendering"
print(min(161, 4 * math.ceil((math.ceil(seconds * 25) - 1) / 4) + 1))
PY
)
        scripts/moss/echomimic-run.sh "$tag" "$portrait" "$T/$id.wav" "$frames" 256 43 "${prompt[$id]}"
    fi
    if [[ "$phase" != render ]]; then
        test -s "$clip"
        scripts/moss/bake.sh "$id" "$T/$id.wav" "$clip"
    fi
done
