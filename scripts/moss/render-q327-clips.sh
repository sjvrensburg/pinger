#!/usr/bin/env bash
# Q327: talking-head clips for Moss's shorter lines, then bake takes and clips into the game.
# A line that is now one sentence of a shipped take keeps that part of its clip (cut-clip.py);
# the others are rendered (4 to 5 minutes and about 42 GB of working memory each).
# Takes: scripts/moss/render-q327.py. MOSS_IDS="a b": only these.
# Usage: render-q327-clips.sh [render|bake]   (default: both)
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
calm="$B speaks calmly into the microphone, small head movements, blinking."
grave="$B speaks slowly and gravely into the microphone, weary, small head movements."
firm="$B speaks firmly into the microphone, concerned, small head movements."
urgent="$B speaks fast and urgently, tense, leaning toward the microphone, eyes wide."
relief="$B speaks with tired relief into the microphone, a hint of a smile, small head movements."
whisper="$B whispers urgently, leaning close to the microphone, eyes wide, very still."
T=out/moss-q327/game
declare -A prompt=(
    [story_1]="$B speaks quietly into the microphone, steady, a little sad, small head movements."
    [story_2]="$B speaks low and serious into the microphone, concerned, small head movements."
    [story_3]="$B speaks softly into the microphone, tired and grave, very still."
    [dive_start]="$calm" [teach_scope]="$calm" [amber_lines]="$calm"
    [teach_layer]="$B speaks calmly into the microphone, a little concerned, small head movements."
    [teach_scrubber]="$whisper" [listener_warning]="$whisper" [struck_1]="$whisper"
    [strike]="$B whispers fiercely, leaning close to the microphone, tense, eyes wide."
    [latcher]="$B whispers urgently, leaning close to the microphone, glancing aside, tense."
    [recorder_in_reach]="$B speaks steadily into the microphone, encouraging, a small nod, blinking."
    [recorder_aboard]="$B speaks briefly into the microphone, satisfied, a small nod."
    [exit_found]="$B speaks with relief into the microphone, a hint of a smile, eyebrows raised."
    [extract]="$relief" [bottle_aboard]="$relief" [link_back]="$relief"
    [air_half]="$B is speaking into the microphone, steady, glancing at a gauge off screen, small head movements."
    [air_warning]="$grave" [air_warning_last]="$grave" [air_critical_last]="$grave"
    [bottle_waiting]="$firm" [bottle_none]="$grave"
    [air_critical]="$urgent" [co2_critical]="$urgent"
    [co2_warning]="$firm" [low_battery]="$firm"
    [knock]="$B speaks urgently into the microphone, frowning, looking at a screen off to the side."
    [no_progress]="$B speaks wearily into the microphone, tired, shaking his head slightly."
    [no_progress_high]="$B speaks patiently into the microphone, glancing down at a chart, small head movements."
    [no_progress_low]="$B speaks patiently into the microphone, glancing up from a chart, small head movements."
    [no_progress_away]="$B speaks firmly into the microphone, shaking his head slightly, blinking."
    [bump_calm_4]="$B speaks wearily into the microphone, a small sigh, blinking."
)
cut=" struck_2 struck_3 battery_critical bottle_called bump_calm_3 bump_tense_3 "
ids="$cut ${!prompt[*]}"
for id in ${MOSS_IDS:-$ids}; do
    tag="q327-$id"
    dir="out/moss-video-2026-12-18/$tag"
    clip="$dir/${portrait_stem}_output.mp4"
    if [[ "$cut" == *" $id "* ]]; then
        clip="$dir/cut.mkv"
        mkdir -p "$dir"
        [[ "$phase" == bake ]] || "$HOME/venvs/echomimic/bin/python" scripts/moss/cut-clip.py "$id" "$clip"
    elif [[ "$phase" != bake && ! -f "$clip" ]]; then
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
