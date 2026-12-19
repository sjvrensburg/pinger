#!/usr/bin/env bash
# Breath takes for the pilot (Q288), MOSS-SoundEffect v2 on :8119. 2026-12-19.
# Run from the output directory (takes land in the current directory).
G="python3 $HOME/Projects/halo-prep/scripts/audio-gen.py sfx"
N="music, speech, words, voice talking, reverb hall, wind outdoors"
for s in 11 12; do
  $G "close-up recording of one man breathing slowly and calmly through his nose, quiet steady breaths, inside a small cramped metal cabin, dry, intimate" -d 10 -o calm_s$s.wav --seed $s --negative "$N"
  $G "close-up recording of one man breathing heavily through his mouth, tired and anxious, deep breaths in and out, inside a small cramped metal cabin, dry, intimate" -d 10 -o heavy_s$s.wav --seed $s --negative "$N"
  $G "close-up recording of one man gasping for air, short laboured panicked breaths, struggling to breathe, wheezing, inside a small cramped metal cabin, dry, intimate" -d 10 -o laboured_s$s.wav --seed $s --negative "$N"
done
echo done
