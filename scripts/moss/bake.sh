#!/usr/bin/env bash
# Bake one of Moss's voiced lines into the game (2026-12-18):
#   assets/audio/comms/<id>.wav         the voice take (copied as is)
#   assets/art/comms/clips/<id>.png     the talking-head clip as a frame sheet:
#                                       10 fps, greyscale, 160x120 frames, 10 to a row
# and write the take's length (ms) and the clip's frame count (frames) into the
# line's entry in assets/text/moss_lines.ron.
#
# Usage: scripts/moss/bake.sh ID TAKE.wav [CLIP.mp4]
# Without a clip the line is voiced over the still portrait (frames: 0).
# The takes come from scripts/moss/render-voice.py (local Qwen3-TTS), the clips
# from scripts/moss/echomimic-run.sh (local EchoMimicV3); see scripts/moss/README.md.
set -euo pipefail
cd "$(dirname "$0")/../.."
ID=$1 TAKE=$2 CLIP=${3:-}
mkdir -p assets/audio/comms assets/art/comms/clips
cp "$TAKE" "assets/audio/comms/$ID.wav"
MS=$(python3 -c "import wave,sys;w=wave.open(sys.argv[1]);print(round(1000*w.getnframes()/w.getframerate()))" "$TAKE")
FRAMES=0
if [ -n "$CLIP" ]; then
  T=$(mktemp -d)
  ffmpeg -loglevel error -i "$CLIP" -vf "fps=10,scale=160:120:flags=area,format=gray" "$T/f%04d.png"
  FRAMES=$(ls "$T" | wc -l)
  magick montage "$T"/f*.png -tile 10x -geometry 160x120+0+0 -background black -colorspace Gray \
    -define png:compression-level=9 "assets/art/comms/clips/$ID.png"
  rm -rf "$T"
fi
python3 - "$ID" "$MS" "$FRAMES" <<'EOF'
import re, sys
id_, ms, frames = sys.argv[1], sys.argv[2], sys.argv[3]
p = "assets/text/moss_lines.ron"
s = open(p).read()
i = s.index(f'id: "{id_}"')
# The entry ends at a line that holds only "),": a field may hold one too
# (mood: Some(Calm),).
j = re.compile(r"^\s*\),", re.M).search(s, i).start()
block = re.sub(r"ms: \d+", f"ms: {ms}", s[i:j])
block = re.sub(r"frames: \d+", f"frames: {frames}", block)
open(p, "w").write(s[:i] + block + s[j:])
EOF
echo "$ID: ${MS} ms, $FRAMES frames"
