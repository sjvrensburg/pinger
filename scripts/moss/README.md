# Moss's voiced lines and talking-head clips (build-time tools)

The game plays baked files only (`assets/audio/comms/<id>.wav`, `assets/art/comms/clips/<id>.png`, listed in
`assets/text/moss_lines.ron`); nothing here runs at game time. All models run locally on the EVO-X3. See
`docs/design/cockpit-and-comms.md` ("Moss's voice") for the voice server's rules.

1. **Voice** (`render-voice.py`): Qwen3-TTS (`qwen3-clone`, voices `moss_*`) on the local `audiocpp-qwen3tts` server.
   One request per sentence, joined with chosen pauses, normalised to -20 LUFS; it writes `<group>/<name>.wav` and a
   `manifest.json` (each sentence's voice, text and pause) beside its output. Start the server first
   (`systemctl --user start audiocpp-qwen3tts`) and stop it after. Needs numpy + pyloudnorm.
2. **Clip** (`echomimic-run.sh`, `echomimic-batch.sh`): EchoMimicV3 flash-pro (8 steps) on the ROCm GPU, from the
   Moss portrait and the take. About 42 GB of RAM; stop resident model servers first. Clips longer than ~6.7 s run
   the GPU out of memory (one attention block wants 44 GiB), so the batch splits each take at its pauses into pieces
   of at most 6.5 s and joins the pieces. At 256 px a 5 s piece takes about 4-6 minutes. The paths in these copies
   point at the working directory of the first bake (`out/moss-video-2026-12-18/`, git-ignored).
3. **Bake** (`bake.sh ID TAKE.wav [CLIP.mp4]`): copies the take, turns the clip into the frame sheet (10 fps,
   greyscale, 160 x 120, 10 to a row) and writes the line's `ms` and `frames` into `moss_lines.ron`.

Licence rows: `assets/LICENSES.md` (generated locally; models Apache-2.0, wav2vec2 MIT; no NC audio).

P6-13 corrections: `render-polish.py` writes the six hazard-specific takes to
`out/moss-polish/` with a sentence manifest; `render-polish-clips.sh` renders and
bakes matching clips. Fixed-coordinate story/demo takes in the older script are
prototypes only. The game loads voices exclusively from `moss_lines.ron`; dynamic
navigation remains text calculated from the generated survey and the last fix.

Q290 and Q292 (the second dive): `render-q290.py` and `render-q292.py` write the "in reach" take and the three
no-progress nudges to `out/moss-q290/` and `out/moss-q292/`; `render-q290-q292-clips.sh` renders their clips and
bakes takes and clips (`render` or `bake` runs one half).

Q295 and Q296 (the lead's watch of the demo dive, 2026-12-20): `render-q295-q296.py` writes the ten bump remarks
(calm, tense, dire) and the three lines that ask for quiet (`listener_warning`, `strike`, `latcher`) to
`out/moss-q295/`; `render-q295-q296-clips.sh` renders their clips and bakes takes and clips (`MOSS_IDS="a b"` limits
it to some lines). **Standing rule (Q296): a line in which Moss asks the pilot to go quiet is whispered with
urgency** (`moss_whisper`), never spoken aloud. Its pauses are 0.5 s since Q327 (a quarter second before).

Q314 (2026-12-21): `render-q314.py` writes the line about the amber contours (`amber_lines`) to `out/moss-q314/`;
`render-q314-clips.sh` renders its clip and bakes both.

Q306 (2026-12-21): `render-q306.py` writes the reworded `low_battery` and the new `battery_critical` to
`out/moss-q306/`; `render-q306-clips.sh` renders their clips and bakes both.

Q300 and Q304 (the lead's third dive, 2026-12-20): `render-q300-q304.py` writes the turn for the buoy
(`turn_back`), the two reworded air lines (`air_warning`, `air_critical`) and the three whispered "something hit
you" lines (`struck_1`..`3`) to `out/moss-q300/`; `render-q300-q304-clips.sh` renders their clips and bakes takes
and clips.

Q319 (after vs-03): `render-q319.py` writes the Listener's warning with its new words ("go quiet, follow your last
leg, ping when you're clear") to `out/moss-q319/`; `render-q319-clips.sh` renders its clip and bakes take and clip.

Q321 and Q323 (2026-12-22): `render-q321.py` writes Moss's three story openers (`story_1`..`3`) and `render-q323.py`
his four teaching lines (`teach_*`) to `out/moss-q321/` and `out/moss-q323/`; `render-q321-clips.sh` and
`render-q323-clips.sh` render their clips and bake. The *Tern*'s last recorder is made by `scripts/story/render-tern-last.py`.

Q326 (one life, one bottle of air, 2026-12-23): `render-q326.py` writes the bottle's three lines, `exit_found`, the
two air alarms with no bottle left (`air_*_last`) and the reworded alarms to `out/moss-q326/`;
`render-q326-clips.sh` renders the ten clips and bakes takes and clips.

Q327 (he says less, 2026-12-23): the lead chose every line's words and the pauses. **Standing rule: 0.7 s between
sentences, 0.5 s in whispered and urgent lines**, measured from the end of the sound to the start of the next (at
-35 dB), and no line that repeats what the pilot was already told. `render-q327.py` writes 40 takes to
`out/moss-q327/game/`: it keeps the shipped takes' sentences where the words stay (it reads them from
`out/moss-q327/from/`, the files of the commit before) and records the others. `render-q327-clips.sh` cuts the clips
of six lines out of the shipped ones (`cut-clip.py`), renders the other 34 and bakes them all. Before the first
`bake` of a changed line, copy the shipped `<id>.wav` and `<id>.png` to `from/`: the script cannot get them back.

Q351 (the death scenes, 2027-01-01): `render-q351.py` writes his two last lines to `out/moss-q351/`, `air_lost` dulled and
fading; baked without clips (his picture breaks up, or the pilot no longer sees it).

Q333 (the heater is gone, 2026-12-24): `render-q333.py` keeps the first and last sentence of the shipped `latcher`
take and records "Thrusters and scrubber." between them, to `out/moss-q333/`; `render-q333-clips.sh` renders its clip
and bakes take and clip.
