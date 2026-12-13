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
| **Pulse** `ping.pulse` (file `ping_pulse`) | `Low`, centroid 250–500 Hz: a 420 Hz ring with partials at 211 and 853 Hz | One ring, 1.6 s, decaying over ~0.45 s | A deep "bwongg" that hangs |
| **Charge launch** `clatter.launch` (file `clatter_launch`) | `Low`, centroid 40–300 Hz: a thunk falling 125 → 55 Hz | One thunk, 0.4 s | A muffled "thoomp" in the hull |

An empty sonar's refusal (the "dry click", P2-17) has no sound yet.

## Hull foley (hull bus, P5-02)

Each plays while its self cue lasts (loops) or once per cue (one-shots).
Levels and curves: `assets/audio/foley.ron` (Q120).

| Self cue | File | Band (centroid) | Cadence and rhythm | Driven by |
|---|---|---|---|---|
| `scrubber` | `scrubber_hum` | `Low`, 50–400 Hz: 60 Hz mains hum and harmonics, fan rumble | Steady loop | Running |
| `heater` | `heater_tick` | `High`, 2.6–8 kHz: dry element and relay ticks, a faint sizzle | About 3 ticks a second, unevenly spaced | Running |
| `thrusters` | `thruster_hum` | `Low`, 50–400 Hz: a 90 Hz motor with harmonics, beating at the 15 Hz blade rate | Steady loop | Powered; pitch ×0.8 → ×1.3 and level +10 dB with \|throttle\| |
| `cavitation` | `cavitation` | `High`, 2.6–9 kHz: crackle of collapsing bubbles over a fizz | Dense random crackle, ~150 pops a second | Cavitating |
| `pump` | `pump_loop` | `Low`, 120–500 Hz: a 180 Hz whine under a piston chug | Chug 4 times a second | Pumps moving water |
| `vent_hiss` | `vent_hiss` | `High`, 2.6–9 kHz: compressed air venting | One 2 s hiss, hard attack, thinning out | Each blow |
| `flood` | `flood_rush` | `Mid`, 0.5–2 kHz: water rushing in, with gurgles | One 2 s rush, swelling and ebbing, ~20 gurgles a second | Each flood |
| `manipulator` | `manipulator_whine` | `Mid`, 0.7–2.4 kHz: a servo whine, 950 → 1400 → 950 Hz, gear buzz | One 1.5 s stroke, a relay click at each end | Each use of the arm |
| `hull_creak` | `hull_creak` | `Low`, 120–500 Hz: a stick-slip groan rung at 240 and 410 Hz | One 1.3 s groan per creak. Creaks come every 8 s just past the rating, down to every 1.5 s at 25 % over | Depth past the rating: rate (noise model), pitch ×0.85 → ×1.5 and level +11 dB (foley) |
| `impact` | `impact_thud` | `Low`, 40–400 Hz: a 70 → 45 Hz body, a thump, a faint 520 Hz ring | One 0.7 s thud per impact | Each impact |
| (none yet) | `leak_hiss` | `High`, 3–10 kHz: a narrow, hard jet with a flutter | Steady loop | **Hook only**: no leak model yet (Q120) |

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
bank loads, the bus it plays on, the length to generate (at most 30 s), and
the prompt.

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

| File | Bus | Length | Loop | Prompt |
|---|---|---|---|---|
| `test_tone` | hull | 0.8 s | no | *Keep synthesised.* (calibration tone, 440 Hz sine) |
| `ping_tick` | hull | 0.5 s (trim to ~0.15 s) | no | "A single short bright electronic sonar blip at about 3 kHz, very short and dry, like a tiny metal tick through a submarine hull, quick decay, no echo." |
| `ping_sweep` | hull | 1 s (trim to ~0.6 s) | no | "A single sonar chirp sweeping quickly downward in pitch from high to mid, a clean electronic 'peeew' about half a second long, heard from inside a small metal submarine, dry." |
| `ping_pulse` | hull | 2 s | no | "One deep powerful sonar ping, a low resonant metallic 'bwong' that rings and slowly decays over a second and a half, heard from inside a small submarine hull, no music." |
| `clatter_launch` | hull | 1 s (trim to ~0.4 s) | no | "A muffled heavy thunk of a small canister being launched from a tube on a submarine hull, low and dull, short, felt through steel, no explosion." |
| `scrubber_hum` | hull | 10 s | yes: cut to whole seconds, crossfade | "Steady low electrical hum of a CO2 scrubber fan inside a cramped submarine, 60 Hz mains hum with a soft fan rumble, constant, no changes, close and dry." |
| `heater_tick` | hull | 10 s | yes: crossfade 50 ms between ticks | "Small electric heater element ticking and clicking as it warms up in a tiny metal cabin, sparse dry ticks about three per second, unevenly spaced, faint sizzle, quiet, close." |
| `thruster_hum` | hull | 10 s | yes: cut to whole seconds, crossfade | "Constant electric motor hum of a small submarine thruster heard from inside the hull, low 90 Hz drone with harmonics, a steady propeller beat, water rush, no revving, no changes." |
| `cavitation` | hull | 10 s | yes: crossfade 100 ms | "Dense crackling and fizzing of propeller cavitation, bubbles collapsing against a submarine propeller, bright random crackle like frying, steady, heard through the hull." |
| `pump_loop` | hull | 8 s | yes: cut to whole seconds (4 strokes each), crossfade | "A ballast water pump running inside a small submarine, an electric motor whine with a rhythmic piston chug four times per second, mechanical and steady, close." |
| `vent_hiss` | hull | 3 s (trim to ~2 s) | no | "Compressed air blasting out of a ballast tank valve on a submarine, a sudden hard hiss that thins out and fades over two seconds, heard from inside the hull, no voices." |
| `flood_rush` | hull | 3 s (trim to ~2 s) | no | "Seawater rushing into a submarine ballast tank through an open valve, a loud gushing rush with bubbling and gurgling, swelling then easing off over two seconds, heard through the hull." |
| `manipulator_whine` | hull | 2 s (trim to ~1.5 s) | no | "A small robotic arm servo motor moving, a mechanical whine that rises in pitch and falls back, gear buzz, a relay click at the start and end, inside a small submarine." |
| `hull_creak` | hull | 2 s (trim to ~1.3 s) | no | "A deep groaning creak of a steel submarine hull under crushing water pressure, slow stick-slip metal stress, low and ominous, one creak only, heard from inside." |
| `impact_thud` | hull | 1.5 s (trim to ~0.7 s) | no | "A small metal submarine hull bumping hard into underwater rock, a heavy dull thud with a short low metallic ring, heard from inside, no splash, no music." |
| `leak_hiss` | hull | 10 s | yes: crossfade 100 ms | "A thin jet of high-pressure seawater spraying through a pinhole leak inside a submarine, a narrow hard hiss with a fast flutter, constant, close." |
| `latcher_scrape` | hydrophone | 12.8 s (16 knock cycles) | yes: cut to a whole number of 0.8 s cycles starting on a knock, crossfade only the scrape | "Something wet and alive scraping slowly and irregularly across a steel hull underwater, gritty uneven scratching strokes of different lengths, with a low muffled double knock 'tk-tk' repeating steadily every 0.8 seconds like a slow heartbeat, heard through a hydrophone, eerie, no music." |
| `listener_presence` | hydrophone | 16 s (four 4 s swells) | yes: cut to whole 4 s swells, crossfade | "An enormous presence moving through deep water, a sub-bass drone around 30 Hz that throbs and beats slowly and swells and fades every four seconds, felt more than heard, no clicks, no melody, heard through a hydrophone." |
| `clatter_click` | hydrophone | 0.5 s (trim to ~0.1 s) | no | "One sharp metallic click of a small object knocking underwater, bright and ringing at a few kHz, very short, dry, like a coin tapped on steel heard through a hydrophone." |
