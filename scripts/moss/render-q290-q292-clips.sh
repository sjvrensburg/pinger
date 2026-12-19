#!/usr/bin/env bash
# Q290, Q292: talking-head clips for Moss's "in reach" line and the three
# no-progress nudges, then bake takes and clips into the game. All takes are
# under 6.5 s. Stop unused model services first (about 42 GB working memory).
# Usage: render-q290-q292-clips.sh [render|bake]   (default: both)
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
declare -A take=(
    [recorder_in_reach]=out/moss-q290/game/recorder_in_reach.wav
    [no_progress_high]=out/moss-q292/game/no_progress_high.wav
    [no_progress_low]=out/moss-q292/game/no_progress_low.wav
    [no_progress_away]=out/moss-q292/game/no_progress_away.wav
)
declare -A prompt=(
    [recorder_in_reach]="$B speaks steadily into the microphone, encouraging, a small nod, blinking."
    [no_progress_high]="$B speaks patiently into the microphone, glancing down at a chart, small head movements."
    [no_progress_low]="$B speaks patiently into the microphone, glancing up from a chart, small head movements."
    [no_progress_away]="$B speaks firmly into the microphone, shaking his head slightly, blinking."
)
for id in recorder_in_reach no_progress_high no_progress_low no_progress_away; do
    tag="q290-q292-$id"
    clip="out/moss-video-2026-12-18/$tag/${portrait_stem}_output.mp4"
    if [[ "$phase" != bake && ! -f "$clip" ]]; then
        frames=$(python3 - "${take[$id]}" <<'PY'
import math, sys, wave
with wave.open(sys.argv[1]) as w:
    seconds = w.getnframes() / w.getframerate()
assert seconds <= 6.5, "split long takes at sentence pauses before rendering"
print(min(161, 4 * math.ceil((math.ceil(seconds * 25) - 1) / 4) + 1))
PY
)
        scripts/moss/echomimic-run.sh "$tag" "$portrait" "${take[$id]}" "$frames" 256 43 "${prompt[$id]}"
    fi
    if [[ "$phase" != render ]]; then
        test -s "$clip"
        scripts/moss/bake.sh "$id" "${take[$id]}" "$clip"
    fi
done
