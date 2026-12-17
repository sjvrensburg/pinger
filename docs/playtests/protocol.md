# Vertical slice playtest protocol (P6-06)

This is the moderated human playtest that feeds the phase-6 go/no-go gate (P6-08, `vs-01.md`). It
measures the vertical slice against the four success criteria of GDD section 12. Each criterion has
its own questions, its own telemetry and its own pass/partial/fail rule. The same criteria are
measured on bots (P6-10) and LLM agents (P6-11), so the three sets of results can be put side by side.

The design calls in this protocol (tester count, sectors and the sound speed A/B, what the briefing
may say, thresholds, coding) are provisional defaults recorded as open questions **Q190–Q194** in
[`docs/design/open-questions.md`](../design/open-questions.md).

## The four criteria

GDD section 12 asks: *is navigating a 2.5D trench by wave-simulated sonar and vertical ballast control
while being hunted tense and readable?* The criteria, with the ids used throughout:

| Id | Criterion (GDD section 12, verbatim) |
|---|---|
| **C1** | Players navigate 2.5D chambers and vertical chimneys using pings + the fathometer without getting lost in more than ~20% of rooms. |
| **C2** | Players instinctively cut thrusters, scrubber, and active pings the moment they hear an unfamiliar signature on the hydrophone. |
| **C3** | Flooding ballast to drop silently beneath a thermocline to shake the Listener feels like an emergent survival maneuver. |
| **C4** | Playtesters describe the sonar in both visual and auditory terms (*"I saw the ceiling closing in"* and *"I heard it circle above the layer"*). |

C2, C3 and C4 depend on what testers feel and say, so **only humans can score them**. Bots and agents give
supporting proxies only (P6-08). C1 is measured mostly from telemetry.

Two things follow from the criteria and shape the whole session:

* **Nobody tells the tester what to do.** C2 asks whether a reaction is *instinctive*, and C3 whether a
  manoeuvre is *emergent*. If the moderator mentions going quiet, thermoclines or escaping by depth,
  those two criteria cannot be measured for that tester.
* **Nobody names a sense before the tester does.** C4 counts how testers describe the sonar on their own.
  So prompts and the first questions never say "see", "hear", "look", "sound", "screen" or "listen".

## 1. Before the session

### People
* **Testers:** book at least 6 sessions, so that at least 5 are complete (P6-08 needs at least 5).
  Testers are adults who have not worked on PINGER and have not seen it played (Q190). Note their
  experience with horror games, simulators and gaming with headphones (questionnaire part G), but do not
  select on it.
* **Moderator:** one person runs the session and takes notes. A second person may take notes too, but sits
  out of the tester's view and never speaks.

### Hardware
* A machine that runs the windowed game at full speed (the GPU wave backend; P6-07 sets the
  minimum spec). Use one display for the game only. **Take notes on paper or on a second device:** on
  Wayland an unfocused game window drops to about 1 fps, so the moderator must never alt-tab away from it.
* **Headphones are mandatory.** The hydrophone is binaural (HRTF), so bearing and elevation are carried by
  the stereo image. Speakers do not reproduce it. Use closed headphones that reach the low end (the
  Listener sits near 30 Hz), and check that L and R are the right way round.
* **A passive headphone splitter and a second pair for the moderator**, so the moderator hears what the
  tester hears (the first creature cue is one of the noted moments). Without a splitter, the moderator
  notes cues from the tester's reactions and checks them in the replay afterwards.
* Keyboard (default). A gamepad only if the tester asks for one. Note which one was used.
* A stopwatch for the dive clock. **Pause it whenever the game is paused** (the game freezes while
  a menu is open, Q150). Its readings can then be found in the replay with `--start-s` (section 6).

### Build
Build once and run every session from the same build:

```bash
git status --short           # must be empty: no local changes to assets/tuning or code
git rev-parse --short HEAD   # write the sha on the session sheet
cargo build --release
```

Run the release binary, not `cargo dev` (dev builds add debug keys, including a panel that edits
tunables live). The windowed game hot-reloads tunable files, and a tunable that changes during a
recorded session makes the recording diverge from that point on (`telemetry.md`). So do not touch
`assets/tuning/` or the `tuning-60` copy while sessions are running.

### Sectors, seeds and the sound speed A/B
Every tester plays **two dives in generated sectors** (GDD section 12 scope: one procedurally generated sector with 6–8
chambers and a thermocline). There are two fixed seeds, **A** and **B**, and two sound speeds: **90 m/s**
(shipped) and **60 m/s** (the ADR 0004 A/B that P6-08 asks for). The order is counterbalanced
(Q191):

| Tester | Dive 1 | Dive 2 |
|---|---|---|
| T01, T05, T09 | A at 90 | B at 60 |
| T02, T06, T10 | B at 60 | A at 90 |
| T03, T07, T11 | A at 60 | B at 90 |
| T04, T08, T12 | B at 90 | A at 60 |

Choose A and B before the first session and write them into the report. Use seeds that the playability
check accepts with creatures on (`cargo trenchgen --seed S --batch K --playability`, P4-11), so that
the oracle `completionist` can finish them. A trenchgen seed is the campaign seed: seed S there is the
sector that `--seed S --sector generated` dives (sector 0). Give the same seeds to the P6-10 runner, so that bot and human
results come from the same sectors. Never tell testers the seed or the sound speed.

Make the 60 m/s tunables directory once. It must be a full copy of the tunables, because a file
missing from it means that file's defaults:

```bash
mkdir -p out/playtests/vs-01
cp -r assets/tuning out/playtests/vs-01/tuning-60
sed -i 's/sound_speed_mps: 90.0/sound_speed_mps: 60.0/' out/playtests/vs-01/tuning-60/wave.ron
grep sound_speed_mps out/playtests/vs-01/tuning-60/wave.ron   # check: 60.0
```

### Launch command
One launch per dive, so that each recording has one sound speed. For tester T01, dive 1 (seed A at 90 m/s):

```bash
target/release/pinger --seed A --sector generated \
  --record-dir out/playtests/vs-01/T01 \
  --settings out/playtests/vs-01/T01/settings.ron
```

For the 60 m/s dives, add `--tunables out/playtests/vs-01/tuning-60`.

* `--record-dir` is the opt-in recording (Q170). It writes `<UTC time>-seed<N>-pid<P>-human.pingrec` into the
  tester's folder after each dive and again when the game closes.
* `--settings` with a new file per tester means every tester starts from the default settings, and nobody
  inherits the last tester's volume or CRT settings. Settings changed in the session are saved there.
* **Do not use `--dive`.** The tester starts from the title screen and reads the in-game briefing
  (SINGLE DIVE, then the briefing, then START DIVE).
* If the game crashes, write down the stopwatch time and relaunch with the same command. The new
  recording goes into the same folder.

### Session plan (90-minute slot, Q190)

| Step | Minutes | What |
|---|---|---|
| Welcome, consent, photosensitivity notice | 7 | Script S1–S3. The consent form is signed on paper. |
| Headphones, volume, think-aloud warm-up | 5 | Script S4–S5 |
| Briefing | 3 | Script S6, controls card |
| **Dive 1** | up to 25 | Think-aloud, notes (section 4) |
| Questionnaire parts A–C | 15 | Asked by the moderator, answers written verbatim |
| Break | 5 | Headphones off |
| **Dive 2** | up to 20 | As dive 1 |
| Part D (dive comparison) and part G (background) | 5 | |
| Debrief interview | 5 | Section 5.4, the only place where leading questions are allowed |

The questionnaire's criterion parts (A–C) come **after dive 1**, so C2, C3 and C4 are judged on first
exposure. Dive 2 adds telemetry and the sound speed comparison.

## 2. Consent and photosensitivity

Read S1–S3 aloud, then hand over the consent form. It covers these points, each with its own tick box:

* What is recorded: the game's own recording of the inputs and the sub's path (a `.pingrec` file),
  the moderator's notes and the questionnaire answers. **Optional, separate tick box:** an audio recording of
  the think-aloud. Nothing is filmed.
* Everything stays on this machine. No game data leaves it: PINGER has no network telemetry. Files carry
  a tester id (T01), never a name. The signed consent form is the only document with the name, and it is
  kept apart from the data.
* The tester may stop at any time without giving a reason, and may ask for their data to be deleted.
* Testers are 18 or over.
* The photosensitivity notice (S3) has been read, and the tester has no history of photosensitive
  epilepsy or seizures. If they do, do not run the session.

## 3. Moderator script

Read the lines in quotes as written. Lines in *italics* are actions.

### S1 · Welcome
"Thanks for coming. Today you'll play an early version of a game called PINGER, a horror game about
piloting a small submersible in a deep-sea trench. We're testing the game, not you: there are no right or
wrong ways to play, and nothing you do can be a mistake. Anything you find confusing or annoying is
exactly what we need to know about."

### S2 · How the session works
"You'll play two dives of up to about 25 minutes each. After the first one I'll ask you some questions.
The game records your controls and where your sub goes, so we can replay the dive afterwards. It stays on
this computer, under a number rather than your name. You can stop at any time, without giving a reason."

*Hand over the consent form. Wait until it is signed.*

### S3 · Photosensitivity notice
"Before we start: the game imitates an old green-screen sonar display. It has scanlines, a slight brightness
flicker of at most 3 %, grainy static that flares briefly at some moments, and bright glows that fade.
Nothing strobes. If you are sensitive to flicker or static, or you just find it uncomfortable, we can turn
those effects down or off before we start, and you can change them at any time from the pause menu with
Escape. Would you like them lower?"

*If yes: on the title screen, open SETTINGS and lower `video.flicker`, `video.static` and `video.crt_effects`
(0 to 1; they only ever reduce, never increase). Note the values. If the tester reports discomfort at any
point, stop the dive (section 3.4).*

### S4 · Headphones
"Please wear these headphones for the whole time you're playing. The game relies on them: it places
things in space around you, and speakers don't do that."

*Check the right way round (L/R marks). Set the system volume low; the tester raises it until it is
comfortable. Do not play any of the game's sounds to check the level (the creature sounds are part of
what is being tested). The tester may adjust the volume at any time.*

### S5 · Think-aloud warm-up
"While you play, please think aloud: say whatever goes through your mind, what you're trying to do, what
you notice, what surprises you, what you expect. It doesn't have to make sense. If you go quiet I'll remind
you to keep talking. That's all I'll say: during the dive I can't help you or answer questions about the
game. That's on purpose, because we want to see how the game explains itself. Let's practise for a
minute: please think aloud while you count the windows in the house or flat you live in."

*Let them practise for about a minute. Do not comment on the content.*

### S6 · Briefing (the last thing the moderator explains)
"You're a contract salvage pilot. Your job on this dive is on the briefing screen in the game. This card
shows the controls. Keep it next to you and look at it whenever you like."

*Hand over the controls card (appendix A). Do not read it out or demonstrate anything.*

"When you're ready, choose SINGLE DIVE on the title screen. I'll be here taking notes. Remember to keep talking."

*Start the stopwatch when the dive begins (after START DIVE). From now on: no coaching.*

### 3.1 No coaching
After S6 the moderator says **only** the lines in sections 3.2 and 3.3. In particular, the moderator never:

* explains a control, a gauge, the scope, the depth strip, a sound or a creature;
* hints at strategy (going quiet, using depth, thermoclines, decoys, where to go);
* reacts to what happens on screen (no gasps, laughs, "ooh", nods or "good");
* says "see", "look", "hear", "listen", "sound", "screen", "monster" or "creature" before the tester does.

Write down anything said outside sections 3.2 and 3.3 in the **coaching log** (on the note sheet): the
time and the exact words. P6-08 discounts the criterion it touched for that tester.

### 3.2 Neutral prompts
Use these when the tester has been silent for about 20 seconds, or to follow up a comment. Use the
same few, in the same flat tone.

| Situation | Say |
|---|---|
| Silent for about 20 s | "Keep talking." / "What's going through your mind?" |
| After something happens | "What just happened?" |
| The tester acts without saying why | "What are you trying to do right now?" |
| The tester hesitates | "What do you expect will happen next?" |
| A half-finished remark ("That's weird…") | Repeat their last word as a question: "Weird?" |
| After an emotional reaction | "Tell me more about that." |

Never prompt while the tester is clearly concentrating on a hard moment (an encounter, a tight passage):
wait until it has passed, then ask "What just happened?".

### 3.3 When the tester asks something
| Tester says | Moderator says |
|---|---|
| "What does this button do?" | "The card has the controls." |
| "Where should I go?" / "What should I do?" | "What do you think?" Then: "I can't help during the dive, but tell me what you're thinking." |
| "Is that a monster?" / "What was that?" | "What makes you think so?" |
| "Did I do something wrong?" / "Am I doing this right?" | "There's no wrong way to play. Carry on however you think best." |
| "Is it broken?" | If the game has clearly crashed or frozen: section 3.4. Otherwise: "Carry on as if it's working; tell me what you'd expect it to do." |
| A question about volume, comfort or the settings | Answer it: these are not coaching. |

### 3.4 When to stop
* **Time:** at 25 minutes (20 in dive 2), say "Let's stop this dive here." The tester (or the moderator,
  if asked) opens the pause menu with Escape and chooses ABANDON DIVE, which ends at the debrief. Note
  the time.
* **Death or extraction before the time is up:** the tester reads the debrief. If more than 8 minutes of the
  dive's time are left, say "You can start another dive if you like." They choose NEW DIVE from the debrief.
  The game keeps the same sector. It counts as the same dive slot, and the stopwatch keeps running. Otherwise
  the dive slot ends.
* **Stuck:** do not help. If the tester has made no progress for 5 minutes and is visibly frustrated, ask once:
  "Would you like to keep trying, or stop this dive?" Write it in the coaching log.
* **Discomfort** (photosensitivity symptoms, headache, nausea, distress): stop at once. Headphones off,
  pause the game, offer water and a break. Do not resume unless the tester clearly wants to, and with the
  effects turned down. Note it on the sheet and in the report.
* **The tester asks to stop:** stop. No questions about why.
* **Crash:** note the stopwatch time and relaunch with the same command (section 1, Launch command). The
  dive restarts from the title screen. Count it as the same slot.

## 4. Note-taking sheet

One sheet per dive. Use the stopwatch time (mm:ss) for every entry. Write what the tester **says** word for
word in quotes, and what they **do** in plain words. Do not interpret: "turned off the scrubber" rather than
"got scared".

**Header:** tester id, date, dive 1/2, seed (A/B), sound speed (90/60), input (keyboard/pad), CRT
settings if changed, build sha, moderator, and the stopwatch time of every dive start (START DIVE, and
NEW DIVE after a death).

**Moments.** Fill a row the first time each one happens. Leave it empty if it never happens.

| # | Moment | Time | What they said (verbatim) | What they did in the next 15 s | Moderator observations |
|---|---|---|---|---|---|
| M1 | **First ping** (which: Tick, Sweep or Pulse) | | | | |
| M2 | **First creature cue** (a scrape or a deep presence on the split headphones; or "unsure") | | | thrusters, throttle, scrubber, pings? | |
| M3 | **First thermocline crossing** (static on the scope, muffled sound; down or up; on purpose?) | | | | |
| M4 | **First recorder** (first time they go for one; recovered?) | | | | |
| M5 | **Extraction or death** (the cause on the debrief; their reaction) | | | | |

**Other moments.** One line each, as they happen:

* backtracking, circling or saying they are lost (C1);
* each later creature cue and what they did (C2);
* blow, flood or trim changes near a thermocline, especially with a creature near (C3);
* any utterance about perceiving the trench, creatures or their own sub (C4). Write these verbatim; the
  coding is done afterwards, not live;
* collisions, frustration, laughter, surprises, bugs.

**Coaching log:** the time and the exact words of anything said outside sections 3.2 and 3.3.

**Optional audio:** if the tester ticked the audio box, record the think-aloud on a separate device (not on
the game machine) and transcribe the dive afterwards. The notes stay the primary record.

## 5. Post-session questionnaire

The moderator reads each question aloud and writes the answer verbatim, so that C4 can be coded
from the tester's own words. Ask the parts **in order** and do not skip ahead: the open questions (part A)
must come before anything that names a sense, a creature or a manoeuvre.

Every question belongs to **exactly one** criterion (its id says which), except parts D and G, which
are not scored against any criterion.

### 5.1 Part A: open questions (after dive 1)
Ask each one, then wait. The only follow-ups allowed are "Anything else?" and "Tell me more about that."

| Id | Question |
|---|---|
| **C4-O1** | "Tell me what happened in that dive, from the start to the end, as if you were telling a friend." |
| **C4-O2** | "How did you find out what was around you?" |
| **C1-O1** | "How did you decide which way to go?" |
| **C1-O2** | "Were there moments when you didn't know where you were or which way to go? What did you do?" |
| **C2-O1** | "Was there a moment when something unexpected or unfamiliar happened? What did you do, and why?" |
| **C3-O1** | "Was there a moment when you felt you had to get away from something? What did you do, and where did the idea come from?" |

### 5.2 Part B: statements (after dive 1)
On a 1–5 scale (1 strongly disagree, 2 disagree, 3 neither, 4 agree, 5 strongly agree; "does not apply" is allowed).
Items marked (R) are reverse-worded: score them as 6 minus the answer.

| Id | Statement |
|---|---|
| C1-L1 | I usually knew where I was in the trench. |
| C1-L2 | When I wasn't sure where to go, sending pings gave me enough to choose a way. |
| C1-L3 | The depth strip on the right helped me move up and down without hitting anything. |
| C1-L4 (R) | I often came back to a place I had already been without meaning to. |
| C2-L1 | When I heard something I didn't recognise, my first reaction was to make my sub quieter. |
| C2-L2 | I did that without having to think about it. |
| C2-L3 (R) | Unfamiliar sounds did not change how I played. |
| C3-L1 | At least once I got away from something by changing depth. *(If 1–2 or "does not apply", skip C3-L2 to C3-L4.)* |
| C3-L2 | Getting away like that was my own idea. Nothing in the game told me to do it. |
| C3-L3 | That moment was one of the tensest moments of the dive. |
| C3-L4 | I would try the same escape again. |
| C4-L1 | I could picture the shape of the place around me. |
| C4-L2 | I could tell where things were from what I heard. |

### 5.3 Part C: follow-up on the open questions (after dive 1)
Only if part A left a gap. Ask about **what the tester already mentioned**, in their words. Example: "You
said something 'came from behind you'. What told you that?" These answers count for C4 only if the tester
describes the sonar in a new way that the question did not suggest.
The question ids are C1-F, C2-F, C3-F and C4-F, by the criterion the answer is about.

### 5.4 After dive 2: dive comparison and background (not scored)
Part D compares the two dives, which had different sound speeds. It is not scored against a criterion; it feeds the
sound speed A/B in P6-08:

| Id | Question |
|---|---|
| D1 | "Was anything different between the two dives? What?" |
| D2 | "In which dive was it easier to find your way?" (1 / 2 / no difference) |
| D3 | "Which dive was tenser?" (1 / 2 / no difference) |
| D4 | "Which one would you rather play again, and why?" |

Part G covers background and comfort. It is not scored:

| Id | Question |
|---|---|
| G1 | How often do you play video games? (never / a few times a year / monthly / weekly / daily) |
| G2 | Have you played horror games? Submarine or flight simulators? |
| G3 | Do you usually play with headphones? |
| G4 | Was anything uncomfortable (flicker, static, volume, controls)? |
| G5 | Anything else you want to tell us? |

**Debrief interview** (after everything else, not scored): now the moderator may ask leading
questions, for example "Did you notice that things sounded muffled across the amber line?", "Did you
try turning the scrubber off?" or "Did you feel hunted?". The answers explain the scores. They never count
toward them. Thank the tester and answer their questions about the game.

### 5.5 Mapping: criterion → questions → telemetry → rule

The telemetry fields are those of the P6-05 summary (`dives[]` in the `--summary` JSON, `telemetry.md`).
Fields marked *rec* come from the recording itself: the command log in the `.pingrec`, and the cues the
hydrophone heard (`HeardCue` in the observations, rebuilt by replaying it). The P6-10 report computes the same
quantities as its GDD proxies, so the bot numbers and the human numbers are the same metric.

| Criterion | Questions | Telemetry (per dive) | P6-10 proxy | Per-tester rule (Q193) | Criterion rule (Q194) |
|---|---|---|---|---|---|
| **C1** navigation | C1-O1, C1-O2, C1-L1–L4, C1-F | `lost_rooms` (`share`, `over_share`, `rooms[].reasons`), `visits`, `chamber_time`, `passage_ticks`, `progress`, `pings` (kind, chamber), `impacts`, `samples` (depth over time: chimney use) | % of rooms lost | **Meets:** `lost_rooms.share` ≤ 0.20 in each scored dive, and C1-L1 ≥ 3. **Partly:** share ≤ 0.35, or share ≤ 0.20 but C1-L1 ≤ 2 (the tester felt lost although the numbers say otherwise; report the disagreement). **Misses:** share > 0.35. **No evidence:** a dive with fewer than 3 chambers visited. | Pass: ≥ 80 % of testers with evidence meet it. Partial: ≥ 50 % meet it, or ≥ 80 % meet or partly meet it. Fail: otherwise. |
| **C2** going quiet on an unfamiliar signature | C2-O1, C2-L1–L3, C2-F; notes M2 | *rec:* the onset of the first non-self cue `latcher.scrape` or `listener.presence` in each dive (`onset_tick`); the command levers from that tick on: `thrusters`, `throttle`, `scrubber`, `silent_running`, `actions` (pings). Summary: `pings` (ticks), `creatures[].states` (was the creature really investigating or hunting; oracle, analysis only) | time from first threat cue to systems-off | First cue of each species in dive 1. **Meets:** within 5 s of the onset, no ping and at least one quieting change (thrusters off, throttle to 0, scrubber off, silent running on); within 15 s, thrusters off or throttle at 0, *and* scrubber off; C2-O1 or C2-L2 shows it was a reaction to the sound. **Partly:** quieting within 15 s but incomplete, or only on a later cue or in dive 2, or a ping within 5 s followed by quieting. **Misses:** no quieting change within 15 s. **Already quiet** when the cue starts: meets if they stay quiet and do not ping for 10 s. **No evidence:** no threat cue heard. | As C1. If fewer than 3 testers heard a threat cue, the criterion is at most Partial (insufficient evidence). |
| **C3** thermocline drop | C3-O1, C3-L1–L4, C3-F; notes M3 | Summary: `samples` (depth) against the sector's thermocline depth (downward crossings), `creatures[].states` for the Listener (`investigate` / `hunt` before the crossing, `lose_interest` / `patrol` after it, no `attack`), `death_cause`. *rec:* `actions` (`flood`), `trim`, `thrusters`, `scrubber` around the crossing | thermocline-drop success rate | **Drop:** a downward crossing while the Listener is investigating or hunting the sub (or within 30 s of a `listener.presence` cue), with a flood or negative trim in the 30 s before it. **Shake:** the Listener loses interest within 60 s with no attack. **Meets:** a drop (shaken or not), which C3-O1 or C3-L2 ≥ 4 describes as the tester's own idea, and C3-L3 ≥ 4. **Partly:** a drop the tester calls an accident or did not connect with escaping, or a deliberate drop that felt flat (C3-L3 ≤ 3). **Misses:** hunted by the Listener but never dropped. **No evidence:** never hunted by the Listener. | Pass: at least 40 % of testers with evidence meet it, and no tester who dropped calls it arbitrary or unfair. Partial: at least one tester meets or partly meets it. Fail: none. Emergent behaviour is expected from some players, not all, so the bar is lower than for C1, C2 and C4. |
| **C4** visual and auditory terms | C4-O1, C4-O2, C4-F (coded); C4-L1, C4-L2 (context only); think-aloud notes | None: language is not in telemetry. For comparison, P6-11 codes the LLM agents' `note` texts with the same scheme. | none | Coded (section 5.6). **Meets:** at least one spontaneous V and one spontaneous A utterance. **Partly:** only V or only A. **Misses:** neither. | As C1. |

"Scored dive" means dive 1, and also dive 2 for C1, whose numbers are not about first exposure. Report
dive 2 separately for C2 and C3 (learning shows there).

`pinger-playtest --from-recordings DIR --out OUT` (P6-10) computes the C1 share, the C2 verdict and the C3
drops of every dive in the recordings of `DIR` with these definitions (`docs/playtests/telemetry.md`,
"Automated playtests"; Q181, Q182). Check its C2 and C3 numbers by hand where they decide a score: open the replay at
the noted time (`target/release/pinger --replay FILE --start-s S`), step through it and read the HUD's
switches, the depth strip and the spectator map (`M`). The spectator map shows the true track and the
thermocline. It is for analysts only.

### 5.6 Coding C4: visual and auditory terms
The source is only what the tester said **spontaneously**: the think-aloud during both dives and the answers
to part A (and to part C when the question did not suggest the sense). Parts B and D, and the debrief interview,
are not coded for C4.

Split the transcript into utterances, one clause each. Give each utterance about the trench, the
creatures, other contacts or the sub's surroundings one of these codes:

| Code | Means | Examples |
|---|---|---|
| **V** (visual sonar) | The tester talks about what the sonar shows as sight, light or shape: what the scope or the depth strip revealed. | "I saw the ceiling closing in", "the wall lit up", "it looks like a big room", "there's a gap on the left", "the ping showed nothing ahead" |
| **A** (auditory sonar) | The tester talks about hearing where something is, how it moves, or what it is. | "I heard it circle above the layer", "it's coming from behind me", "the clicks are to my right", "it sounds further away now", "the echo came back fast" |
| **VA** | Both in one utterance. It counts as V and as A. | "I heard it and then it showed up above me" |
| — | Not coded: menus, controls, the HUD's numbers, comments on art or audio quality ("nice sound design"), the tester's feelings with no percept. | "the screen is green", "the music is creepy", "I'm scared" |

* Code the utterance about perception, not the word: "I can see it's getting louder" is A.
* Code only utterances about the sonar or the hydrophone. Hearing their own sub ("my motor is noisy") is
  not coded, but write it down: it is useful for C2.
* **Two coders** code independently (the moderator and someone who did not run the session), then
  agree on disputed utterances by discussion. Report the agreement as a percentage of utterances
  before the discussion.
* For each tester, record the V count, the A count, the VA count and the two best quotes for the report.

## 6. After the session: data

Everything stays on the playtest machine under `out/playtests/vs-01/`. `out/` is ignored by git, so none
of it is committed. Nothing is uploaded. The only thing that goes into the repository is the
anonymised report (`vs-01.md`).

```
out/playtests/vs-01/
  tuning-60/                  the 60 m/s tunables (section 1)
  sessions.csv                tester id, date, seeds and speeds per dive, build sha, input, CRT settings, notes on incidents
  T01/
    settings.ron              the tester's settings (written by the game)
    <UTC>-seed<N>-pid<P>-human.pingrec   one per launch (dive 1, dive 2, relaunches after a crash)
    <same stem>.json          the telemetry summary
    <same stem>_heatmap/      the heatmaps
    notes-dive1.md, notes-dive2.md       the note sheets (typed up), with the coaching log
    questionnaire.md          parts A to D and G, verbatim
    c4-coding.csv             utterance, source (think-aloud / question id), coder 1, coder 2, agreed
```

* **Names never appear** in these files. The consent forms (paper) are the only link from id to
  person; keep them apart and destroy them when the report is done, unless the tester agreed otherwise.
* Write `sessions.csv` straight after each session, while the details are fresh.
* If a tester asks for their data to be deleted, delete their folder and their row, and say so in the report.

### Summaries and heatmaps
For each recording:

```bash
F=out/playtests/vs-01/T01/<file>.pingrec
target/release/pinger --headless cpu --replay "$F" --summary "${F%.pingrec}.json"
cargo trenchgen --heatmap "${F%.pingrec}.json" --out "${F%.pingrec}_heatmap"
```

* The summary prints `summary=… dives=N ticks=T lost_rooms=L/V replay=ok`. Copy the lost-rooms figure into
  `sessions.csv`.
* A windowed recording ran on the GPU wave backend, so a summary made with `--headless cpu` says
  `replay.comparable: false`. The dives are still the same (`telemetry.md`). Use `--headless gpu` if you want
  the checksums compared.
* A recording holds every dive since that launch, including restarts after a death. `dives[]` lists them
  in order.
* The heatmaps (`diveNN_overview.png`) show where the tester lingered and which chambers count as lost. Put
  the overview of each tester's dive 1 into the report.
* To look up a moment from the notes: `target/release/pinger --replay "$F" --start-s S`, with
  `S = dives[k].start_tick / 60 + (t − t_k)`. Here `t` is the noted stopwatch time, `t_k` is the
  stopwatch time when that dive started (write it on the sheet at every START DIVE and NEW DIVE), and
  the game runs 60 ticks per second. Start a few seconds earlier to see the lead-up.

### Report
Fill in [`report-template.md`](report-template.md) as `docs/playtests/vs-01.md` (P6-08). Quote testers by id
only.

## 7. Comparison with bots and agents
* **Same sectors:** P6-10 runs its matrix on seeds A and B (among others), at 60 and 90 m/s.
* **Same metrics:** the P6-10 proxies in the table above are computed the same way for humans and
  bots. Disagreements (for example, bots shake the Listener in 90 % of runs but no human tries the drop)
  go into the report as findings, not as errors.
* **Same briefing:** the LLM player guide (P6-09, `docs/agent/llm-player-guide.md`) should give agents the
  in-game briefing and the controls card of appendix A, and nothing more, as the humans get.
* **Same coding:** P6-11's think-aloud `note`s can be coded with section 5.6 for a C4-style comparison, but the
  criterion is scored from humans only.

## Appendix A: controls card

Print this and give it to the tester at S6. It lists the default keys. It names what each control does,
and gives no advice on when to use it (Q192).

```
PINGER — CONTROLS (keyboard)

Move
  W / S         throttle ahead / astern (springs back when released)
  A / D         turn left / right

Sonar
  1             Tick ping   (short range, sharp)
  2             Sweep ping  (forward cone, medium range)
  3             Pulse ping  (all around, long range)

Depth
  R / F         trim up / trim down (rise / sink slowly)
  T             re-trim: hold this depth
  B             blow ballast (rise fast, loud)
  V             flood ballast (sink fast, loud)

Systems (on/off)
  Q             silent running (crawl speed only, quieter thrusters)
  Z             CO2 scrubber
  X             heater
  C             thrusters

Work
  E             manipulator arm: recover a recorder within 6 m (hold still 3 s)
  G             throw a clatter charge (3 per dive)
  H             bearing ring on/off (accessibility aid)

  Esc           pause menu (settings, abandon dive)

Menus: arrow keys and Enter; Esc goes back.
```

With a gamepad, write the same card with the gamepad column of the dive table in `docs/controls.md`.
Copy the button names only, and leave out the rest of that file.
