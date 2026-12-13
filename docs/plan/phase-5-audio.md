# Phase 5: Dual-bus spatial audio (GDD M5)

Goal: listening is a skill. Internal hull sounds are dry and close. External
sounds are spatialised (HRTF), occluded and muffled by thermoclines, and
each creature has a learnable signature.

**Agent gate (ADR 0008):** audio/perception parity (P5-10). Every external sound the HydrophoneBus plays
corresponds to a `HeardCue` in the agent observation, and vice versa, so agents and humans hear the same game.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P5-01 | bevy_seedling integration; HullBus + HydrophoneBus + master | P0-05 | F | done (6a65335) |
| P5-02 | Internal hull foley driven by vessel state | P5-01, P2-08 | F | done (994b88d) |
| P5-03 | External emitters: HRTF, distance, occlusion low-pass, arrival delay | P5-01, P3-01 | F | todo |
| P5-04 | Thermocline crossing effect (audio + CRT static) | P5-03, P1-07 | F | todo |
| P5-05 | Creature signatures + signature sheet | P5-03, P3-05, P3-06 | F | done (994b88d) |
| P5-06 | Accessibility bearing ring (reduced precision) | P3-01, P2-12 | F | done (7bca61e) |
| P5-07 | Haptics (gamepad rumble) | P2-13 | F | todo |
| P5-08 | Audio scheduling tests | P5-03 | F | todo |
| P5-09 | Asset licence ledger + placeholder sound pass | P5-01 | F | done (6a65335) |
| P5-10 | Audio/perception parity test | P5-03, P3-10 | G | todo |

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

### P5-04 · Thermocline crossing
- **Spec:** As the sub crosses a thermocline: a steep low-pass sweep on the HydrophoneBus (about 0.5 s), a burst of
  CRT static (respecting the flicker setting), and a brief comms dropout hook (used by P6-03).
- **Acceptance:** it is noticeable but not jarring, and it is tunable.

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

### P5-08 · Audio scheduling tests
- **Spec:** Pure tests of the emission → (delay, gain, cutoff) mapping. No audio device is needed.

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
