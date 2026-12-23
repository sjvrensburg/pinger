#!/usr/bin/env bash
# 2026-12-19: Moss's new game lines (Q285, Q286, P6-03) and four silent idle loops (Q287), 256 px.
set -u
P=$(cd "$(dirname "$0")/../.." && pwd)/out
R=$P/moss-video-2026-12-18/how-made/run.sh   # writes under out/moss-video-2026-12-18/<TAG>
IMG=$P/moss-portrait-2026-12-18/moss-seed2.png
B="An older man with a headset"
declare -A PR=(
  [air_half]="$B is speaking into the microphone, steady, glancing at a gauge off screen, small head movements."
  [air_warning]="$B speaks firmly into the microphone, concerned, leaning toward the microphone."
  [air_critical]="$B speaks fast and urgently, tense, leaning toward the microphone."
  [no_progress]="$B speaks wearily into the microphone, tired, shaking his head slightly."
  [bump]="$B speaks sharply into the microphone, wincing, tense."
  [knock]="$B speaks urgently into the microphone, frowning, looking at a screen off to the side."
  [low_battery]="$B speaks firmly into the microphone, concerned, small head movements."
  [idle_1]="$B sits silently with his mouth closed, glances to the side at another screen, then back, blinking."
  [idle_2]="$B sits silently with his mouth closed, tired, rubs his eyes with one hand, then looks back."
  [idle_3]="$B sits silently with his mouth closed, lifts a mug and takes a sip, then lowers it."
  [idle_4]="$B sits silently with his mouth closed, adjusts the headset with one hand, settles, blinking."
)
for n in air_half air_warning air_critical no_progress bump knock low_battery idle_1 idle_2 idle_3 idle_4; do
  TAG=256-0219-$n
  OUT=$P/moss-video-2026-12-18/$TAG/moss-seed2_output.mp4
  [ -f "$OUT" ] && continue
  AUD=$(ls $P/moss-voice-2026-12-19/game/$n.wav $P/moss-video-2026-12-19/idle-audio/$n.wav 2>/dev/null | head -1)
  SEC=$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$AUD")
  FR=$(python3 -c "import math;f=math.ceil($SEC*25);k=math.ceil((f-1)/4);print(min(4*k+1,161))")
  "$R" "$TAG" "$IMG" "$AUD" "$FR" 256 43 "${PR[$n]}"
  echo "$(date +%T) done $n"
done
echo "$(date +%T) batch done"
