# Phase 5: Dual-bus spatial audio (GDD M5)

Goal: listening is a skill. Internal hull sounds are dry and close. External
sounds are spatialised (HRTF), occluded and muffled by thermoclines, and
each creature has a learnable signature.

**Agent gate (ADR 0008):** audio/perception parity (P5-10). Every external sound the HydrophoneBus plays
corresponds to a `HeardCue` in the agent observation, and vice versa, so agents and humans hear the same game.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P5-01 | bevy_seedling integration; HullBus + HydrophoneBus + master | P0-05 | F | done (6a65335) |
| P5-02 | Internal hull foley driven by vessel state | P5-01, P2-08 | F | done (641d756) |
| P5-03 | External emitters: HRTF, distance, occlusion low-pass, arrival delay | P5-01, P3-01 | F | done (d0b04cf) |
| P5-04 | Thermocline crossing effect (audio + CRT static) | P5-03, P1-07 | F | done (4615d9a) |
| P5-05 | Creature signatures + signature sheet | P5-03, P3-05, P3-06 | F | done (641d756) |
| P5-06 | Accessibility bearing ring (reduced precision) | P3-01, P2-12 | F | done (7bca61e) |
| P5-07 | Haptics (gamepad rumble) | P2-13 | F | done (4615d9a), removed with the gamepad (Q330) |
| P5-08 | Audio scheduling tests | P5-03 | F | done (d0b04cf) |
| P5-09 | Asset licence ledger + placeholder sound pass | P5-01 | F | done (6a65335) |
| P5-10 | Audio/perception parity test | P5-03, P3-10 | G | done (d0b04cf) |
| P5-11 | Fit the approved MOSS-SoundEffect sounds; condensation-drip foley | P5-09, P5-05, P5-02 | F | done (1cfab51) |

---

### P5-01 · Seedling integration
- **Paths:** `crates/pinger/src/audio/`, enable `bevy_seedling` features `hrtf, ogg, wav, cpal, reflect`
- **Spec:** ADR 0007. Two buses feed the master: `HullBus` (dry) and `HydrophoneBus` (external). Volumes come from
  settings. With no audio device (CI or headless), the plugin must degrade to a no-op without panicking.
- **Acceptance:** a test tone plays on each bus, and the headless tests still pass.

### P5-02 · Hull foley
- **Spec:** Loops or procedural nodes for the scrubber hum, heater ticks, pumps, vent hiss, manipulator whine,
  hull creaks (rate and pitch rise with depth stress) and leak hiss. Parameters are driven by the vessel state every frame.
- **Acceptance:** each sound starts and stops with its system. Creaks audibly intensify past the rated depth.

### P5-03 · External emitters
- **Spec:** The audio plugin renders `HeardCue`s (P3-10), not raw emissions (ADR 0008 R3). Each cue
  (creatures, decoys, echoes of the sub's own pings) becomes a spatial sampler in the `HydrophoneBus`, with HRTF, distance gain consistent with the ledger TL, a per-emitter low-pass whose
  cutoff falls with occlusion and thermocline crossings, and playback **delayed by the arrival time** (ADR 0004).
  The listener orientation is the sub's heading.
- **Acceptance:** a blindfold test: a tester identifies the bearing of a looping contact within ±30° in ≥ 80 % of trials.
- **Built:** `crates/pinger/src/audio/cue_voice.rs` (the pure cue → voice mapping, `CueAudioTuning`,
  `assets/tuning/cue_audio.ron`) and `crates/pinger/src/audio/hydrophone.rs` (`render_cues`, `FixedPostUpdate`, once per
  tick). Each world (non-self) cue gets one sampler in the `HydrophonePool`, started on its `onset_tick` (already the
  arrival tick, so `r / c` late): gain from the received level against a reference (`(level − 120) · 0.75`, clamped −48…−6 dB, so
  the ledger's TL shows without recomputing distance), the HRTF's own low-pass at
  `20480 Hz · 2^(−muffle_db / 5)`, and a unit offset from the bearing relative to the HUD compass, re-aimed every tick.
  Self cues are never voiced here: every one is P5-02's hull foley (Q118, Q116), so nothing plays twice. Continuous signatures loop, follow their cue and stop on the tick it ends; one-shots play once; leaving
  the dive stops everything. New `HeardCue::muffle_db` (occlusion + thermocline loss, whole dB; also in the agent protocol,
  schema regenerated) and `perception::hearing::signature_kind`. **No echo cues exist** (the hydrophone hears no wall
  returns), so none are voiced (Q117). Decisions: Q113–Q117. **The blindfold acceptance needs a human:**
  `cargo run -- --audio-bearing-test` (`audio/bearing_test.rs`, title screen, ← / → and Space, 10 trials scored against
  ±30° / 80 %), protocol `docs/playtests/p5-bearing-test.md`; not yet run. Tests: `cue_voice`, `bearing_test` and
  `hearing` unit tests, `tests/audio_scheduling.rs` (P5-08), `tests/audio_parity.rs` (P5-10), `tests/audio.rs` (the flags, and the bearing-test aid offline).

### P5-04 · Thermocline crossing
- **Spec:** As the sub crosses a thermocline: a steep low-pass sweep on the HydrophoneBus (about 0.5 s), a burst of
  CRT static (respecting the flicker setting), and a brief comms dropout hook (used by P6-03).
- **Acceptance:** it is noticeable but not jarring, and it is tunable.
- **Built:** `crates/pinger/src/perception/thermocline.rs`: the crossing as perception data, from the sub's depth
  against the `CurrentSector`'s layers (test sector or generated), counted `hysteresis_m` (0.25 m) past a layer so a
  hovering sub does not chatter: a `ThermoclineCrossed { tick, direction, depth_m }` message, the
  `ThermoclineObservation` (last crossing, count; hashed) and the **comms dropout hook** `CommsDropout { from_tick,
  until_tick }` (2 s) for P6-03. Agents get a `thermocline_crossed` game event (protocol + schema; Q128).
  `crates/pinger/src/audio/thermocline.rs`: a 4-pole SVF low-pass (Firewheel's `SvfNode`, via Firewheel's own
  `svf_node` feature) between the hydrophone bus and the master, wide open at rest; after a crossing its cutoff dives
  20 kHz → 300 Hz in 0.12 s and reopens by 0.5 s, once per tick (Q129). `crates/pinger/src/crt/static_burst.rs`: the
  noise floor +0.18 (capped 0.25) and the picture −15 % under a smooth 0.6 s envelope, flicker never touched, scaled
  by the new `video.static` setting (Q130). All numbers in `assets/tuning/thermocline_fx.ron` (a tunable). Tests:
  unit tests in the three modules; `tests/thermocline.rs`: down and up through the test sector's layer (message,
  observation, agent event, dropout window), a generated sector's own layer, determinism, the sweep on the offline
  audio graph (the node in the graph, its cutoff tick by tick, a 440 Hz tone on the hydrophone bus 15 dB down at the
  dip and back after), and `gpu_the_static_burst_is_capped_and_follows_the_setting` (the composite uniform per tick,
  and a frame at the peak).

### P5-05 · Creature signatures
- **Paths:** `docs/design/signatures.md`
- **Spec:** Latcher: an irregular wet scrape plus a low tick cadence. Listener: a sub-bass presence felt more than
  heard, rising when near. Each signature is defined by a cadence, a frequency band and a rhythm, written up in a
  "signature sheet" so recorders (phase 9) can teach them.
- **Acceptance:** testers can tell the two apart blind after one exposure.

### P5-06 · Bearing ring
- **Spec:** An optional ring around the sub showing loud passive contacts as arcs quantised to 30°, with intensity
  by received level. It renders `HeardCue`s (P3-10), what the **sub** hears, not true positions. Off by default.
- **Acceptance:** it shows the same contacts a hearing player would hear, no more.
- **Built:** `crates/pinger/src/perception/bearing.rs` (`BearingRing`, `SweepSmear`: headless data stepped
  each fixed tick from the hydrophone's active cues), `crates/pinger/src/crt/bearing.rs` + `assets/shaders/crt_composite.wgsl`
  (binding 5: arcs and streaks as green phosphor, by `max`), `crates/pinger/src/settings.rs` (the first player
  setting, `access.bearing_ring`, applied from `UiCommand::SetSetting` in `FixedUpdate`; key `H`),
  `assets/tuning/bearing_ring.ron`. Arcs just inside the PPI rim, 12 × 30°, intensity by received level, fading
  over 3 s; self cues never light it; off by default (Q93, Q94). Also the heard-bearing smear on the passive
  sweep (P3-10 note, Q95). Tests: `perception::bearing` unit tests, `tests/bearing_ring.rs` (headless, and
  `gpu_the_scope_draws_the_ring_and_smear_faintly_where_heard`).

### P5-07 · Haptics
- **Spec:** Rumble (via gilrs, through Bevy) on impacts, ballast blows and Listener proximity (low-frequency pulse). Toggle in settings.
- **Built:** `crates/pinger/src/haptics.rs` (replaces P2-13's `rumble_on_impact` stub): `HapticsPlanner::plan`, a
  pure mapping from perception to rumble requests, sent by `rumble` to every connected gamepad through Bevy's
  `GamepadRumbleRequest` (bevy_gilrs). Impacts from the `ImpactObservation` (ram: strong motor; scrape: weak motor;
  by speed, `impact.ron`), blows from the `vent_hiss` self cue, and the Listener as a low pulse on the strong motor
  from the heard `listener.presence` cue's **level only** (65 → 100 dB: 0.12 every 1.6 s → 0.6 every 0.7 s), never the
  true distance. Settings `haptics.enabled` (on) and `haptics.intensity` (0–1) through `SetSetting` (`settings.rs`).
  `HapticsPlugin` is added only with the human input (windowed, not replays). Numbers in `assets/tuning/haptics.ron`
  (Q131). Tests: planner unit tests (impacts, blows, the pulse by level only, the settings), `tests/haptics.rs` (requests
  per gamepad, none without one, the settings by command, no haptics or audio in headless runs or agent sessions).

### P5-08 · Audio scheduling tests
- **Spec:** Pure tests of the emission → (delay, gain, cutoff) mapping. No audio device is needed.
- **Built:** `crates/pinger/tests/audio_scheduling.rs`: emissions go through `SoundsInFlight`, the ledger and
  `HearingState` (the game's own code, no app, no device), and the cues through `CueVoice::of`. Checked: a voice starts on
  the first tick ending at or after `t + r / c` (twice the range or half the speed, twice the delay); the gain follows the
  received level (dB for dB at slope 1, clamped, monotonic); the cutoff falls with rock and with each thermocline crossing,
  open water leaves it open; the HRTF direction turns with the heading; self cues (pings, machinery, the launch thunk) get
  no voice (hull foley's), the Listener's presence loops, a clatter click is a one-shot.

### P5-09 · Licences & placeholder sounds
- **Paths:** `assets/LICENSES.md`, `assets/audio/`
- **Spec:** Every audio file has a row (source, licence, author, modifications). Allowed licences are set by the
  policy in `assets/LICENSES.md`: CC0, public domain, CC-BY, OFL. Prefer CC0 or self-made. NOAA recordings are
  generally US public domain, but check each one. Verify the terms of the IRCAM HRIR data embedded in
  `firewheel-ircam-hrtf` (the crate's code is MIT/Apache). If they are incompatible, replace it (ADR 0007).
  Binary files go through git-lfs automatically (P0-03).

### P5-10 · Audio/perception parity
- **Depends:** P5-03, P3-10
- **Paths:** `crates/pinger/tests/audio_parity.rs`
- **Spec:** Run a scripted dive in `windowed`-equivalent mode with a null audio backend that records every
  sampler start (cue id, time). Compare it with the `HeardCue` stream from the same run. Hull-bus foley
  (P5-02) is compared with the `self` cues.
- **Acceptance:** a 1:1 match (allowing for arrival-delay alignment of ±1 tick).
- **Built:** `crates/pinger/tests/audio_parity.rs`. The headless sim plus the real `PingerAudioPlugin` on the offline
  backend, rendered a tick of audio per tick; an observer records every tagged sampler as it spawns (cue id, tick, pool,
  entity), generic over the tag (`CueTagged`, now `VoiceOf`). The dive (`test_sector`, chamber B, seed 1, 20 s): the sub
  idles with a Listener 46 m away and a Latcher below it, pings a Pulse with a decoy throw, a Tick and a Sweep; the run
  hears the three pings, the launch thunk, a Latcher scrape, the Listener's presence, clatter clicks and impacts
  (asserted). Result: **1:1** both ways, hydrophone samplers ↔ world cues, each started within ±1 tick of its cue's onset
  (all on it), all in the `HydrophonePool`, no self cue among them and none on the hull bus; every voice assigned a
  sampler that tick, the hydrophone bus audible after its voices, no loop outliving its cue; and the checksums with audio
  equal those without (audio never feeds back). **Hull side (lead, after the P5-02 merge):** `FoleyVoice` is
  `CueTagged` too, and `assert_one_to_one("hull", .., self cues, Pool::Hull)` passes: every self cue (pings, the launch
  thunk, machinery) has exactly one foley sampler in the `HullPool` within ±1 tick, and back.

### P5-11 · MOSS sounds and condensation drips
- **Depends:** P5-09, P5-05, P5-02
- **Paths:** `assets/audio/*.wav`, `assets/audio/foley.ron`, `assets/LICENSES.md`, `scripts/fit-sounds.py`,
  `crates/pinger/src/audio/{synth,foley,wav}.rs`, `docs/design/signatures.md`
- **Spec:** fit the 19 MOSS-SoundEffect takes the user approved (2026-12-13; 15 seed-1 takes of the sheet's
  prompts, three re-prompted ones and a new drip) into `assets/audio/<name>.wav`, reproducibly: one-shots trimmed to
  the sheet, loops seamless. Add a condensation-drip hull sound driven by the perceived cabin temperature and a leak,
  presentation only (Q140).
- **Acceptance:** every file has a licence row; loops wrap without a seam (tested); drips: none when warm and dry, more
  when colder, more with a leak, no foley headless, replays and checksums unchanged (tested).
- **Built:** `scripts/fit-sounds.py` (numpy) turns the raw takes into the shipped files: onset trims and fades for
  one-shots, best-matching cuts with a 50–250 ms crossfade for loops (whole seconds, pump cycles, 0.8 s Latcher cycles,
  4 s Listener swells), the cleanest single drop of the drip take; lengths and loop points are in the signature sheet's
  "Fitted files" table, which also lists where a take departs from the sheet's bands (Q141). `audio::wav`'s
  `shipped_files_fit_the_sheet` checks every shipped file (decodes, one-shots start at once and end quietly, loops are
  whole cycles with no wrap step and no loudness jump beyond the loop's own). `Sound::CondensationDrip` (synth
  fallback: a rising 1.1 → 1.9 kHz plink) plays on the hull bus with `cue_id: None`; `DripTuning` (`drip` in
  `foley.ron`) gives the rate from `HullFeel::cabin_temp_c` (the HUD thermometer) and `HullFeel::leak`, and
  `DripClock` drops them at jittered gaps with a seeded presentation RNG advanced by sim ticks. One level changed:
  `ping_tick_db` −14 → −20. The Latcher loop starts just before a scrape so the bearing test's contact sounds at once
  (Q142).
- **Tests:** `audio::foley` (`drips_follow_the_cabin_thermometer_and_the_leak`,
  `the_drip_clock_drops_irregularly_at_its_rate`, `the_drip_clock_waits_for_time_and_never_pours`,
  `bad_drip_tunings_are_rejected`), `audio::wav::shipped_files_fit_the_sheet`, the synth tests over the new sound,
  `tests/audio_parity.rs::condensation_drips_are_presentation_only` (a 3 °C cabin drips on the hull bus with no cue,
  checksums equal the same dive without audio, the default cabin stays dry), `tests/audio.rs` (no foley headless).

