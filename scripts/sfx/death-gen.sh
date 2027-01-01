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
# The lead on the first takes (2027-01-01): the breath more desperate, the water bursting in.
GASP="A man suffocating, desperately gasping for air, loud frantic ragged inhales, choking and wheezing, panicked, close microphone"
CHOKE="A man choking and fighting for breath, strained throat, sharp desperate gasps, whimpering between them, close microphone"
LASTS="A dying man's last breaths, weak rattling gasps far apart, a final long exhale, close microphone"
BURST="A submarine hull bursting open, explosive jet of high-pressure water blasting into the cabin, violent roaring torrent, crashing white water"
# The lead on the second takes: overacted. So no voice in them, and nobody performing.
HUNGER="Close microphone recording of a person running out of air, quick shallow breaths through an open mouth, tight throat, breath only, no voice, no moaning, realistic, dry small room"
STRAIN="Field recording, slow strained inhale through a nearly closed airway, thin whistling wheeze, a short exhale, again and again, breath only, no voice, realistic"
FADING="Close microphone, a person losing consciousness, weak shallow breaths getting further apart, soft air sounds only, no voice, realistic, quiet"
for s in 1 2 3; do
  take hunger 10 $s "$HUNGER"
  take strain 10 $s "$STRAIN"
  take fading 10 $s "$FADING"
done
for s in 1 2 3; do
  take gasp 8 $s "$GASP"
  take choke 8 $s "$CHOKE"
  take lasts 8 $s "$LASTS"
  take burst 8 $s "$BURST"
done
for s in 1 2; do
  take inrush 9 $s "$INRUSH"
  take buckle 5 $s "$BUCKLE"
  take bite 4 $s "$BITE"
  take breath 10 $s "$BREATH"
done
take under 8 1 "Head under water, deep muffled rumble, slow bubbles rising, dark and quiet"
take tube 2 1 "An old CRT monitor switched off, soft electric thump and a thin whine dying away"
take down 7 1 "Large electrical machinery losing power, motor hum falling in pitch and slowing to a stop, then silence"
