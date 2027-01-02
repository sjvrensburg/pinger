# Signature sheet (P5-05)

What each sound in PINGER sounds like, written so a player can learn it, a
recorder (phase 9) can teach it, and a sound designer can replace it. Each
sound is defined by three things:

- **Band**: where its energy sits. The coarse simulation band (`Low` / `Mid` /
  `High`, `pinger_core::Band`) maps to Hz ranges, and each sound's measured
  spectral centroid must sit in its own, narrower range ("centroid" below).
  The synthesised placeholders are checked against these numbers
  (`audio::synth` tests, `Sound::sheet_band_hz`).
- **Cadence**: how often it happens, and how long each event lasts.
- **Rhythm**: the pattern of those events, the thing a listener remembers.

| Simulation band | Hz | Rough meaning |
|---|---|---|
| `Low` | 20–500 | hums, thuds, groans; carries furthest |
| `Mid` | 500–2500 | whines, scrapes, rushing water |
| `High` | 2500–12 000 | clicks, hisses, crackle; absorbed fastest |

Where a sound plays (open question Q118): the sub's own sounds (`self`
cues) play **dry on the hull bus** as hull foley (P5-02, `audio/foley.rs`).
Everything with a bearing plays **on the hydrophone bus**, spatialised (P5-03).
No sound plays on both.

The `signature_id` is the string a `HeardCue` carries (agents read the same
string). The **file** column is the bank name: a file `assets/audio/<name>.wav`
replaces the synthesised placeholder of that name (Q119; see the prompts below).

## Creatures and charges (hydrophone bus)

| Signature | Band (centroid) | Cadence | Rhythm | Level and range |
|---|---|---|---|---|
| **Latcher** `latcher.scrape` (file `latcher_scrape`) | `Mid`, centroid 700–2000 Hz: a gritty scrape around 1.3 kHz, a wetter, stickier layer around 2.4 kHz drifting in and out, and low knocks at 150 Hz | Continuous while it clings to the hull. Scrape strokes 0.25–0.7 s long, 0.05–0.4 s apart, uneven in strength. Knocks in pairs: **"tk-tk" every 0.8 s** (75 pairs a minute), the second knock 0.22 s after the first | **Irregular wet scratching over a steady, limping double knock**, like a slow heartbeat heard through something chewing. The knocks keep time; the scrape never does | 115 dB at the hull. Heard with a bearing (it is a contact, not your hull: Q41). It sounds on the hull because it *is* on the hull |
| **Listener** `listener.presence` (file `listener_presence`) | `Low`, centroid 20–80 Hz: two tones at 30 and 31.5 Hz and a faint octave at 61.5 Hz. Felt more than heard; on small speakers only the throb shows | Continuous while it moves (≥ 0.25 m/s); **silent at rest**. No onsets at all | **A slow, breathing pressure**: the two tones beat 1.5 times a second, and the whole swells and ebbs every 4 s. There is nothing to count, only something getting closer | 95 dB on patrol, ~104 investigating, 110 hunting (Q60), so it **rises as it nears**: the hydrophone level of the cue drives the sampler gain (P5-03). Heard dark from ~100 m when it hunts |
| **Clatter charge** `clatter.click` (file `clatter_click`) | `High`, centroid 3.5–9 kHz: a metallic click with partials at 4.1, 6.3 and 7.9 kHz | Each click 80 ms. **3–6 clicks over about 10 s**, at uneven gaps, after the charge lands | **Sparse, sharp, irregular ticking from one spot**: a decoy that sounds like a ping | 150 dB at the charge. With a bearing: where the charge lies |
| **Chatterer swarm** `chatterer.click` (file `chatterer_click`, P6-12, Q210) | `Mid`, centroid 1.2–2.4 kHz: tiny dry snaps around 1.7 kHz | A burst of **9 clicks over 0.25 s** at uneven gaps and strengths, every **1.5 s ± 40 %** while it grazes, and in panic for the first 4 s of a flight; then silent | **A busy, chittering patter from one spot**, like a handful of shrimp snapping: alive, small, many. It stops dead when something big comes | 105 dB for a full swarm, quieter as it is eaten (24 → 16 → 8 members: −1.8, −4.8 dB). Heard ~100 m off, with a bearing. Where the clicks are, the Listener may come |
| **Kill** `listener.kill` (file `listener_kill`, P6-12, Q213) | `Mid`, centroid 0.5–1.6 kHz: a heavy wet crunch around 850 Hz over a 70 Hz thump, then a scatter of clicks | One, 0.6 s | **A crunch, and the chittering scattering away**: something just ate | 125 dB, heard ~300 m off, with a bearing: **where the Listener is, and that it is busy** (it feeds, deaf, for 30 s) |
| **Warning** `listener.warning` (file `listener_warning`, Q240) | `Low`, centroid 120–400 Hz: hollow knocks, a damped 210 Hz body with a 320 Hz overtone | **Four knocks over 1.2 s**, the gaps widening (0.22, 0.30, 0.40 s), each a little weaker; the run repeats **every 3 s** for as long as the Listener is wary of the sub after a strike (25 s), and stops at once if it hears a ping | **Slow, deliberate rapping on something hollow, winding down**: it has let go and is telling you to leave. Countable, where the presence is not | 120 dB, with a bearing: where it waits. **When the knocking stops, the warning is over** |
| **Air drone** `drone.motor` (file `air_drone`, Q326) | `Low`, centroid 120–500 Hz: a slow electric motor with a propeller flutter | Continuous, from the launch until the bottle is taken. Moving: 130 dB in the `Low` band. Waiting: an idle at 94 dB in the `High` band, so its bearing is plain close by and it does not carry | **A machine that comes on steadily**: no swell and no rests, unlike the Listener | The way to the bottle, and the reason the Listener comes too |
| **Siltback** `siltback.rush` (file `siltback_rush`, Q356) | `Low`, centroid 120–500 Hz: a heavy belly dragged over gravel, mostly 120–500 Hz | Continuous while it swims (≥ 0.5 m/s), free of the hull; **silent while it lies in the silt**, and replaced by the Latcher's scrape once it holds on | **A steady, rough, granular scrape**: no throb and no swell (the Listener), no propeller (the drone), no gurgles (the flood) | 120 dB, with a bearing: from below, and close. A few seconds later it has the hull, unless the sub is already leaving |

**Telling the Latcher from the Listener** (the P5-05 acceptance test, see
`docs/playtests/p5-05-signatures.md`):

| | Latcher | Listener |
|---|---|---|
| Pitch | middle (a scrape you hear) | sub-bass (a pressure you feel) |
| Events | knocks you can count, scrapes you can't | nothing to count |
| Pulse | double knock, steady, 0.8 s | beating, 1.5 Hz, and a 4 s swell |
| Means | something is **on** the hull | something big is **near** |
| Do | shake it off, or go dark and still | go dark, don't ping |

## The sub's own pings (hull bus)

| Signature | Band (centroid) | Cadence | Rhythm |
|---|---|---|---|
| **Tick** `ping.tick` (file `ping_tick`) | `High`, centroid 2.6–4.5 kHz: a 3 kHz blip with a faint octave | One blip, 0.12 s, decaying in ~25 ms | A dry "tik" |
| **Sweep** `ping.sweep` (file `ping_sweep`) | `Mid`, centroid 1.0–2.4 kHz: a chirp falling 2.4 → 1.0 kHz | One chirp, 0.6 s | A falling "peeew" |
| **Charge launch** `clatter.launch` (file `clatter_launch`) | `Low`, centroid 40–300 Hz: a thunk falling 125 → 55 Hz | One thunk, 0.4 s | A muffled "thoomp" in the hull |

An empty sonar's refusal (the "dry click", P2-17) has no sound yet.

## Hull foley (hull bus, P5-02)

Each plays while its self cue lasts (loops) or once per cue (one-shots).
Levels and curves: `assets/audio/foley.ron` (Q120).

| Self cue | File | Band (centroid) | Cadence and rhythm | Driven by |
|---|---|---|---|---|
| `scrubber` | `scrubber_hum` | `Low`, 50–400 Hz: 60 Hz mains hum and harmonics, fan rumble | Steady loop | Running |
| `thrusters` | `thruster_hum` | `Low`, 50–400 Hz: a 90 Hz motor with harmonics, beating at the 15 Hz blade rate | Steady loop | Powered; pitch ×0.8 → ×1.3 and level +10 dB with \|throttle\| |
| `cavitation` | `cavitation` | `High`, 2.6–9 kHz: crackle of collapsing bubbles over a fizz | Dense random crackle, ~150 pops a second | Cavitating |
| `pump` | `pump_loop` | `Low`, 120–500 Hz: a 180 Hz whine under a piston chug | Chug 4 times a second | Pumps moving water |
| `vent_hiss` | `vent_hiss` | `High`, 2.6–9 kHz: compressed air venting | One 2 s hiss, hard attack, thinning out | Each blow |
| `flood` | `flood_rush` | `Mid`, 0.5–2 kHz: water rushing in, with gurgles | One 2 s rush, swelling and ebbing, ~20 gurgles a second | Each flood |
| `manipulator` | `manipulator_whine` | `Mid`, 0.7–2.4 kHz: a servo whine, 950 → 1400 → 950 Hz, gear buzz | One 1.5 s stroke, a relay click at each end | Each use of the arm |
| `hull_creak` | `hull_creak` | `Low`, 120–500 Hz: a stick-slip groan rung at 240 and 410 Hz | One 1.3 s groan per creak. Creaks come every 8 s just past the rating, down to every 1.5 s at 25 % over. A hull below 60 % creaks at any depth, every 20 s down to every 6 s (Q352) | Hull damage: rate (noise model). Depth past the rating: rate (noise model), pitch ×0.85 → ×1.5 and level +11 dB (foley) |
| `impact` | `impact_thud` | `Low`, 40–400 Hz: a 70 → 45 Hz body, a thump, a faint 520 Hz ring | One 0.7 s thud per impact | Each impact |
| (none yet) | `leak_hiss` | `High`, 3–10 kHz: a narrow, hard jet with a flutter | Steady loop | **Hook only**: no leak model yet (Q120) |
| (none: hull feel) | `condensation_drip` | `Mid`, 0.8–2.5 kHz: one small resonant plink of a drop on steel | One 0.3 s drop at irregular gaps (each ×0.4–1.6 the mean), each with its own pitch (±12 %) and level (±4 dB). A drop every ~6 s at a trickle, down to every ~1 s at a burst seam | **Hook only**, like the leak hiss (P5-11, Q140; until Q333 a cold cabin dripped too). Never a cue: creatures and the hydrophone cannot hear it |
| (none: the cargo lamp) | `reach_tone` | `Mid`, 0.85–1.4 kHz: two soft notes a fifth apart, 880 Hz then 1320 Hz | One 0.45 s rising pair, once when a recorder comes within the arm's reach, and not again within 6 s (`foley.ron`) | The cargo lamp `in_reach` coming on, as the HUD shows it (Q290). An instrument's own tone, never a cue: creatures and the hydrophone cannot hear it. **Synth placeholder** until the lead approves it by ear |

## Recorder lines (phase 9)

Short lines a recorder can use to teach the two creatures. They describe the
sheet, not the placeholder, so they stay true when the sounds are replaced.

- *"It knocks twice, rests, knocks twice. Under it, something scratches with no
  rhythm at all. If you hear that, it's already on you."* (Latcher)
- *"You won't hear it so much as feel it, a slow throb in your chest that
  swells and fades. When the throb gets louder, stop everything."* (Listener)
- *"Clicks from one spot, three to six, never evenly. That's one of ours."*
  (clatter charge)

## MOSS-SoundEffect prompts

Prompts for generating real versions with **MOSS-SoundEffect-v2.0** (see
`assets/LICENSES.md`, "Generated audio"). For each sound: the file name the
bank loads, the bus it plays on, the length to generate (at most 30 s), the
seed of the take the game ships (P5-11), and the prompt.

The shipped takes (P5-11, approved by the user 2026-12-13) were generated on
the user's local MOSS-SoundEffect v2.0 server (audio.cpp, Q8_0 GGUF), 100
steps, 48 kHz mono, at the length in the table, with the negative prompt
`music, melody, speech, voices, singing, reverb, ambience` unless the row
gives another. They were fitted (trimmed, looped) by `scripts/fit-sounds.py`;
see "Fitted files" below.

How to use a result:

1. Generate at 48 kHz (MOSS's native rate). Mono or stereo both work: the bank
   mixes to mono, resamples if needed and peak-normalises to −6 dBFS, so the
   level in the file does not matter.
2. Trim silence at the start of one-shots (the foley starts them on the tick
   of the event).
3. **Loops** must be seamless before they are saved: generate the length
   given, cut a whole number of cycles where the prompt names one, then
   crossfade the last 50–100 ms into the start (equal-power) and drop the
   tail. Check the seam by looping it for a minute.
4. Save as `assets/audio/<file>.wav` (16- or 24-bit PCM or 32-bit float; it
   goes through git-lfs), and add a row to `assets/LICENSES.md` with the
   prompt, the seed and every edit. The game uses it from the next start; a
   file that fails to load falls back to the synth, with a warning in the log.
5. Check it against this sheet: band, cadence and rhythm. The synth tests do
   not check files, so listen against the table above.

All prompts describe a **dry, close, clean** sound: no music, no voices, no
reverb tail beyond what is written, no ambience bed.

| File | Bus | Length | Loop | Seed | Prompt |
|---|---|---|---|---|---|
| `test_tone` | hull | 0.8 s | no | n/a | *Keep synthesised.* (calibration tone, 440 Hz sine) |
| `ping_tick` | hull | 0.5 s (trim to ~0.15 s) | no | 1 | "A single short bright electronic sonar blip at about 3 kHz, very short and dry, like a tiny metal tick through a submarine hull, quick decay, no echo." |
| `ping_sweep` | hull | 1 s (trim to ~0.6 s) | no | 1 | "A single sonar chirp sweeping quickly downward in pitch from high to mid, a clean electronic 'peeew' about half a second long, heard from inside a small metal submarine, dry." |
| `clatter_launch` | hull | 1 s (trim to ~0.4 s) | no | 1 | "A muffled heavy thunk of a small canister being launched from a tube on a submarine hull, low and dull, short, felt through steel, no explosion." |
| `scrubber_hum` | hull | 10 s | yes: cut to whole seconds, crossfade | 1 | "Steady low electrical hum of a CO2 scrubber fan inside a cramped submarine, 60 Hz mains hum with a soft fan rumble, constant, no changes, close and dry." |
| `thruster_hum` | hull | 10 s | yes: cut to whole seconds, crossfade | 1 | "Constant electric motor hum of a small submarine thruster heard from inside the hull, low 90 Hz drone with harmonics, a steady propeller beat, water rush, no revving, no changes." |
| `cavitation` | hull | 10 s | yes: crossfade 100 ms | 1 | "Dense crackling and fizzing of propeller cavitation, bubbles collapsing against a submarine propeller, bright random crackle like frying, steady, heard through the hull." |
| `pump_loop` | hull | 8 s | yes: cut to whole seconds (4 strokes each), crossfade | 1 | "A ballast water pump running inside a small submarine, an electric motor whine with a rhythmic piston chug four times per second, mechanical and steady, close." |
| `vent_hiss` | hull | 3 s (trim to ~2 s) | no | 2 | "A hard steady hiss of compressed air escaping fast from an open valve inside a submarine, pure rushing air noise that starts abruptly at full strength, then thins out and fades away over two seconds, smooth white noise, no rattling, no knocking, no machinery." Negative: `music, speech, voices, reverb, ambience, jackhammer, drill, rattle, knocking, engine, motor, clatter`. (Re-prompted after the user rejected the seed-1 take of the first prompt, "Compressed air blasting out of a ballast tank valve on a submarine …"; the negatives steer away from rattling machinery.) |
| `flood_rush` | hull | 3 s (trim to ~2 s) | no | 1 | "Seawater rushing into a submarine ballast tank through an open valve, a loud gushing rush with bubbling and gurgling, swelling then easing off over two seconds, heard through the hull." |
| `manipulator_whine` | hull | 2 s (trim to ~1.5 s) | no | 2 | "A small robotic arm servo motor moving inside a small submarine, a low-pitched electric motor hum with a gritty gear growl that rises slightly in pitch and falls back, a mid-low mechanical whirr, a dull relay clunk at the start and at the end, close and dry." Negative: `music, melody, speech, voices, singing, reverb, ambience, high-pitched, whistle, squeal, hiss, shrill, dentist drill`. (Re-prompted 2026-12-17: the seed-1 take of the first prompt, "A small robotic arm servo motor moving, a mechanical whine that rises in pitch and falls back, gear buzz, a relay click at the start and end, inside a small submarine.", had nearly all its energy above 12 kHz; the user picked this take of three.) |
| `hull_creak` | hull | 2 s (trim to ~1.3 s) | no | 1 | "A deep groaning creak of a steel submarine hull under crushing water pressure, slow stick-slip metal stress, low and ominous, one creak only, heard from inside." |
| `impact_thud` | hull | 1.5 s (trim to ~0.7 s) | no | 1 | "A small metal submarine hull bumping hard into underwater rock, a heavy dull thud with a short low metallic ring, heard from inside, no splash, no music." |
| `leak_hiss` | hull | 10 s | yes: crossfade 100 ms | 1 | "A thin jet of high-pressure seawater spraying through a pinhole leak inside a submarine, a narrow hard hiss with a fast flutter, constant, close." |
| `latcher_scrape` | hydrophone | 12.8 s (16 knock cycles) | yes: cut to a whole number of 0.8 s cycles starting on an event, crossfade | 3 | "A living creature clinging to a steel hull underwater, heard through a hydrophone: a soft heavy body dragging itself slowly, wet sucking and slurping, a rough tongue rasping on the metal in uneven strokes, small squelches, and a soft double thump like a slow heartbeat every 0.8 seconds, organic, alive and eerie." Negative: `music, melody, speech, human voice, singing, reverb, ambience, sandpaper, saw, tool, drill, machinery, engine, motor, electronic`. (Re-prompted 2026-12-17 as a body, not an object: the user found the creature takes "too mechanical", not clearly alive. The first prompt was "Something wet and alive scraping slowly and irregularly across a steel hull underwater …", seed 1. User pick of three.) |
| `listener_presence` | hydrophone | 16 s (four 4 s swells) | yes: cut to whole 4 s swells, crossfade | 2 | "An enormous living animal passing close by in deep water, heard through a hydrophone: slow, long, low moaning groans like a blue whale, each one swelling and fading over four seconds with a deep breathing pulse, low pitch between 100 and 250 Hz with a rough throaty edge, eerie and alive, no clicks." Negative: `music, melody, song, speech, human voice, singing, reverb, ambience, engine, machinery, motor, hum, drone, electronic, synthesizer`. (Re-prompted 2026-12-17 as a living voice: the user found the creature takes "too mechanical". User pick, Q247.) The first prompt was "An enormous presence moving through deep water, a sub-bass drone around 30 Hz …", seed 1. |
| `clatter_click` | hydrophone | 1 s (trim to ~0.1 s) | no | 4 | "One single short electronic sonar click from a small transponder underwater, a bright hollow metallic tick at a few kHz, like a tiny sonar blip, very short and dry, then silence, heard through a hydrophone." Negative: `music, speech, voices, reverb, ambience, footsteps, typing, clock, multiple clicks`. (Re-prompted after the user rejected the seed-1 take of the first prompt, "One sharp metallic click of a small object knocking underwater …", 0.5 s; the negatives steer away from several clicks.) |
| `condensation_drip` | hull | 10 s (cut one drop, ~0.3 s) | no | 4 | "Slow single water drops falling from a cold steel ceiling onto metal inside a cramped quiet submarine cabin, a few clear irregular drips with a tiny resonant plink, several seconds apart, close and dry, nothing else." Negative: `music, speech, voices, reverb, rain, stream, running water, ambience, splashing`. |
| `chatterer_click` | hydrophone | 2 s (cut one burst, ~0.25 s) | no | 1 | "A small swarm of living sea creatures chattering to each other underwater, a quick lively burst of chirpy squeaky clicks and tiny chirrups, like dolphins chittering or a group of small animals squeaking, uneven and playful, mid pitch, close, organic, then silence." Negative: `music, melody, speech, human voice, singing, reverb, ambience, ratchet, typing, clock, geiger counter, machine, electronic, static, bubbles, hiss`. (Prompted 2026-12-17 as voices, not clicks, after the first prompt, "A small swarm of tiny shrimp-like creatures snapping and clicking underwater …", gave takes the user found mechanical. User pick of three.) |
| `listener_kill` | hydrophone | 2 s (trim to ~1.8 s) | no | 1 | "A huge animal lunging and swallowing a swarm of small creatures deep underwater: a sudden rush of water, one heavy wet fleshy crunch and gulp with a short guttural grunt from a big throat, then a few tiny panicked squeaks scattering away and fading, organic and alive, muffled by water." Negative: `music, melody, speech, human voice, singing, reverb, ambience, metal, machinery, engine, explosion, splash at the surface, electronic`. (Re-prompted 2026-12-17 as a living voice: the user found the creature takes "too mechanical". User pick, Q247.) Equalised towards the fitted `listener_presence` (`fit-sounds.py`, `match`). |
| `listener_warning` | hydrophone | 3 s (trim to ~2.9 s) | no | 3 | "A huge living deep-sea animal warning an intruder underwater: four slow throaty knocking grunts made deep in its throat, like a walrus knocking or a giant fish drumming with its swim bladder, wet, guttural and fleshy, each one a little quieter and later than the last, low-mid pitch, unmistakably the voice of a living creature, muffled by water, then silence." Negative: `music, melody, speech, human voice, singing, reverb, ambience, wood, hammer, door, metal, machinery, engine, motor, drum kit, electronic`. (Re-prompted 2026-12-17 as a living voice: the user found the creature takes "too mechanical". User pick, Q247.) Equalised towards the fitted `listener_presence` (`fit-sounds.py`, `match`). |
| `air_drone` | hydrophone | 6 s | yes: cut to 5 whole seconds, crossfade | 11 | "An electric outboard motor running underwater, heard through a hydrophone: a steady nasal buzzing whirr at about three hundred hertz with a slow uneven propeller flutter four times a second, mechanical, close and dry." (Q326. A first prompt, "deep, heavy, uneven propeller churn", gave three takes with nearly all their energy under 60 Hz, which small speakers cannot play. Of three takes of this one, seed 11 has 87 % of its energy in 120–500 Hz.) |
| `siltback_rush` | hydrophone | 8 s | yes: cut to 3 whole seconds, crossfade | 1 | "A giant crocodile dragging its belly fast over coarse wet gravel, loud continuous scraping rush of pebbles and sand, with a low rattling guttural growl, close and muffled." Negative: `music, melody, speech, human voice, singing, engine, machinery, motor, electronic, hiss, white noise, rain`. (Q356. Picked by the user on 2027-01-02 from four takes. Four takes of earlier prompts, which spoke of silt, a low rush and a hydrophone, were near silence, plain hiss, or all under 120 Hz.) |

## Fitted files (P5-11)

What `scripts/fit-sounds.py` made of each approved take (all 48 kHz mono 16-bit, peak −1 dBFS; the game
re-normalises to −6 dBFS on load). One-shots start 2 ms before the onset and end in a raised-cosine fade; loops
are cut where the seam matches best and the 50–250 ms after the cut is crossfaded into the start (equal-gain
where the two sides correlate, equal-power otherwise). `audio::wav` tests check every shipped file: one-shots
start at once and end quietly, loops are whole cycles and wrap without a step or a loudness jump larger than
the loop's own.

The measured spectral centroid is not always where the sheet's band column puts it: the user approved the
takes by ear, so the files stand, and the band column still describes the synthesised fallback (checked by
the `audio::synth` tests). Departures are marked; the simulation bands (gameplay) do not change.

| File | Take | Kept | Length | Centroid (sheet) | Notes |
|---|---|---|---|---|---|
| `ping_tick` | seed 1 | 0.008 s on, 30 ms fade | 0.15 s | 1.5 kHz (2.6–4.5) **lower** | a 1.5 kHz beep, not a 3 kHz blip; foley level −20 dB (was −14) so the Tick stays the smallest ping |
| `ping_sweep` | seed 1 | from the start, its own decay | 0.62 s | 1.3 kHz (1.0–2.4) | |
| `clatter_launch` | seed 1 | 0.006 s on, 100 ms fade | 0.45 s | 224 Hz (40–300) | |
| `vent_hiss` | seed 2 (redo) | 0.244 s on | 2.0 s | 10.3 kHz (2.6–9) **higher** | the take holds steady; shaped to the sheet's "thins out": full for 0.3 s, then (1 − u)^1.5 to silence |
| `flood_rush` | seed 1 | 0.011 s on, 0.5 s fade ("easing off") | 2.0 s | 5.6 kHz (0.5–2) **higher** | brighter than the sheet's rush |
| `manipulator_whine` | seed 2 (redo) | 0.002 s on, 80 ms fade | 1.5 s | 520 Hz (0.7–2.4) **lower** | a low motor growl with a relay clunk, not a whine; re-taken 2026-12-17 because the seed-1 take sat almost wholly above 12 kHz (user pick of three) |
| `hull_creak` | seed 1 | 0.007 s on, 0.3 s fade | 1.6 s | 65 Hz (120–500) **lower** | a deep groan |
| `impact_thud` | seed 1 | 0.005 s on, 0.2 s fade | 0.8 s | 99 Hz (40–400) | |
| `clatter_click` | seed 4 (redo) | from the start, 30 ms fade | 0.12 s | 1.1 kHz (3.5–9) **lower** | a short 1 kHz sonar blip rather than a metallic click; still sparse and irregular (the sim spaces them) |
| `condensation_drip` | seed 4 (new) | the cleanest of the take's 7 drops (at 4.518 s, 43 dB over the noise), 0.12 s fade | 0.3 s | 1.4 kHz (0.8–2.5) | the foley varies each drop's pitch and level |
| `scrubber_hum` | seed 1 | 0.500–8.507 s, 100 ms equal-gain | 8.007 s | 133 Hz (50–400) | |
| `thruster_hum` | seed 1 | 0.500–8.510 s, 100 ms equal-gain | 8.010 s | 319 Hz (50–400) | |
| `cavitation` | seed 1 | 0.500–8.500 s, 100 ms equal-power | 8.000 s | 12.2 kHz (2.6–9) **higher** | |
| `pump_loop` | seed 1 | 1.750–7.752 s (cut in a rest), 50 ms equal-gain | 6.002 s | 1.8 kHz (120–500) **higher** | the take runs 1.5 s and rests 0.5 s, so the loop is three 2 s cycles; chug ~9 a second, not 4 |
| `leak_hiss` | seed 1 | 0.500–8.500 s, 100 ms equal-power | 8.000 s | 13.9 kHz (3–10) **higher** | hook only, never plays yet |
| `latcher_scrape` | seed 3 (alive) | 2.165–12.565 s (13 × 0.8 s), 100 ms equal-power | 10.4 s | 110 Hz (0.7–2.0 kHz) **much lower** | a soft body dragging, rasping and thumping, mostly 50–180 Hz; no steady 0.8 s double knock; picked by the user for sounding alive (2026-12-17). Low sounds are harder to place by ear, so the bearing test, which uses this sound, may be harder |
| `chatterer_click` | seed 1 (alive) | from the start, 30 ms fade | 0.28 s | 11.4 kHz (1.2–2.4) **much higher** | one chirpy squeak rather than nine snaps; 39% of its energy is above 12 kHz, so it is faint for listeners with high-frequency loss; picked by the user for sounding alive (2026-12-17) |
| `listener_presence` | seed 2 (alive) | 2.000–14.000 s (3 × 4 s), 250 ms equal-power | 12.0 s | 420 Hz (20–80) **much higher** | the Listener's voice (Q247): low throaty moans, 250–480 Hz, in place of the 30 Hz drone, which could not be heard under the thrusters; still inside the `Low` simulation band |
| `listener_warning` | seed 3 (alive), matched to the voice | 0.092 s on, 150 ms fade | 2.9 s | 420 Hz (120–400) | four even knocking grunts about 0.75 s apart, not widening; nearly as long as the 3 s repeat, so the call runs almost without a gap; EQ −0.4 dB at 500 Hz (already close to the voice) |
| `listener_kill` | seed 1 (alive), matched to the voice | 0.124 s on, 0.4 s fade | 1.8 s | 315 Hz (0.5–1.6 kHz) **lower** | a lunge and gulp, three times the sheet's 0.6 s; EQ +12 dB at 500 Hz, −12 dB at 60–125 Hz and 2 kHz towards the voice |
| `air_drone` | seed 11 | 0.400–5.420 s, 100 ms equal-gain | 5.02 s | 508 Hz (120–500), peak 250 Hz | a steady buzzing motor; not yet heard by the user |
| `siltback_rush` | seed 1 | 3.400–6.384 s, 100 ms equal-power | 2.98 s | 278 Hz (120–500) | a belly scraping over gravel, rough and uneven rather than the sheet's even patter; picked by the user (2027-01-02). Band-limited, evened out and its peaks turned down, so that it plays as loud as the placeholder did |

