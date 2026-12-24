#!/usr/bin/env bash
# Q333: the talking-head clip for the Latcher line without the heater, then bake
# take and clip into the game. The take is under 6.5 s. About 42 GB of
# working memory. Takes: scripts/moss/render-q333.py.
# Usage: render-q333-clips.sh [render|bake]   (default: both)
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
T=out/moss-q333/game
declare -A prompt=(
    [latcher]="$B whispers urgently, leaning close to the microphone, glancing aside, tense."
)
ids="latcher"
for id in ${MOSS_IDS:-$ids}; do
    tag="q333-$id"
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
