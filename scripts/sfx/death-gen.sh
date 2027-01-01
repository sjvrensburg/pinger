#!/usr/bin/env bash
# Q351: the raw takes of the death scenes, from the local MOSS-SoundEffect server
# (Apache-2.0; `systemctl --user start audiocpp-sfx` first, stop it after).
# Usage: scripts/sfx/death-gen.sh OUTDIR. scripts/sfx/death-mix.py mixes them.
set -euo pipefail
OUT=$1
GEN=${AUDIO_GEN:-$HOME/Projects/halo-prep/scripts/audio-gen.py}
mkdir -p "$OUT"
take() { # name seconds seed prompt
  [ -s "$OUT/$1-$3.wav" ] || python3 "$GEN" sfx "$4" -d "$2" --seed "$3" -o "$OUT/$1-$3.wav"
}
INRUSH="High-pressure seawater bursting into a small steel compartment, roaring flood, heavy spray against metal walls, recorded from inside"
BUCKLE="A huge steel hull buckling and groaning under deep pressure, long metal groan, rivets popping, plates tearing"
BITE="Enormous jaws crushing a thick metal hull from outside, one massive impact, crunching and tearing steel, heard from inside the cabin"
BREATH="A man breathing very slowly and weakly in a closed cabin, close microphone, shallow exhausted breaths with long pauses"
for s in 1 2; do
  take inrush 9 $s "$INRUSH"
  take buckle 5 $s "$BUCKLE"
  take bite 4 $s "$BITE"
  take breath 10 $s "$BREATH"
done
take under 8 1 "Head under water, deep muffled rumble, slow bubbles rising, dark and quiet"
take tube 2 1 "An old CRT monitor switched off, soft electric thump and a thin whine dying away"
take down 7 1 "Large electrical machinery losing power, motor hum falling in pitch and slowing to a stop, then silence"
