# P5-03 blindfold bearing test (protocol)

**Acceptance (P5-03):** a tester identifies the bearing of a looping contact within **±30°** in
**at least 80 %** of trials. This needs a human with headphones; the game gives a dev aid that plays
the contact, takes the answers and scores them.

## Setup
- **Headphones**, not speakers (the HRTF is binaural). Put them on the right way round (L/R).
- A quiet room. Set the system volume low first: the contact plays at the level of a 100 dB cue
  (−15 dB on the hydrophone bus with the default `cue_audio.ron`), about −21 dBFS at its peaks.
- Run, from the repository root:

  ```bash
  cargo run -- --audio-bearing-test --seed 1
  ```

  The title screen comes up and nothing else happens: **do not press Enter** (that starts a dive;
  the test pauses outside the title screen). Different `--seed` values give different bearing
  sequences; the same seed repeats a session.
- Watch the terminal (or have a second person watch it): each trial and its result is logged as
  `bearing test: …`.

## Procedure
1. Put the blindfold on (or close your eyes and keep them closed). Click into the game window so
   it has keyboard focus (on Wayland an unfocused window ticks slowly; see `CLAUDE.md`).
2. After 1.5 s of silence a contact (a wet, irregular scrape: the Latcher placeholder) starts
   looping from a hidden bearing, drawn uniformly all around you.
3. Turn with **← / →** (60° per second) until the sound is **straight ahead**, then press
   **Space**. Take your time; small back-and-forth turns help with front/back confusion.
4. The contact stops, the result is logged (`off by +12 deg (hit)`), and after 1.5 s the next
   trial starts from a new bearing around where you now face.
5. After **10 trials** the log prints the score, e.g.
   `bearing test: 9/10 within +/-30 deg: PASS (needs 80 %)`.

Run at least **two sessions per tester** (different seeds) and **two or more testers**. Do not
practise on the seed you record.

## What to record
In a playtest report (`docs/playtests/`, one row per session): tester, date, headphones, seed,
hits / trials, PASS or FAIL, and notes (front/back confusions, which side was hard, any clicks or
artefacts, whether the level was comfortable). The acceptance holds if the pooled hit rate is
≥ 80 % and no tester is below 70 %.

## What it exercises
The same mapping a heard contact uses in a dive (`crates/pinger/src/audio/cue_voice.rs`): the
bearing relative to the listener's facing (`hrtf_direction`), the level-to-gain curve, and the
hydrophone bus's HRTF (`firewheel-ircam-hrtf`, subject IRC_1040). It does **not** include the
hearing model's bearing quantisation (5° steps, ±7.5° jitter, `hearing.ron`): the contact sits
at its exact bearing, so this measures the ear plus the HRTF, not the hydrophone.

If it fails: try `elevation_deg`/gain in `assets/tuning/cue_audio.ron` (hot-reloads under
`cargo dev`), and consider another HRIR subject (ADR 0007) or a cue with more high-frequency
content than the scrape.
