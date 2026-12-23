#!/usr/bin/env bash
# NOT RUN YET (needs the user's go): the story clips, each line split at its sentence pauses into
# pieces of at most 6.5 s (<= 161 frames; 169 frames fit, 213+ ran the GPU out of memory: one
# attention block wants 44 GiB), each piece rendered from the same portrait, then joined.
# Usage: batch-chunked.sh [SIZE]   (resumable: finished pieces and lines are skipped)
set -u
P=$(cd "$(dirname "$0")/../.." && pwd)/out
O=$P/moss-video-2026-12-18
SIZE=${1:-384}
IMG=$P/moss-portrait-2026-12-18/moss-seed2.png
ORDER="d0-1-open g-warning g-strike g-recorder g-link-back g-latcher g-extract d10-mimic d6-hanne d4-strike d12-true d0-2-tick d0-3-layer d0-4-tern d3-chart d5-mimic-wall d12-home d0-5-call d10-mimic-enticing 3-warning-whisper"
# prompts as in batch.sh
eval "$(sed -n '/^BASE=/,/^)/p' "$O/how-made/batch.sh")"
PR[3-warning-whisper]="$BASE whispers close to the microphone, tense, eyes moving, very still."
PR[g-warning]="$BASE whispers close to the microphone, tense, eyes moving, very still."
PR[g-strike]="$BASE speaks fast and urgently, tense, leaning toward the microphone."
PR[g-recorder]="$BASE is speaking into the microphone, steady, a small approving nod."
PR[g-link-back]="$BASE speaks with relief into the microphone, exhales, small head movements."
PR[g-latcher]="$BASE speaks fast and urgently, tense, leaning toward the microphone."
PR[g-extract]="$BASE speaks with relief, a small tired smile, small head movements."
for n in $ORDER; do
  FINAL=$O/$SIZE-$n/joined.mp4
  [ -f "$FINAL" ] && continue
  AUD=$(ls $P/moss-voice-2026-12-18-qwen/{game,story,compare}/$n.wav 2>/dev/null | head -1)
  D=$O/$SIZE-$n/pieces; mkdir -p "$D"
  # cut points: the middle of silences >= 0.25 s, greedily so each piece is <= 6.5 s
  python3 - "$AUD" "$D" <<'EOF'
import sys, wave, numpy as np, subprocess
aud, d = sys.argv[1], sys.argv[2]
w = wave.open(aud); sr = w.getframerate(); x = np.frombuffer(w.readframes(w.getnframes()), np.int16) / 32768
hop = sr // 100; e = np.array([np.abs(x[i:i+hop]).max() for i in range(0, len(x), hop)])
quiet = e < 0.01; gaps = []; i = 0
while i < len(quiet):
    if quiet[i]:
        j = i
        while j < len(quiet) and quiet[j]: j += 1
        if (j - i) >= 25: gaps.append((i + j) / 2 / 100)
        i = j
    else: i += 1
dur = len(x) / sr; cuts = [0.0]
while dur - cuts[-1] > 6.5:
    ok = [g for g in gaps if cuts[-1] + 1.0 < g <= cuts[-1] + 6.5]
    later = [g for g in gaps if g > cuts[-1] + 1.0]
    if ok: cuts.append(max(ok))
    elif later: cuts.append(later[0])   # no pause in reach: piece runs long and its video is capped
    else: break
cuts.append(dur)
for k in range(len(cuts) - 1):
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", aud, "-ss", f"{cuts[k]:.3f}", "-to", f"{cuts[k+1]:.3f}",
                    f"{d}/p{k}.wav"], check=True)
print(" ".join(f"{c:.2f}" for c in cuts))
EOF
  : > "$D/list.txt"
  for a in "$D"/p*.wav; do
    k=$(basename "$a" .wav)
    SEC=$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$a")
    FR=$(python3 -c "import math;f=math.ceil($SEC*25);k=math.ceil((f-1)/4);print(min(4*k+1,161))")
    TAG=$SIZE-$n/pieces/$k
    [ -f "$O/$TAG/moss-seed2_output.mp4" ] || "$O/how-made/run.sh" "$TAG" "$IMG" "$a" "$FR" "$SIZE" 43 "${PR[$n]}"
    echo "file '$O/$TAG/moss-seed2_output.mp4'" >> "$D/list.txt"
  done
  ffmpeg -loglevel error -y -f concat -safe 0 -i "$D/list.txt" -c:v libx264 -crf 18 -c:a aac "$FINAL" && echo "$(date +%T) joined $n"
done
echo "$(date +%T) chunked batch done"
