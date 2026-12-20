#!/usr/bin/env bash
# Q300, Q304: talking-head clips for the turn for the buoy, the two reworded
# air lines and the three whispered "something hit you" lines, then bake
# takes and clips into the game. All takes are under 6.5 s. About 42 GB of
# working memory. Takes: scripts/moss/render-q300-q304.py.
# Usage: render-q300-q304-clips.sh [render|bake]   (default: both)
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
T=out/moss-q300/game
declare -A prompt=(
    [air_warning]="$B speaks firmly into the microphone, concerned, glancing at a gauge off screen."
    [turn_back]="$B speaks urgently into the microphone, tense, leaning forward, eyes on a gauge."
    [air_critical]="$B speaks fast and urgently, tense, leaning toward the microphone, eyes wide."
    [struck_1]="$B whispers urgently, leaning close to the microphone, eyes wide, very still."
    [struck_2]="$B whispers fiercely, leaning close to the microphone, tense, brow furrowed."
    [struck_3]="$B whispers urgently, leaning close to the microphone, glancing aside, very still."
)
ids="air_warning turn_back air_critical struck_1 struck_2 struck_3"
for id in ${MOSS_IDS:-$ids}; do
    tag="q300-$id"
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
