#!/usr/bin/env bash
# Q295, Q296: talking-head clips for Moss's bump remarks and the three
# whispered lines that ask for quiet, then bake takes and clips into the game.
# All takes are under 6.5 s. Stop unused model services first (about 42 GB
# working memory). Takes: scripts/moss/render-q295-q296.py.
# Usage: render-q295-q296-clips.sh [render|bake]   (default: both)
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
T=out/moss-q295/game
declare -A prompt=(
    [bump_calm_1]="$B speaks dryly into the microphone, one eyebrow raised, blinking."
    [bump_calm_2]="$B speaks wearily into the microphone, deadpan, a slight shake of the head."
    [bump_calm_3]="$B speaks dryly into the microphone, glancing down at a gauge, small head movements."
    [bump_calm_4]="$B speaks wearily into the microphone, a small sigh, blinking."
    [bump_tense_1]="$B snaps into the microphone, angry, brow furrowed, leaning forward."
    [bump_tense_2]="$B speaks sharply into the microphone, alarmed, leaning forward."
    [bump_tense_3]="$B speaks urgently into the microphone, tense, eyes on a gauge."
    [bump_dire_1]="$B curses into the microphone, wincing, eyes wide."
    [bump_dire_2]="$B shouts into the microphone, alarmed, eyes wide, leaning forward."
    [bump_dire_3]="$B shouts into the microphone, afraid, eyes wide, shaking his head."
    [listener_warning]="$B whispers urgently, leaning close to the microphone, eyes wide, very still."
    [strike]="$B whispers fiercely, leaning close to the microphone, tense, eyes wide."
    [latcher]="$B whispers urgently, leaning close to the microphone, glancing aside, tense."
)
ids="bump_calm_1 bump_calm_2 bump_calm_3 bump_calm_4 bump_tense_1 bump_tense_2 bump_tense_3 bump_dire_1 bump_dire_2 bump_dire_3 listener_warning strike latcher"
for id in ${MOSS_IDS:-$ids}; do
    tag="q295-$id"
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
