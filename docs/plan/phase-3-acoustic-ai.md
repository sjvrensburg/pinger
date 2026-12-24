# Phase 3: Acoustic AI (GDD M3)

Goal: creatures that hear the sub through the same emissions the player sees
and hears, with a Latcher and a simplified Listener, both defeatable with sound
discipline and the thermocline drop.

**Agent gate (ADR 0008):** a `cautious` bot playing from the fair channel, including `HeardCue`s, survives a
scripted Listener encounter in `test_sector` by using the thermocline drop in ≥ 60 % of 50 seeded runs. A
`reckless` bot does so in ≤ 20 % (since Q337: unhurt in ≤ 20 %, alive in ≤ 50 %). That gap is the first automated evidence for pillar 1.

**Gate result (P3-12, `agent_threat_bots_gate`, 2026-12-13):** **met.** `cautious` survives the scripted
Listener encounter by the thermocline drop in **49/50 (98 %)** seeded runs; `reckless` survives **0/50 (0 %)**
(every reckless dive is breached before it reaches the shaft). 100 games, ~10 200 game s, ~60 s wall at 16
games at once. Encounter and survival definition: open question Q62. Re-run after the Q64(b) fix (P3-09):
`cautious` **50/50**, `reckless` 0/50.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P3-01 | Acoustic ledger: received level, arrival time, masking | P2-07 | B | done (4613dd6) |
| P3-02 | `sample_listeners.wgsl` + `Readback` → per-listener envelope/arrival | P1-06 | A | done (2eb1dc6) |
| P3-03 | Perception fusion → `Heard` events with origin uncertainty | P3-01, P3-02 | E | done (54d0d65) |
| P3-04 | `pinger_fauna` crate: creature brain framework (FSM + memory) | P3-01 | E | done (da49c35) |
| P3-05 | Latcher | P3-04, P2-08 | E | done (54d0d65) |
| P3-06 | Listener (simplified): acoustic absence, ghost presence, patrol, hunt | P3-04, P2-10 | E/A | done (P3-06a 59ad717; P3-06b ff291b0) |
| P3-07 | Clatter charge decoys (stretch for the vertical slice) | P3-03 | E | done (baa825f) |
| P3-08 | AI debug overlays | P3-03, P0-06 | E | done (2f68fb4) |
| P3-09 | Headless AI scenario suite | P3-05, P3-06 | E | done (99d940e) |
| P3-10 | `HeardCue` perception: what the sub's hydrophone hears | P3-01, P2-14 | G | done (c1ea47c) |
| P3-11 | Oracle observation channel | P2-14, P3-06 | G | done (9741e11) |
| P3-12 | Threat-response bots: `cautious`, `reckless` | P3-10, P2-16 | G | done (a33010b) |

---

### P3-01 · Acoustic ledger
- **Paths:** `crates/pinger_acoustics/src/ledger.rs`
- **Spec:** `received_level(emission, listener_pos, env) = SL − TL`, where `TL = 20·log10(max(r, 1)) + α·r +
  Σ thermocline losses + occlusion_db`. Occlusion is a coarse estimate: ray-march the `DensityField` at 2 m steps
  and charge `k_db_per_m` through solid rock. Inside a SOFAR channel (both ends inside the same channel), spreading
  becomes cylindrical (`10·log10 r`). `arrival_time = t_emit + r / c_game`. Masking: heard if
  `RL > max(threshold, ambient_at(listener) + snr_min)`. Directional emissions (Sweep) apply a cone gain.
  Pure, deterministic, and runs on many emissions × ≤ 64 listeners per tick. Tunables live in `acoustics.ron`.
- **Acceptance:** a scrubber at 100 m is inaudible to a default listener. Full thrust at 100 m is audible.
  A Pulse at 2 km is audible unless there is a thermocline between. Arrival time matches `WaveTiming`.
- **Tests:** table-driven cases plus property tests (monotonic in distance, more layers never louder).

### P3-02 · GPU listener sampling
- **Paths:** `assets/shaders/sample_listeners.wgsl`, `crates/pinger/src/wave/listeners.rs`
- **Spec:** After each FDTD substep, a 64-thread dispatch updates `listener_state[i] = {max_env, frame_of_max,
  grad_at_max}` at each listener's toroidal cell (bilinear). The buffer is read back each frame with
  `Readback::buffer` (Bevy 0.20, ADR 0002). The `ReadbackComplete` observer writes a `GpuHearing` component
  on the listener entities. Listeners outside the window or more than 5 m from the active slice get `None`.
- **Acceptance:** latency ≤ 2 frames, measured. 64 listeners cost ≤ 0.2 ms GPU.
- **As built (Q30):** **diagnostic only**. Both backends sample (the CPU backend synchronously, with the
  CPU reference `pinger_acoustics::listener`), and the component is `WaveHearing` (not `GpuHearing`), on
  entities with a `WaveListener { id, pos, depth }`; listeners in the sponge are `None` too. The peak
  resets per readback window: one tick on the CPU, one rendered frame on the GPU. Measured: 2 frames
  latency, +0.004 ms GPU per frame for 64 listeners at the default timing (+0.029 ms at 16 substeps),
  0.09 µs CPU per substep (`docs/perf.md`). The ledger-calibration table is
  `calibration_test_sector_tl_table` (`crates/pinger/tests/listeners.rs`).

### P3-03 · Perception fusion
- **Paths:** `crates/pinger/src/ai/perception.rs` (glue), `crates/pinger_fauna/src/perception.rs` (pure math)
- **Spec:** For each listener and each emission, the ledger result is authoritative (ADR 0006) and is the
  **only** gameplay input (open question Q30, decided). The ratio of the wave-field envelope (`WaveHearing`,
  P3-02) to the free-field expectation (clamped to ±12 dB) is a **calibration and diagnostic path, not a
  gameplay input**: it is shown by the debug overlays (P3-08) and used offline to tune the ledger's
  occlusion and reverberation constants against `test_sector`, but it never changes an RL that
  `FixedUpdate` acts on (GPU readbacks arrive a variable number of frames late; replays would diverge). Output `Heard { emission_kind, origin_estimate, level_db,
  snr_db, t_arrival }`. `origin_estimate = true_origin + noise` with σ = `k / snr_linear` metres (seeded RNG).
- **Acceptance:** the estimate error shrinks as SNR rises (statistical test over 1000 samples).
- **Progress:** the pure math landed with P3-04 (`pinger_fauna::perception`: `Heard`, `perceive`, σ = `k / snr_linear`
  with the amplitude ratio, open question Q32; acceptance test `estimate_error_shrinks_as_snr_rises`). The glue
  (`crates/pinger/src/ai/perception.rs`: the ledger for creature listeners each tick, sounds in flight, `Heard` delivery)
  remains. Per Q30 the GPU envelope correction is a diagnostic, not a gameplay input.
- **Built (P3-05):** the glue, in `crates/pinger/src/ai/` (`AiPlugin`). `ai/perception.rs`: each creature's
  `Ear` hears through `SoundsInFlight::hear` (the ledger, with its species' `HearingSpec` as listener) after
  `AcousticsSystems::Record`, marks its own sounds, and `perceive`s every arrival (per-creature
  `PERCEPTION_STREAM`). `ai/creature.rs`: the `Creature` component (stable `CreatureId`, species, kinematic
  body, `CreatureBrain`, ear, attachment), steering that never enters rock, the hull ellipsoid and the contact
  rule. `ai/mod.rs`: spawn/despawn per dive from `creatures.ron`, the per-tick order (`AiSystems::Emit` before
  `Record`, `AiSystems::Think` after it), `CreatureEvent`s, the state hash. Decisions: open questions Q40, Q41, Q44.

### P3-04 · `pinger_fauna` brain framework
- **Paths:** `crates/pinger_fauna/` (new pure crate; add it to the workspace deps)
- **Spec:** A small FSM per creature type with shared memory: `last_heard: Option<Heard>`, `interest` (decays),
  `territory`. Common states are Idle/Patrol → Investigate(origin) → Hunt(target estimate) → Attack/Attach →
  LoseInterest → Patrol. Brains are pure `fn tick(&mut self, inputs, dt, rng) -> Intent` (desired velocity,
  depth target, actions), and the game crate does steering. Creatures move along a navigation graph supplied by
  the sector (chamber/chimney graph, P4-02; hand-built for `test_sector`, from `TestSector::passages()`; leave out its D–A ramp, which also crosses the thermocline, so the Listener changes depth band only through the chimney).
- **Acceptance:** the brain is driven entirely by `Heard` events and time. No creature reads the player's position directly.
- **Tests:** FSM transition tables. "Investigates the origin, not the sub": the sub moves after a ping, and the creature still
  goes to the ping origin.

### P3-05 · Latcher
- **Spec:** It is slow (≤ 1.5 m/s). It hears only continuous **hull vibration** (thrusters, pumps, scrubber) within
  about 60 m, and homes on it. If it reaches the hull it attaches, and from then on emits a continuous scrape
  (115 dB) from the sub. It detaches when: everything is off and v ≈ 0 for 8 s; or the hull scrapes rock
  (collision with tangential speed, which costs hull damage); or the deterrent fires (P7 upgrade; a debug key for now).
  It lives in silt beds.
- **Acceptance:** each detach path works in a scenario test. An attached Latcher measurably raises the Listener's interest.
- **Built:** `crates/pinger/src/ai/latcher.rs` (`LatcherTuning`, the scrape, `detach_check`),
  `EmissionKind::LatcherScrape` (`latcher.scrape` cue, never self), the spectator map's creature markers, and
  `crates/pinger/tests/ai_latcher.rs`. The deterrent is the debug `UiCommand::Select { id: "debug.deterrent" }`,
  gated by `creatures.ron` `debug_deterrent`. No drag on the sub yet. Decisions: open questions Q41–Q43.

### P3-06 · Listener (simplified)
- **Spec:**
  - It is one large body (an ellipse about 30×12 m) moving along the chamber/chimney graph. It crosses depth
    bands **only through chimneys**.
  - **Acoustic absence:** while within ±5 m of the active slice, its footprint is written into the material
    window as an "absorber" overlay (σ high, R = 0) so pings vanish into it, leaving a moving void with walls
    behind it unlit.
  - **Ghost presence:** while 20–40 m above or below, when a ping's envelope crosses its projected footprint,
    emit amber dashed outline energy (P2-10 path) and a vertical echo blip on the fathometer (P2-11).
  - Behaviour: patrol loop → investigate on `Heard` → hunt. Every new `Heard` refreshes its target estimate.
    Contact: one heavy hull hit (tunable 40–60 %); at low hull it ends the dive (B3). It loses interest after
    `T` seconds without a `Heard` above threshold. A thermocline between it and the sub costs roughly 13–17 dB per
    crossing, which is what makes the thermocline drop work.
- **Acceptance:** scripted scenario: the sub pings, the Listener hunts, the sub floods ballast (loud), kills thrusters
  and scrubber, and sinks below the thermocline. The Listener loses track within 30 s in ≥ 80 % of seeded runs.
  The same scenario without crossing the thermocline gets caught in ≥ 80 % of runs.
- **Progress (P3-06a, body effects landed):** `crates/pinger/src/ai/listener_body.rs` (`ListenerBodyPlugin`,
  `listener_body.ron`). A `ListenerBody` component (id, position, compass heading, 30 × 12 m footprint, 6 m tall)
  that the brain will move, in `FixedUpdate` before `ListenerBodySystems::Contact`. Acoustic absence: the footprint
  is written over the water cells of each tick's `StreamedMaterial` as `MaterialId::Absorber` (absorption 0.2,
  never glows), with `StreamedMaterial::patched` rectangles that both backends rewrite in place (no new shader
  path; ADR 0005 amendment). Ghost presence: the projected footprint goes into the ghost slice on its side (P2-10
  dashes), and own pings echo off it on the fathometer (`Fathometer::add_echo`). Contact: `ListenerContact` plus a
  50 % `HullImpact` with a 5 s cooldown; no hull-failure path exists yet. Decisions Q45–Q49. Tests:
  `crates/pinger/tests/listener_body.rs` (void, restore, ghost + blip, contact, determinism and replay, fair JSON,
  `gpu_` parity, `perf_`).
- **Done (P3-06b, brain wired to the body):** one entity (`Creature` + `ListenerBody`), moved in the new
  `AiSystems::Move` set before the body effects; nav-graph movement with a 6 × 3 m avoidance box (Q50); one contact
  rule, `ListenerContact` gated on an engaged brain, `Struck` a notification (Q51); hull at 0 % ends the dive
  (`DiveEnded`, HUD line, observation `dive_end`, `dive_ended` event; Q52); a Listener in the default world (Q53);
  Listener ears and track tuning (Q54). Acceptance (`crates/pinger/tests/ai_listener.rs`,
  `ai_listener_drop_sweep`, 50 seeds each): the drop loses the Listener within 30 s in **48/50 (96 %)**, the
  control is caught in **50/50 (100 %)** (unchanged after the Q64(b) fix, P3-09). The P2-16 waypoint gate runs without the Listener (Q53).

### P3-07 · Clatter charges (stretch)
- **Spec:** A throwable that sinks (simple ballistic + drag) and, after impact, emits 3–6 ping-like clicks
  (SL 150) over 10 s. Limited inventory (3 in the vertical slice).
- **Acceptance:** a Listener investigating a charge's origin can be led away from the sub (scenario test).
- **Built:** `crates/pinger/src/vessel/clatter.rs` (`ClatterPlugin`, `assets/tuning/clatter.ron`). A rack of 3 per
  dive; each `PilotAction::Decoy` throws one (12 m/s along the heading, 15° down, plus the sub's velocity; key `G`,
  right trigger) with a 100 dB Low `clatter.launch` thunk (own sound). It sinks with linear drag (terminal 1.5 m/s),
  lodges where it first hits rock, and arms on landing (or after 15 s in flight); then 3–6 clicks seeded per charge
  over 10 s, `EmissionKind::ClatterClick` (150 dB, High), heard by creatures like any impulse and by the pilot as
  non-self `clatter.click` cues (`EmissionKind::is_foreign`); clicks are not pings and never light the scope.
  `ClatterState` is hashed. Fair: `HudFrame.decoys` and the HUD's `DECOYS` row; oracle: `OracleObservation.decoys`;
  the spectator map draws the charges. Decisions Q68–Q70. Tests: `crates/pinger/tests/ai_clatter.rs` (rack and
  no-op fourth throw, floor and wall landings never in rock, click count/timing/seeding and no wave ping, cues,
  determinism/replay/hash, fairness). Acceptance (`decoy_and_control_go_opposite_ways`, 3 seeds;
  `ai_clatter_decoy_sweep`, ignored, 50 seeds, release ~30 s): a dark sub in B pings twice with a Listener 40–52 m
  off and throws a charge to its flank; the Listener's target goes to the charge, it never hits the sub and ends
  farther away (it searches, gives up, goes home) in **50/50**; the control without the throw is struck in **50/50**.
  `ai_clatter_write_demo` (ignored) writes the decoy run as a replayable `.pingrec` (for `scripts/replay-video.sh`).

### P3-08 · AI debug overlays
- **Spec:** Toggle with F3 (P0-06): each creature's state label, last heard origin estimate (with σ circle),
  hearing threshold radius for the current sub noise, and the Listener's true footprint.

### P3-09 · Headless AI scenario suite
- **Paths:** `crates/pinger/tests/ai_scenarios.rs`
- **Spec:** Scripted `PilotCommand` sequences on `test_sector` with fixed seeds, and assertions on creature state over time. Uses the P0-07
  harness and runs the ledger only (no GPU). Covers P3-04 to P3-07 acceptance. Each scenario takes < 2 s of wall time.
- **Exists (P3-05):** the harness `crates/pinger/tests/support/ai_scenario.rs` (`Scenario`: build with a
  `CreatureTuning`, `place_sub`, `pilot`/`act`/`ui`, `step`/`run_until`, creature and event queries, checksums)
  and these scenarios in `crates/pinger/tests/ai_latcher.rs`: an idling sub attracts and is attached; a dark,
  still sub is never approached; detach (a) dark and still 8 s, (b) a damaging tangential scrape (a ram does not),
  (c) the debug deterrent; the pilot hears the scrape as a non-self contact; the Latcher goes where it heard the
  sub, not where the sub went; an attached Latcher raises a Listener's interest; determinism, checksums and replay;
  fair observations carry nothing of the creatures; `perf_latcher` (ignored). P3-09 can move them into
  `ai_scenarios.rs` or keep one file per species.
- **Exists (P3-06b):** `crates/pinger/tests/ai_listener.rs` (with `listener_at`, `ContactLog`/`contacts()`,
  `listener_bodies()` in the harness): the thermocline drop and its control (seeded placement and timing;
  `drop_and_control_go_opposite_ways` on 3 seeds, `ai_listener_drop_sweep` on 50, ignored, prints the rates, ~20 s
  in release; a run simulates up to ~80 s of game, over the 2 s budget in debug);
  the body and its void follow the creature; a patrol from C to B only through the chimney, never in rock; one hit
  per strike, the cooldown held, two hits end the dive (HUD, observation, commands ignored); an agent session gets
  `dive_end` and one `dive_ended` event; determinism, checksums and replay; fair observations carry nothing of
  the Listener.
- **Done (P3-09):** one file per species kept (`ai_latcher.rs`, `ai_listener.rs`, `listener_body.rs`), and
  `crates/pinger/tests/ai_scenarios.rs` as the suite's index (its module docs) plus the gap scenarios: P3-04 at game
  level for both species, the Listener's patrol → investigate → lose interest → patrol, the Latcher's ears, and the
  Q64(b) regression. The harness gained `Scenario::hear` (a made-up `Heard` straight into a brain; setup only).
  **Q64(b) fixed** in `pinger_fauna::brain`: a brain stalled short of its goal (its body moved less than
  `stall_speed_mps · dt`) counts as holding, so an investigation of a target in rock ends. Before → after: drop
  sweep 48/50 → 48/50, control 50/50 → 50/50; phase gate cautious 49/50 → 50/50, reckless 0/50 → 0/50.
  Timing: every scenario dive ≤ 1.6 s in release, measured on a loaded machine (the multi-dive tests,
  `drop_and_control_go_opposite_ways` with 6 dives and the determinism tests with a replay, take ~3 s in all);
  the default debug `cargo test` runs each in < 7 s, so nothing new is `#[ignore]`d.

  | Acceptance criterion | Covered by |
  |---|---|
  | P3-04: FSM transition tables | `pinger_fauna` `brain::tests::transition_table` |
  | P3-04: driven by `Heard` and time only; no creature reads the sub's position | `pinger_fauna/tests/brain.rs` `inputs_carry_no_ground_truth` (compile-time); `ai_scenarios` `a_silent_sub_beside_both_species_is_never_noticed`; `ai_latcher` `a_dark_still_sub_is_never_approached` |
  | P3-04: investigates the origin, not the sub | `pinger_fauna/tests/brain.rs` `investigates_the_origin_not_the_sub`; `ai_latcher` `it_goes_where_it_heard_the_sub_not_where_the_sub_went`; `ai_scenarios` `a_listener_investigates_the_ping_not_the_sub_then_resumes_patrol` |
  | P3-04: nav graph; the Listener changes depth band only through the chimney | `pinger_fauna` `test_sector::tests::only_the_chimney_crosses_the_thermocline`; `ai_listener` `it_changes_depth_band_only_through_the_chimney_and_never_enters_rock` |
  | P3-05: slow (≤ 1.5 m/s), lives in a silt bed, attaches | `ai_latcher` `a_sub_idling_near_the_silt_basin_draws_the_latcher_and_it_attaches` |
  | P3-05: hears only hull vibration, within ~60 m | `ai_scenarios` `a_latcher_hears_only_hull_vibration_and_only_within_60_m` |
  | P3-05: the scrape is heard (115 dB, not `self`) | `ai_latcher` `the_pilot_hears_the_scrape_as_a_contact_on_the_hull` |
  | P3-05: each detach path in a scenario | `ai_latcher` `detach_a_dark_and_still_for_eight_seconds`, `detach_b_a_damaging_scrape_on_rock_knocks_it_off_but_a_ram_does_not`, `detach_c_the_debug_deterrent` |
  | P3-05: an attached Latcher raises the Listener's interest | `ai_latcher` `an_attached_latcher_raises_a_listeners_interest` |
  | P3-06: the drop loses it within 30 s in ≥ 80 %; the control is caught in ≥ 80 % | `ai_listener` `ai_listener_drop_sweep` (ignored, 50 seeds: 48/50, 50/50), `drop_and_control_go_opposite_ways` (3 seeds, always) |
  | P3-06: acoustic absence (the void) | `listener_body` `a_body_in_the_slice_swallows_the_sweep`, `moving_the_body_away_restores_the_echo`; `ai_listener` `the_body_and_its_void_follow_the_creature` |
  | P3-06: ghost presence (outline, sounder blip) | `listener_body` `a_body_below_shows_as_a_ghost_outline_and_a_sounder_blip` |
  | P3-06: patrol → investigate on `Heard` → hunt; every `Heard` refreshes the target | `ai_scenarios` `a_listener_investigates_the_ping_not_the_sub_then_resumes_patrol`; the drop and control (hunts on two pings); `pinger_fauna` `brain::tests::hunt_follows_every_new_sound` |
  | P3-06: one heavy hit; low hull ends the dive | `ai_listener` `one_hit_per_strike_and_two_end_the_dive`, `an_agent_is_told_the_dive_ended`; `listener_body` `contact_hits_once_per_cooldown` |
  | P3-06: loses interest after `T` s without a `Heard` | hunt: the drop sweep; investigation: `ai_scenarios` `a_listener_investigates_the_ping_not_the_sub_then_resumes_patrol` (listens ≥ `T` at the spot); a target in rock (Q64b): `ai_scenarios` `q64_an_investigation_of_a_sound_in_rock_beside_the_chimney_ends`; `pinger_fauna` `brain::tests::loses_interest_after_t_seconds_of_silence`, `an_investigation_stalled_short_of_an_unreachable_target_ends` |
  | P3-06: a thermocline costs 13–17 dB per crossing | `pinger_acoustics` `ledger::tests::thermocline_crossings_use_layer_strength` |
  | P3-07: a Listener led away by a clatter charge | `ai_clatter.rs` (separate branch) |
  | All: deterministic, hashed, replays; fair observations carry nothing of the creatures | `ai_latcher` `creatures_are_deterministic_hashed_and_replay`, `fair_observations_carry_nothing_of_the_creatures`; `ai_listener` `deterministic_hashed_and_replays`, `fair_observations_carry_nothing_of_the_listener` |

### P3-10 · `HeardCue` perception
- **Depends:** P3-01, P2-14
- **Paths:** `crates/pinger/src/perception/hearing.rs`, `crates/pinger_acoustics/src/ledger.rs` (sub as listener)
- **Goal:** ADR 0008 R3. Agents can't hear, so they get exactly what a human could hear, as data.
- **Spec:** Run the ledger with the **sub's hydrophone** as listener. For each emission that is audible over the
  ambient and self-noise (the sub's own running systems mask quiet contacts), produce a `HeardCue { id, signature_id,
  band, level_db, snr_db, bearing_deg, elevation, onset_tick, duration }`. Bearing is quantised and jittered to the
  hydrophone's precision (tunable; better with the phase 11 upgrade). Elevation is "above / level / below" only.
  It is delayed by the arrival time. The audio plugin (P5-03) and the bearing ring (P5-06) render **these cues and
  nothing else**. Own-ship sounds appear as `self` cues, the way a human hears their own scrubber.
- **Acceptance:** a cue appears for every sound the P5 audio would play, and none for inaudible ones. Running
  dark lets quieter contacts appear (self-noise masking works).
- **Tests:** masking table tests; arrival-delay test; quantisation test.
- **Built (P3-10):** `crates/pinger/src/acoustics.rs` (sounds in flight, shared with P3-03: `SoundsInFlight`,
  `Ear`, `SoundsInFlight::hear(ear, listener, tick, env, ledger)`, `acoustic_env`, `AcousticsSystems::Record`;
  `in_flight.ron`), `crates/pinger/src/perception/hearing.rs` (`HearingState`, `HeardCue`, `hearing.ron`),
  `Ledger::reach_m`, `Observation.heard` and the `heard` event (`wait_until` `heard_new_cue`, salient
  `heard_cue`). Decisions: open questions Q36–Q39. Not done: HUD/bearing-ring display (P5-06).
- **Note (P2-18):** heard contacts should also smear their bearing on the passive ambient sweep (a faint
  streak along the cue's quantised bearing, masked like the sweep by own noise), so a listening pilot sees where a
  sound came from without seeing the creature. Not specified yet; decide with the P3 playtest.
  **Built (P5-06):** `SweepSmear` (`crates/pinger/src/perception/bearing.rs`): a faint streak from the sub
  along each heard non-self cue's bearing out to the sweep's masked range, tapering to dark, fading over 2 s;
  on by default, `smear_brightness` in `assets/tuning/bearing_ring.ron` (Q95).

### P3-11 · Oracle channel
- **Depends:** P2-14, P3-06
- **Paths:** `crates/pinger/src/agent/oracle.rs`
- **Spec:** `OracleObservation`: true sub state, creatures (kind, position, FSM state, interest, last heard
  estimate), recorder and extraction positions, and the nav graph. It is only present when the session was created
  with `channel: Oracle`. The replay header and every report carry the channel. Fair-channel bots fail to compile
  against oracle fields (separate types, not `Option`s on the fair observation).
- **Acceptance:** a fair session's observation JSON never contains oracle keys (test).
- **As built:** game side `crates/pinger/src/agent/oracle.rs`, protocol types in
  `pinger_agent_protocol::oracle`. `oracle.vessel` gained yaw rate, throttle, cavitation, trim lever, pump
  flow, rock contact, exact `resources` and the `switches` as commanded and `powered`; `oracle.creatures`
  (by id, with a Listener body's `footprint`) and `oracle.nav` (every observation, `ObsConfig.oracle_nav`,
  Q56). No recorder or extraction fields yet (none exist before phase 4, Q57). The fair `Observation` type
  has no oracle field: messages are `ObservationMsg { fair, oracle }`, one JSON object on the wire, and a
  `Policy` sees only `&Observation` (`compile_fail` doc tests; Q55). `RunReport` carries the channel.
  Tests: `crates/pinger/tests/agent_oracle.rs` (fair JSON key scan over a dive with a Latcher attaching,
  a Listener hearing it and a scripted Listener body, in process and over `--agent stdio`; oracle equal
  to the world; deterministic, observing changes nothing; only oracle sessions get it).

### P3-12 · Threat-response bots
- **Depends:** P3-10, P2-16
- **Paths:** `crates/pinger_bots/src/{cautious,reckless}.rs`
- **Spec:** `cautious`: pings sparingly, and when it hears an unknown or threat signature it runs dark, trims
  neutral, and uses the thermocline drop if the threat cue closes in. `reckless`: pulses often and runs at full
  throttle. Both use the fair channel only. Their decision logs (why it ran dark at tick N) go into replay notes.
- **Acceptance:** the phase gate above.
- **Done:** `pinger_bots::{Cautious, Reckless}` drive an inner `WaypointPilot` (now composable: `max_throttle`,
  `look_ping`); `cautious` keeps `ThreatEars` over the fair `HeardCue`s and runs dark, crosses thermocline
  shafts by the drop and waits out the hunt (doctrine Q63); every decision is a replay note. Game side: the
  Listener is now audible while it moves (`listener.presence`, Q60), the dive start is a tunable (`dive.ron`,
  Q61), and `Navigator::steer` arrives at a target off its route (Q64a; a stuck investigation at a target in
  rock stays open, Q64b). The encounter (chamber B, the B–C chimney, chamber C; one Listener; per-seed starts
  through tunables only) is `crates/pinger/tests/support/threat_encounter.rs` (Q62). Tests:
  `crates/pinger/tests/agent_threat_bots.rs` (`agent_threat_bots_gate`, ignored: 50 seeds per bot in parallel,
  a table, an oracle account of the Listener per run, `--replay` of one run per bot; `threat_bots_smoke`,
  always on), `agent_session.rs` (`the_dive_start_is_a_tunable`), `ai_listener.rs` (presence heard only while
  moving), unit tests in `pinger_bots` and `pinger_fauna::nav`.
