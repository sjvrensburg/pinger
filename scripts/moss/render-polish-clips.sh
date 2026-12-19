#!/usr/bin/env bash
# P6-13: synced clips for the re-recorded lines; all takes are under 6.5 s.
# Stop unused model services before running (about 42 GB working memory).
set -euo pipefail
cd "$(dirname "$0")/../.."
portrait=${MOSS_PORTRAIT:-out/moss-portrait-2026-12-18/moss-seed2.png}
# A fresh checkout can use the shipped portrait when the original render
# is not available. Set MOSS_PORTRAIT to reproduce a particular source take.
if [[ ! -f "$portrait" ]]; then
    portrait=assets/art/comms/moss.png
fi
portrait_name=$(basename "$portrait")
portrait_stem=${portrait_name%.*}
for id in dive_start latcher air_critical co2_warning co2_critical no_progress; do
    take="out/moss-polish/game/$id.wav"
    tag="polish-$id"
    clip="out/moss-video-2026-12-18/$tag/${portrait_stem}_output.mp4"
    frames=$(python3 - "$take" <<'PY'
import math, sys, wave
with wave.open(sys.argv[1]) as w:
    seconds = w.getnframes() / w.getframerate()
assert seconds <= 6.5, "split long takes at sentence pauses before rendering"
print(min(161, 4 * math.ceil((math.ceil(seconds * 25) - 1) / 4) + 1))
PY
)
    if [[ ! -f "$clip" ]]; then
        scripts/moss/echomimic-run.sh "$tag" "$portrait" "$take" "$frames" 256 43
    fi
    test -s "$clip"
    scripts/moss/bake.sh "$id" "$take" "$clip"
done
