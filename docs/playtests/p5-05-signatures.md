# Protocol: telling the creatures apart blind (P5-05)

**Acceptance (P5-05):** testers can tell the Latcher from the Listener blind
after one exposure. This protocol tests the sounds on the signature sheet
(`docs/design/signatures.md`), the synthesised placeholders now and each
generated replacement as it lands.

## What you need

- The sound files: `cargo test -p pinger --lib -- --ignored export_sound_bank`
  writes every bank sound to `target/sounds/<name>.wav` (loops repeated to at
  least 8 s). If `assets/audio/latcher_scrape.wav` or
  `assets/audio/listener_presence.wav` exists, test those files instead: they
  are what the game plays.
- Closed headphones, or speakers that reach 30 Hz. The Listener sits at 30 Hz;
  on laptop speakers it is nearly inaudible, so note the playback device in
  the report, and if possible run once on each.
- An audio player the facilitator controls, out of the tester's sight, at one
  fixed volume for the whole session (set it once on the Latcher file so that
  it is clearly audible but not loud).
- 3 testers or more who have not heard the sounds before. Not the sound
  designer.

## Procedure

1. **Briefing (read aloud, nothing else):** "You will hear two creature
   sounds, one at a time, each named once. Then I will play one of them at a
   time and you tell me which it is. There is no time limit."
2. **Exposure (once):** play `latcher_scrape.wav` for 8 s and say "the
   Latcher"; pause 3 s; play `listener_presence.wav` for 8 s and say "the
   Listener". Do not repeat, describe or compare them.
3. **Blind trials:** 10 trials. Before the session, flip a coin per trial
   (heads: Latcher, tails: Listener) and write the sequence down; redo it if
   one creature comes up fewer than 3 times. For each trial play 8 s of the
   file, starting at a random point of the loop, then stop; the tester answers
   "Latcher" or "Listener". Give no feedback during the trials.
4. **Distractor (optional, recorded separately):** 2 extra trials of
   `clatter_click.wav` mixed into the sequence; the tester may answer
   "neither". These do not count towards the pass mark.
5. **Debrief:** ask "How did you tell them apart?" and write the answer down
   verbatim: it shows which feature of the sheet carries the identity
   (knocks, pitch, rhythm) and feeds the recorder lines (phase 9).

## Pass mark

- Each tester gets **at least 9 of 10** trials right, **and**
- the group gets at least 90 % right overall.

If it fails, record which way the errors went and what testers said, then
widen the difference on the sheet (pitch, rhythm or both) and retest with new
testers. Record any change to the sheet as an update of open question Q121.

## Report

Add a section to the playtest report of the phase (or a new file next to this
one): date, build (commit), files tested (synthesised or generated, with the
`assets/LICENSES.md` row), playback device, per-tester score and the debrief
quotes.
