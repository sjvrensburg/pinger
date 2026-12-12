# Phase 3: Acoustic AI (GDD M3)

Goal: creatures that hear the sub through the same emissions the player sees
and hears, with a Latcher and a simplified Listener, both defeatable with sound
discipline and the thermocline drop.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P3-01 | Acoustic ledger: received level, arrival time, masking | P2-07 | B | todo |
| P3-02 | `sample_listeners.wgsl` + `Readback` → per-listener envelope/arrival | P1-06 | A | todo |
| P3-03 | Perception fusion → `Heard` events with origin uncertainty | P3-01, P3-02 | E | todo |
| P3-04 | `pinger_fauna` crate: creature brain framework (FSM + memory) | P3-01 | E | todo |
| P3-05 | Latcher | P3-04, P2-08 | E | todo |
| P3-06 | Listener (simplified): acoustic absence, ghost presence, patrol, hunt | P3-04, P2-10 | E/A | todo |
| P3-07 | Clatter charge decoys (stretch for the vertical slice) | P3-03 | E | todo |
| P3-08 | AI debug overlays | P3-03, P0-06 | E | todo |
| P3-09 | Headless AI scenario suite | P3-05, P3-06 | E | todo |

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

### P3-03 · Perception fusion
- **Paths:** `crates/pinger/src/ai/perception.rs` (glue), `crates/pinger_fauna/src/perception.rs` (pure math)
- **Spec:** For each listener and each emission, the ledger result is authoritative (ADR 0006). If `GpuHearing`
  is present, scale the RL by the ratio of GPU-observed to free-field-expected envelope (clamped to ±12 dB), which
  captures occlusion and reverberation in the slice. Output `Heard { emission_kind, origin_estimate, level_db,
  snr_db, t_arrival }`. `origin_estimate = true_origin + noise` with σ = `k / snr_linear` metres (seeded RNG).
- **Acceptance:** the estimate error shrinks as SNR rises (statistical test over 1000 samples).

### P3-04 · `pinger_fauna` brain framework
- **Paths:** `crates/pinger_fauna/` (new pure crate; add it to the workspace deps)
- **Spec:** A small FSM per creature type with shared memory: `last_heard: Option<Heard>`, `interest` (decays),
  `territory`. Common states are Idle/Patrol → Investigate(origin) → Hunt(target estimate) → Attack/Attach →
  LoseInterest → Patrol. Brains are pure `fn tick(&mut self, inputs, dt, rng) -> Intent` (desired velocity,
  depth target, actions), and the game crate does steering. Creatures move along a navigation graph supplied by
  the sector (chamber/chimney graph, P4-02; hand-built for `test_sector`).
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

### P3-07 · Clatter charges (stretch)
- **Spec:** A throwable that sinks (simple ballistic + drag) and, after impact, emits 3–6 ping-like clicks
  (SL 150) over 10 s. Limited inventory (3 in the vertical slice).
- **Acceptance:** a Listener investigating a charge's origin can be led away from the sub (scenario test).

### P3-08 · AI debug overlays
- **Spec:** Toggle with F3 (P0-06): each creature's state label, last heard origin estimate (with σ circle),
  hearing threshold radius for the current sub noise, and the Listener's true footprint.

### P3-09 · Headless AI scenario suite
- **Paths:** `crates/pinger/tests/ai_scenarios.rs`
- **Spec:** Scripted inputs on `test_sector` with fixed seeds, and assertions on creature state over time. Uses the P0-07
  harness and runs the ledger only (no GPU). Covers P3-04 to P3-07 acceptance. Each scenario takes < 2 s of wall time.
