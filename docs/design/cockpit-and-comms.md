# Cockpit frame and the comms screen (design direction, 2026-12-12)

Status: **built (Q270, 2026-12-18)**: the cockpit console with five instruments, click-to-focus, the slow-scan
comms picture of Moss and the palette. See "Built" at the end for what was decided and what is still open.
Raised by the user after the first `--dive`; the first sections are the original direction.

## The idea
The screen becomes a **cockpit console** in the spirit of mid-90s full-motion-video space sims: a framed
instrument panel with a small **video comms screen in the top-left**. The CRT sonar scope stays the dominant
element; the frame and the comms screen are secondary.

This takes the genre idea (a framed cockpit with a talking-head comms panel) and none of any specific game's
art, layout, characters or look. All art is original.

- **Tutorial:** Moss, the dive supervisor on the MV Ostrander (GDD 2), talks the player through the first
  dive on the comms screen: what a Tick is, the capacitor, the ambient sweep, the fathometer, trim.
- **Story later:** the same screen carries Moss and the crew. The GDD already gives it horror uses: comms
  degrade with depth and across thermoclines, and in act 3 Moss's voice becomes unreliable, and mimics copy
  comms fragments (GDD 7, 9; roadmap phase 9). A picture that freezes, tears, or shows the wrong thing is a
  strong tool for that.

## Constraints from the existing design
- **The link is acoustic** (GDD 2). A live video feed over an acoustic modem is not realistic. We are not
  letting realism get in the way, but the fiction suggests a **slow-scan** picture: low resolution, a frame
  every second or so, built line by line, with dropouts. That is cheaper to make than FMV, fits the CRT
  look, and degrades in interesting ways.
- **The PPI is round.** The scope's corners are already where the HUD panels sit (`hud/layout.rs`: NAV top
  left, LIFE top right, ALERTS, TRIM, SYSTEMS). The comms screen takes the top-left corner and NAV moves.
  The centre keep-out and the fathometer strip stay untouched.
- **Agent parity (ADR 0008).** What Moss says is perception data: a transcript line with its timing and
  degradation, in the observation. Picture and voice are presentation only. Agents get the same words a
  player can hear, with the same dropouts, and nothing more.
- **Q4** ("CRT only for the vertical slice") is relaxed by this: the frame is cockpit dressing around the
  CRT, not glancing away from it. Breakers and leak patches stay out of scope.

## Voice: text-to-speech
- The roadmap already plans "script in `assets/text/`, then placeholder voice (local TTS is fine), then final
  VO. Subtitles for everything." The user suggested Gradium's TTS for the voice.
- **Bake, don't stream.** Generate the lines offline with a script, keyed by line id and a hash of the text,
  into `assets/audio/comms/` (git-lfs). The game never calls a TTS service at run time: it must work offline,
  replays and headless runs must not depend on a network, and an API key must not ship with the game.
- **Licensing first.** Before any generated line is committed, check the provider's terms: commercial use
  of the output in a proprietary game, any rights to the voices used, and attribution. Record them in
  `assets/LICENSES.md` in the same commit (AGENTS.md licensing rule). If the terms don't allow it, a local
  permissively licensed TTS model is the fallback.
- Every line has subtitles, which are also what agents get.

## Decisions to make (one at a time)
1. **What the comms picture is:** slow-scan stills (a few portraits per character, built line by line, with
   degradation), an animated low-frame-rate portrait (blinks, a mouth driven by the voice's loudness), or
   full-motion video clips. Lead recommendation: slow-scan stills.
2. **How much cockpit frame:** a thin bezel and a few labelled panels around the CRT, a fuller instrument
   panel with screws, labels and lamps, or none (the comms screen floats over the corner).
3. **Where the portraits come from:** original commissioned art, art the user makes, or generated images.
   The licensing rule applies to each.
4. **Voice:** Gradium TTS baked offline (subject to its terms), a local TTS model as the placeholder, or text
   only until final VO.
5. **When:** reserve the corner and move NAV now (cheap, avoids rework), or do everything with P6-03 and the
   tutorial dive.

## Moss's voice: the local Qwen3-TTS server

Recorded 2026-12-18 from the project lead's instructions, for when the comms lines are baked. Nothing here is
scheduled yet. It settles decision 4 above (voice): a local model, baked offline; it replaces the Gradium idea and
the VoxCPM2 placeholder as the way lines are rendered.

Moss, the dive supervisor, has a locked voice, and a local server renders it. Use it to bake Moss's lines offline into `assets/audio/comms/`, as `cockpit-and-comms.md` says. Do not design a new voice or switch engines.

### What exists

- **Server:** `audiocpp-qwen3tts`, a systemd user unit on this machine (the EVO-X3), at `http://localhost:8121`. It is on demand and not enabled.
  - Start it with `systemctl --user start audiocpp-qwen3tts`.
  - Stop it with `systemctl --user stop audiocpp-qwen3tts` when you finish. Stop only a server you started.
  - It has no auth. Never expose it with `tailscale serve`, never bind it beyond localhost, and never call it from game code at runtime. It is a build-time tool.
- **Model:** Qwen3-TTS-12Hz-1.7B Base, Apache-2.0, voice cloning. The model id is `qwen3-clone`. The server also lists `qwen3-design` and `qwen3-custom`, but do not use them for Moss. They take emotion instructions but lose his identity, and none of the stock voices is Scottish.
- **Voices:** Moss is cloned from his locked VoxCPM2 take (Scottish, VoxCPM2 `design` seed 2, saved 2026-12-18). Each emotion is a separate voice name, cloned from an acted reference take:

  | Voice name | Use |
  |---|---|
  | `moss` | default, neutral |
  | `moss_neutral` | neutral |
  | `moss_whisper` | whispered |
  | `moss_alarm` | alarmed |
  | `moss_urgent` | urgent, clipped, controlled fear |
  | `moss_weary` | weary |
  | `moss_relieved` | relieved |
  | `moss_panicked` | panicked, near shouting |
  | `moss_too_calm` | unnervingly calm |
  | `moss_enticing` | soft, coaxing (for the mimic) |

  You pick the emotion by choosing the voice name. You cannot pass an instruction to the clone model.
- **Voice files:** `~/.local/share/qwen3tts/voices/`, with `<name>.wav` and a `prompt_text` file holding the transcript for each. Do not edit or overwrite them. If a voice needs a re-take, tell the operator.

### How to call it

```bash
curl -s --max-time 300 localhost:8121/v1/audio/speech \
  -H 'Content-Type: application/json' \
  -d '{"model":"qwen3-clone","voice":"moss_urgent","input":"Contact, bearing zero five nine. Do not ping.","response_format":"wav"}' \
  -o line.wav
```

- Output is 16-bit mono WAV at 24 kHz.
- The first request loads the model, so allow extra time. After that a short clip takes about 12-15 s. The box may be busy, so run requests one at a time.
- The model unloads itself after 15 min idle.

### Rules for good lines

- **Render one sentence or short phrase per request.** Join them yourself with a chosen silence, such as 250-400 ms between sentences and longer after a pause. Long inputs drift more.
- **Spell out numbers and callsigns as they should be spoken.** Write "zero five nine", not "059".
- **Match the voice to the beat.** Use `moss_panicked` sparingly. It was the weakest clone on the crude timbre check.
- **A line that asks the pilot to go quiet is whispered with urgency** (the lead, 2026-12-20, Q296): `moss_whisper`, pauses of a quarter second or less. That is the Listener's warning, the strike and the Latcher today, and any such line written later. Moss does not speak aloud over a hunting creature.
- **Render each emotion variant of a line separately** if the script needs both.
- **Check by ear.** The box has no speech recogniser, so no one has verified pronunciation automatically. The operator confirmed that the voices sound right and keep the Scottish accent. If a line mispronounces a word or drops the accent, re-render it, or respell the word phonetically. If that fails, tell the operator.
- **Keep the same voice name for the same emotion** across the whole game. Do not mix `moss` and `moss_neutral` for one register.
- **Normalise loudness across all baked lines** in your own pipeline. The server does not.

### Licence record (for `assets/LICENSES.md`)

You write the row. Facts to cite:
- Generator: Qwen3-TTS-12Hz-1.7B-Base, Apache-2.0, run locally through audio.cpp.
- Reference takes: generated with VoxCPM2 (Apache-2.0) from a designed voice (a text description, no real person's voice), also run locally.
- No NC-licensed audio is involved.

### Boundaries

- Do not edit anything in the `halo-prep` repo. The server and voices belong to it.
- Do not start any other model server on this box without asking the operator.
- Do not copy the voice files into Pinger's repo. Only the baked lines go in.
- Commit the rendered lines and a small script or manifest that lists each line's text and voice name, so the lines can be re-rendered later. Do not commit this prompt's server details as game code.

## Built (Q270, 2026-12-18)

The user's decisions of 2026-12-18 (mockup `out/ui-mockup-2026-12-18/mockup.png`) and how they were built:

1. **Colours are the mockup's**: cyan-teal screens on deep navy glass, contacts and highlights yellow, cautions
   amber, danger red, OK lamps green, gunmetal panels with pale engraved labels. All in `assets/tuning/palette.ron`
   (hot-reloaded, validated for contrast, not hashed: Q271, Q276).
2. **Click an instrument to focus it**: it takes 80 % of the width; the other four stay live as tiles in a column
   with a CONSOLE tile. The view is the command `PilotAction::Focus`, recorded and replayed (Q272); keys `3`
   (cycle, also pad East), `4`-`8`, `0`, `Esc` back (Q273).
3. **Drawn by the game**: a backdrop shader draws the panels, bevels, screws, bezels, glass and title plates from
   the layout's rects at the target's resolution; no image files, sharp at any size (`console::backdrop`).
4. **Comms is a slow-scan portrait of Moss** (`assets/art/comms/moss.png`): built line by line every 6 s,
   torn by a weak link, frozen and rolling with static when the link is down (Q275).

Layout (Q270): the annunciator strip across the top (cargo, prompt, every alarm in words, the warning lamps: Q274;
a prompt that asks for the arm is a lit lamp naming its key, `RECORDER IN REACH - PRESS E`, and the same words
stand under the sub on the focused scope: Q290),
COMMS - COMMAND SHIP and TRIM / CO2 / LIFE SUPPORT above, BTR DISPLAY, SONAR and FATHOMETER below. Only controls
that show real state are drawn: the mockup's knobs, frequency, volume, encrypt lamp, preset buttons and
depth-history chart are left out. Where it is drawn: the window and replay exports (Q277);
`--export-player-view` exports the player's screen (Q278).

Round 2 (the user's and the lead's critique of the first pictures, 2026-12-18):

- **Axes**: the BTR names its axes (TIME down the left, `NOW` at the top, then `10 S`, `20 S`, ... over the
  record's real span; BEARING along the bottom, 180 at both edges, a label and tick every 45 degrees). The
  fathometer has its depths and ticks in a gutter of their own, names its parts (`PAST`, `NOW`, `AHEAD 156°`),
  gives the past seconds ago and the ahead part metres ahead, and labels the rated depth, Moss's leg depth and
  the layers on the right, with ticks and without overlaps (`console::axes`). The sonar's bearing numerals,
  ring labels (now `50 M`, ...) and range are larger and follow the palette.
- **Proportions**: the BTR is narrower (20-28 % of the bottom row); the sonar takes the width.
- **Focus views** are laid out for their size: the scope square at the left with a key beside it; the BTR and
  fathometer with larger lettering, finer ticks and a key. The tiles show each instrument filling its tile in a
  simple form (scope or strip or portrait with three readouts, the six gauges with labels); the CONSOLE tile is
  a map of the console with the focused instrument's place lit and `< BACK TO CONSOLE`.
- **Panels**: an engraved groove and a lit top bevel, an inner shadow on the glass, a glint on lit lamps.
- **Text floor**: nothing smaller than 14 px at 1080p or 11 px at 720p (tested for every drawn text).
- **Calmer fathometer**: fainter layer tints and rock hatching.

Still open (for the user's eye): the proportions and colours by play, the Moss portrait's other expressions, Moss's
voice on the comms panel, and whether the slow-scan picture should fade with depth (Q259's open door).



## Moss speaks (2026-12-18)

The user asked for the Moss clips in the game; the story comes only from the recordings and Moss
(`docs/design/story-draft.md`). Built: six voiced lines on perceived triggers (Q280-Q283;
`assets/text/moss_lines.ron`, `perception::moss`), each a baked Qwen3-TTS take on the cabin speaker, a
subtitle in place of the leg call, and, where baked, an EchoMimicV3 talking-head clip in the slow-scan picture
(`console::clips`). Tools and licences: `scripts/moss/README.md`.

**After the lead's first dive (2026-12-19):** eight more lines, so the air is a clock and the hull a worry
(Q285, Q286, P6-03): half air, the air alarm, the air going critical, the battery alarm, no headway toward the
called leg for 75 s ("You're going in circles"), any bump into rock, a fault lamp lit by a hard hit (Q286), and docking at the buoy. All read only
the gauges, the impact lamp, the called leg and the dock, as the pilot sees them. Between lines Moss is not a
still: one of four silent idle loops (breathing, small head moves and blinks: EchoMimic is audio-driven, so the
prompted gestures did not come through) plays
every 30-90 s (Q287, `moss_lines.ron` `idle`), picked from the dive's ticks, so a replay shows the same.

**After the lead's watch of the demo dive (2026-12-20):** "You'll hole her" was an odd phrase said far too
often. A bump now has ten remarks in three moods (Q295): long and dry while the hull is sound (70 % and
above: "I remind you that damages will be docked from your pay."), short as it takes damage ("Dammit,
pilot!"), shortest as it fails (below 40 %: "Shit!"). Mild profanity is fine; keep it PG-13. Of a trigger's
lines the one said longest ago goes first, and the cool-off (60, 45 and 30 s by mood) counts from the last
remark on a bump, whichever it was. The three lines that ask for quiet are whispered (Q296, see the rules
above).

## Closing in (Q288)

As the dive worsens, the sub feels claustrophobic — the screen closes in, the picture dims, the glass
frosts, the pilot's own breath grows loud, and the hull creaks from damage. Every effect is presentation
only: it reads the cockpit gauges and never touches gameplay state or the checksum. Flicker is never
raised (photosensitivity, review B6), and the effects follow the player's video settings the way the death
look does.

| Effect | Driven by | Tunable (`assets/tuning/squeeze.ron`) |
|---|---|---|
| Vignette closing | CO2 and oxygen gauges, the worse of the two (Q289) | `co2_start_pct` 1.0 → the CO2 failure level (5 % by default), and `o2_start_pct` 30 % (the oxygen warning) → the oxygen failure level (0 %); the vignette intensity ramps from the normal value toward the death fade's `fade_vignette` (6.0 in `flow.ron`), blending continuously so the death sequence never jumps |
| The cockpit closing in (Q297) | The same closing as the scope's vignette | In the cockpit the scope is one screen among five, so the scope's vignette alone went unnoticed (the lead's watch of a dive lost to oxygen, 2026-12-20: the picture's edges were as bright at 1 % oxygen as at 92 %). A black rim with a clear middle is drawn over the whole console (`console/vignette.rs`, one UI image above every instrument). It starts `cockpit_vignette_open` 1.8 times the size of the view and shrinks to the view itself at failure while its darkness rises to `cockpit_vignette` 0.9, so it moves in as it darkens: at the oxygen critical alarm the corners are about 45 % dark, just before the end the edges are nearly black. The middle third of the view stays clear throughout. 0 for `cockpit_vignette` switches it off |
| Battery dimming | Battery gauge | Below `battery_dim_start_pct` 40 % the picture brightness drops smoothly, reaching `battery_dim_min` 0.6 of normal at 0 % (phosphor gains, graticule, glow and sub mark all dim together) |
| Condensation mist | Cabin thermometer | Below `condensation_cold_temp_c` 8 °C (the temperature warning) a soft noisy fog creeps in from the screen border, at full strength `condensation_strength` 0.5 at `condensation_crit_temp_c` 4 °C (the critical alarm), the noise scale `condensation_noise_scale` 30 cells and the reach `condensation_reach` 0.25 of the screen; drawn in the CRT composite shader |
| Pilot's breath | CO2 and oxygen gauges, the worse of the two (Q289: on the lead's second dive the scrubber held CO2 at its baseline while the oxygen ran out, and the breath stayed silent) | Oxygen stress: 0 at and above `breath_o2_start_pct` 50 %, `breath_o2_warning` 0.3 at the oxygen warning (30 %), `breath_o2_critical` 0.6 at critical (15 %), 1 at failure, so on the 20-minute air clock the calm loop comes in from about 10:40, heavy from 14:30 and laboured for the last two minutes. Three recorded loops on the hull bus (`breath_calm`, `breath_heavy`, `breath_laboured`: MOSS-SoundEffect takes the lead picked, 2026-12-19), crossfaded with equal power as stress rises from 0 at `breath_calm_co2_pct` 0.5 % to 1 at CO2 failure: calm fades in over 0.05–0.15 at −15 dB, hands to heavy over 0.35–0.5 (−6 dB), heavy to laboured over 0.7–0.85 (−4 dB); while breathing that is about 9, 3 and −5 dB against the cabin hum. Played at their own speed (a sped-up breath stops sounding like one). The pilot's own breath, never an emission creatures can hear |
| Damage creaks | Hull gauge | Below `creak_damage_start_pct` 70 % hull integrity the existing hull creak foley also fires from structural damage, the rate rising from `creak_damage_slow_hz` 0.05 Hz at the threshold to `creak_damage_fast_hz` 0.6 Hz at 0 % hull; audio only, no water emission (creatures do not hear these extra creaks) |

All calculations are in `crates/pinger/src/squeeze.rs` (`SqueezeTuning`, `Squeeze`). The CRT tuning is
bent in `crt/mod.rs`'s `update_crt` (squeeze runs before the death sequence); the breath loops' levels
and crossfade points are `breath` in `assets/audio/foley.ron` (`BreathTuning`); the damage creak clock is in `audio/foley.rs`
(`DamageCreakClock`). The condensation shader is in `assets/shaders/crt_composite.wgsl`, driven by the
`condensation_strength` uniform field in `CrtParams` (now 224 bytes).
