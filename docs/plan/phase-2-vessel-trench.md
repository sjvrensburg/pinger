# Phase 2: 2.5D trench, sub controller & fathometer (GDD M2)

Goal: fly a sub through a hand-built **3D** sector. Depth changes the active
slice, ghost contours show what lies 15 m above and below, and the fathometer
strip keeps the player off the ceiling.

**Agent gate (ADR 0008):** the scripted `waypoint_pilot` bot (P2-16), using only the fair channel, flies
`test_sector` headlessly through 4 chambers, across the thermocline and back, over JSON-lines (P2-15). It runs
≥ 5× real time on the CPU backend.

Pure tasks (P2-01…P2-07) can start as soon as phase 0 is done, in parallel
with phase 1. Bevy tasks (P2-08…P2-13) need phase 1's wave plugin.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P2-01 | `TrenchSectorVolume`: tiled 2-byte cell storage | P0-01 | C | done (631732f) |
| P2-02 | Slice windows: interpolated active slice + ghost slices | P2-01 | C | done (ddf4bb0) |
| P2-03 | Fathometer column query + `DensityField` trait | P2-01 | C | done (67de666) |
| P2-04 | Hand-built 3D test sector fixture | P2-01 | C | done (bc048cc) |
| P2-05 | Vessel motion model: heading/throttle, cavitation, ballast, buoyancy, collisions | P2-03 | D | done (1216596) |
| P2-06 | Vessel resources: battery, O2/CO2, heater, hull, depth rating | P2-05 | D | done (53e3994) |
| P2-07 | `Emission` type + vessel noise signature model | P2-05 | D | done (3772233) |
| P2-08 | Bevy vessel bridge: input actions, FixedUpdate model, emissions → wave | P2-05, P2-07, P1-06 | D | done (b71817c) |
| P2-09 | Slice-window streaming to the GPU (z changes, strip scrolling) | P2-02, P1-06 | A | done (b16e878) |
| P2-10 | Ghost contours (amber, dashed, world-anchored) | P2-09, P1-07 | A | done (1be6282) |
| P2-11 | Fathometer strip | P2-03, P2-08, P1-07 | A | done (55e9f70) |
| P2-12 | Cockpit HUD gauges + phosphor typography | P2-06, P2-08 | D | done (bb14ad3) |
| P2-13 | Collisions & hull impacts in-game (damage, impact emission, camera shake) | P2-08 | D | done (d7c77e5) |
| P2-14 | `AgentSession` API v0 (in-process reset/observe/act/step/macros) | P0-09, P1-13, P2-08 | G | done (037ab3a) |
| P2-15 | JSON-lines transport: `pinger --agent stdio\|tcp:<port>` | P2-14, P0-11 | G | done (852c731) |
| P2-16 | `pinger_bots` crate + `waypoint_pilot` bot (fair channel only) | P2-15 | G | done (e66e702) |
| P2-17 | Sonar capacitor: ping charge costs, jittered recharge, approximate gauge | P2-06, P2-08 | D | done (890ee38) |
| P2-18 | Passive ambient sweep: slow silent rotating beam, masked by own noise | P2-09, P2-17 | D | done (33e53ba) |
| P2-19 | Windowed replay viewer (scope + spectator map) and automatic agent-session recording | P2-15, P2-16 | G | done (6413286) |

---

### P2-01 · `TrenchSectorVolume`
- **Paths:** `crates/pinger_trench/src/volume.rs`
- **Spec:** Follows ADR 0005. `TrenchSectorVolume { dims (x, y cells), slice_count, z_origin, tiles, thermoclines }`.
  Each slice is a grid of 32×32 `Tile::Uniform(Cell) | Tile::Dense(Box<[Cell; 1024]>)`.
  - API: `get(x, y, slice)`, `set` (promotes Uniform→Dense), `compact()` (demotes uniform dense
    tiles), `fill_box`, `memory_bytes()`. Cells outside the bounds read as solid rock.
  - `serde` support, so sectors can be cached to disk later (bincode or RON is not decided; leave a TODO).
- **Acceptance:** a 1024×1024×100 all-rock sector uses < 1 MB. A sector with 30 % carved cells uses ≤ 100 MB
  (state the measured figure in the PR). Reads take ≤ 10 ns amortised in `--release` (bench optional).
- **Tests:** proptest: get-after-set, compact preserves contents, out-of-bounds reads rock.

### P2-02 · Slice windows
- **Paths:** `crates/pinger_trench/src/window.rs`
- **Spec:** `sample_window(volume, origin: CellCoord, n, z) -> Vec<Cell>` in **toroidal** order (ADR 0003),
  plus `sample_strip(...)` for the scrolling update. Density is lerped between `SliceSample.lower/upper`. Material
  comes from the slice with the larger density. Ghost windows: `n/2` resolution (2×2 cell blocks, max density) at
  `z ∓ GHOST_OFFSET_M`. Rayon over rows is allowed; the output must be identical to serial.
- **Acceptance:** a 512² window samples in ≤ 2 ms `--release`. A ghost window in ≤ 0.5 ms.
- **Tests:** interpolation at t = 0, 0.5, 1. Toroidal order matches `CellCoord::toroidal_index`. Strip equals the
  matching slice of the full window.

### P2-03 · Fathometer column + `DensityField`
- **Paths:** `crates/pinger_trench/src/column.rs`, `crates/pinger_core/src/terrain.rs`
- **Spec:** A trait `DensityField { fn density(&self, p: TrenchPos) -> f32; fn gradient(&self, p) -> Vec3 }`
  in `pinger_core`, implemented by the volume (trilinear). `column(volume, x, y) -> ColumnProfile` gives the
  density per slice, plus `distance_to_ceiling(z)` and `distance_to_floor(z)` with sub-slice precision
  (linear 0.5-crossing). Thermocline depths come through as well.
- **Acceptance:** for an analytic fixture (flat floor at 3123.4 m), the distance error is ≤ 0.1 m.
- **Tests:** flat floor, ceiling overhang, an open column (returns `None`).

### P2-04 · Hand-built 3D test sector
- **Paths:** `crates/pinger_trench/src/fixtures.rs`
- **Spec:** `test_sector()`: 512×512 cells × 40 slices (200 m, z 3000–3200). It has 4 chambers at different depths,
  a vertical chimney, a loop, an overhang shelf, one thermocline at 3100 m, silt basins and one metal wreck.
  It is code-defined from SDF primitives (spheres, capsules) so it is reproducible. It stays the regression
  fixture after procgen exists.
- **Acceptance:** every chamber is reachable (a 3D flood fill from the spawn point). It has ≥ 15 m clearance in the chimney.
- **Tests:** reachability and clearance.

### P2-05 · Vessel motion model
- **Paths:** `crates/pinger_vessel/src/motion.rs`, `tuning.rs`
- **Spec:** Heading is a compass angle (0 = north, clockwise positive). It is a fixed-step function
  `step(state, input, &dyn DensityField, &tuning, dt) -> StepEvents`.
  - Horizontal: `thrust = throttle · max_thrust`, quadratic drag, yaw thrusters (yaw rate independent of speed).
    Silent-running mode caps throttle at `crawl_fraction`.
  - Cavitation: `throttle > cavitation_threshold` (an upgrade raises it) sets the `cavitating` flag.
  - Ballast: fill fraction `b`. Trim sets a target `b`, and pumps move toward it at `pump_rate` (they are
    noisy while moving). `blow()`/`flood()` are impulses that change `b` by `Δ` at once (a loud burst).
    Vertical force `∝ (b − b_neutral(z))`, where `b_neutral` drifts slowly with depth (hull compression),
    so neutral trim needs occasional correction. Quadratic vertical drag gives a terminal velocity.
  - Heater off for long enough makes pump and valve response sluggish (`pump_rate × cold_factor(temp)`).
  - Collision: the hull is an ellipsoid (≈ 6 m long, 3 m tall). Push it out along `−gradient`, restitution 0.2,
    and report impact speed in `StepEvents`.
- **Acceptance:** Neutral trim holds depth within ±1 m over 60 s if corrected once. Negative trim reaches terminal
  velocity in ≤ 10 s. Cavitation starts exactly at the threshold. There is no tunnelling at max speed into 1-cell walls.
- **Tests:** each acceptance point, plus a proptest showing the model never produces NaN.

### P2-06 · Vessel resources
- **Paths:** `crates/pinger_vessel/src/resources.rs`
- **Spec:** Battery (Wh) is drained per system (thrusters ∝ throttle², scrubber, heater, pumps, pings by kind,
  manipulator). O2 decreases slowly. CO2 rises only when the scrubber is off. Hull integrity 0–100 takes impact
  damage (∝ v² above a threshold) and depth stress (rate ∝ `(z − rated)/rated` beyond the rating).
  Thresholds emit `ResourceEvent`s (warnings, critical, failure).
  First-pass budget (B4): a 20 min dive is comfortable, with ≈ 6 min of scrubber-off margin.
- **Acceptance:** the budgets above hold in a scripted 20-minute simulated dive (test). Failure events fire exactly once.
- **Tests:** drain rates, CO2 build-up, hull stress, event edge-triggering.

### P2-07 · `Emission` + vessel noise signature
- **Paths:** `crates/pinger_core/src/emission.rs`, `crates/pinger_vessel/src/noise.rs`
- **Spec:** `Emission { kind, pos: TrenchPos, t: f64, source_level_db, band: {Low, Mid, High}, duration_s,
  directivity: Option<Cone> }` (ADR 0006). `noise::emissions(state, switches, events) -> Vec<Emission>` covers
  continuous sources (aggregated per tick) and impulses. Starting source levels (dB, tunable): scrubber 95,
  heater tick 90, thrusters 100 + 25·throttle, cavitation +20, pump 120, vent hiss 115, manipulator 105,
  hull creak 110–130 (scales with over-depth), impact 120 + k·v, ping Tick 150 / Sweep 170 / Pulse 190.
- **Acceptance:** "running dark" with neutral trim emits nothing above 0 dB. Cavitation raises the thruster level by 20 dB.
- **Tests:** a table-driven test over states.

### P2-08 · Bevy vessel bridge
- **Paths:** `crates/pinger/src/vessel/`, `crates/pinger/src/input.rs`
- **Spec:** `bevy_enhanced_input` 0.27 with a `Dive` input context. BEI actions are mapped to `PilotCommand`
  in `input.rs` and nowhere else (ADR 0008 R1, P0-09). The vessel systems read only `CurrentCommands`. Actions: throttle (axis), yaw (axis), silent-running
  toggle, trim up/down, blow, flood, scrubber/heater/thruster toggles, ping Tick/Sweep/Pulse, manipulator (context).
  Gamepad and keyboard defaults are documented in `docs/controls.md`. `FixedUpdate` runs `pinger_vessel::step`.
  Emissions go into an ECS `Message`/event stream. The wave plugin consumes the in-slice ones (P1-06), and
  `WaveFocus` follows the sub.
- **Acceptance:** you can fly the sub in `test_sector` on keyboard and gamepad. Pings come from the sub's position and heading.
- **Tests:** a headless scenario: inject a `PilotCommand` "flood" and the sub's depth increases. A BEI
  `ActionMock` test checks the key → command mapping. Inject "Sweep" and one Emission of
  kind Sweep is produced with the correct heading.

### P2-09 · Slice-window streaming
- **Paths:** `crates/pinger/src/trench/`
- **Spec:** A `CurrentSector` resource holds an `Arc<TrenchSectorVolume>`. When |Δz| > 0.25 m, resample the
  full active and ghost windows. When the window origin moves, sample only the wrapped strips
  (`sample_strip`). Sampling runs on `AsyncComputeTaskPool` if it takes > 1 ms; the results are uploaded in
  Render/Prepare. Water cells that become solid zero their wave state on the GPU (the kernel already does this).
- **Acceptance:** sinking through 50 m at terminal velocity shows no hitch over 2 ms on the main thread.
  Walls open and close smoothly as the sub changes depth.

### P2-10 · Ghost contours
- **Paths:** `assets/shaders/phosphor_display.wgsl`, `crates/pinger/src/crt/`
- **Spec:** Mark edge cells of the solid region in each ghost slice (solid with a water 4-neighbour, at ghost
  resolution). When the frame's envelope at that cell exceeds the threshold, write amber energy with a dash mask
  based on **world** cell coordinates. Above and below use different dash patterns (for example long dashes above,
  dots below) so they can be told apart.
- **Acceptance:** in `test_sector`, a Pulse reveals the overhang shelf above as dashed amber lines, and the dashes
  do not crawl while the sub moves.

### P2-11 · Fathometer strip
- **Paths:** `crates/pinger/src/perception/fathometer.rs` (data, headless-safe), `crates/pinger/src/fathometer/`
  (rendering only), `assets/shaders/fathometer.wgsl` (or bevy_ui with a custom material)
- **Spec:** ADR 0008 R3: a `FathometerState` (trace samples, caret, v_z, crush line, thermocline bands,
  blips) is computed headlessly, and the strip only draws it. The same struct is part of the agent observation.
  On screen it takes the right 12 %. A scrolling depth-vs-time trace of the ceiling and the seabed
  comes from `column()` at the sub, sampled at 10 Hz and kept for 60 s. It also shows the sub caret at the current
  depth, a `v_z` vector, the red crush-depth line, shimmering thermocline bands, and vertical echo blips (P3-06
  feeds blips for vertical contacts; for now, blips are ceiling and floor returns after each ping, delayed by
  `2·d / c`). The depth scale auto-ranges ±50 m around the sub.
- **Acceptance:** in a panic ascent under the shelf, the ceiling trace warns before contact (≥ 2 s at max rise speed).

### P2-12 · Cockpit HUD
- **Paths:** `crates/pinger/src/hud/`, `assets/fonts/` (an OFL monospace font, licence recorded)
- **Spec:** Data first (ADR 0008 R3): a `HudState` (values plus active warnings, with severity) is computed
  headlessly and serialised into observations. The HUD only draws it. Minimal phosphor-styled readouts for depth, heading, speed, battery, O2, CO2, hull, trim state and
  system toggles, plus warnings in amber or red. The layout must not cover the scope centre.
- **Acceptance:** every value updates live, and warnings appear at the P2-06 thresholds.

### P2-13 · In-game collisions & impacts
- **Paths:** `crates/pinger/src/vessel/`
- **Spec:** `StepEvents` impacts lead to hull damage (P2-06), an impact `Emission`, a short CRT jolt, and gamepad
  rumble (stub until P5-07).
- **Acceptance:** scraping a wall at crawl speed does no damage. Ramming at full speed does 10–20 %, tunable.

### P2-14 · `AgentSession` API v0
- **Depends:** P0-09, P1-13, P2-08
- **Paths:** `crates/pinger/src/agent/session.rs`
- **Goal:** ADR 0008 decision 2, innermost layer: drive the whole game in-process.
- **Spec:**
  - `AgentSession::new(SessionConfig { mode: HeadlessCpu|HeadlessGpu, seed, tunables, channel: Fair|Oracle,
    obs: ObsConfig })`. Methods: `reset()`, `observe() -> Observation`, `act(PilotCommand | UiCommand)` (the
    command is held until changed), `step(ticks) -> Vec<Event>`, `note(text)`, `save_replay(path)`.
  - Macros (ADR 0008 R6): `hold(cmd, secs)`, `wait_until(EventFilter | secs)`, `ping_and_listen(kind, secs)`.
    Each returns the events that fired and stops early on a "salient" event (new `HeardCue`, warning, contact,
    state change). The set of salient events is configurable.
  - The v0 observation holds: scope (P1-13), fathometer and HUD state (P2-11, P2-12), vessel readouts the
    player can see, the current `AppState`, the tick and time, and recent events. Oracle adds the true vessel
    position and sector info.
  - The simulation only advances inside `step` and macros (virtual time).
- **Acceptance:** a Rust integration test flies the sub down 20 m and turns 90° using only session calls, in
  both modes.
- **Tests:** as above, plus "observe() never mutates state" (checksum unchanged).

### P2-15 · JSON-lines transport
- **Depends:** P2-14, P0-11
- **Paths:** `crates/pinger/src/agent/transport.rs`, `docs/agent/README.md`
- **Spec:** `pinger --agent stdio` reads one request per line on stdin and writes one response per line on stdout.
  Logs go to stderr only. `--agent tcp:<port>` serves one session per connection, on localhost only, unless
  `--agent-bind` is given. Responses carry the request id. Malformed requests get an error response, not a
  crash. `docs/agent/README.md` documents the protocol with examples (generated from the P0-11 golden files).
- **Acceptance:** a Python-free smoke test (`crates/pinger_agent_protocol` process client) runs a session through
  stdio. `echo '{"id":1,"type":"hello","protocol_version":1}' | pinger --agent stdio --headless cpu` prints a
  hello response. (The wire format is the P0-11 one, `type`-tagged snake_case, plus an optional `id` beside
  `type`; this line originally read `{"id":1,"Hello":{}}`, from before P0-11.)

### P2-16 · `pinger_bots` + `waypoint_pilot`
- **Depends:** P2-15
- **Paths:** `crates/pinger_bots/` (pure: depends on `pinger_agent_protocol` only)
- **Spec:** `trait Policy { fn act(&mut self, obs: &Observation) -> Vec<Request> }`. `waypoint_pilot` builds a crude
  occupancy map **from the scope and fathometer observations only**. It pings with Sweep when uncertain, steers
  with heading + throttle, and uses trim and flood/blow for depth. Targets are given as bearings or depths from the
  briefing (as a human would get them), not as coordinates from the oracle. It can run in-process (session API) or
  out-of-process (stdio client).
- **Acceptance:** the phase gate above. A bot crash or stall is reported with its replay.
- **Tests:** a unit test of the map builder on a recorded observation. A gated integration test
  (`#[ignore]`, `agent_waypoint_pilot`) runs in `scripts/check.sh` when `PINGER_AGENT_TESTS=1`.

### P2-17 · Sonar capacitor
- **Depends:** P2-06 (battery), P2-08 (ping commands reach the vessel). The HUD gauge lands with P2-12 if that
  is done first; otherwise this task adds a minimal one.
- **Paths:** `crates/pinger_vessel/src/sonar.rs`, `crates/pinger_vessel/src/tuning.rs`, `crates/pinger/src/vessel/`,
  `crates/pinger/src/perception/`, `assets/tuning/sonar.ron`
- **Why (P1-11 playtest, decided by the project lead 2026-12-12):** the horror is the darkness *between* pings.
  The glow is short (P1-16), and you should have to wait before you can ping again, without being able to
  time that wait exactly.
- **Spec:**
  - One **sonar capacitor**, charge 0..1, charged from the battery (P2-06: a full charge costs
    `battery_wh_per_charge`). A ping needs and spends its kind's cost: Tick `0.15`, Sweep `0.4`, Pulse `1.0`
    (tunable). After a Pulse you are blind the longest; a Tick comes back much sooner.
  - **Jittered recharge:** the base time from empty to full is `full_charge_s` (default 8 s). Each recharge
    cycle (from a ping until the next one) draws a rate factor in `1 ± rate_jitter` (default ±20 %) from the
    `Seed`-derived stream `"vessel/sonar"` (ChaCha8Rng), so it is deterministic per seed and command log.
    No recharge while the battery is flat. Silent running may pause charging (open question, default: no).
  - **Approximate gauge:** the player sees only `gauge_segments` (default 5) lit segments, a lagging,
    quantised view of the charge, and a "ready" lamp per ping kind that lights only once the charge is
    *certainly* enough (the lamp lights up to one segment late, never early). The exact charge is never shown.
  - A ping command with too little charge is refused: no emission, a soft "dry click" event for the audio
    phase (P5), and a `PingRefused` entry in the fair observation.
  - Agent parity (ADR 0008): the fair observation carries the same segments and lamps as the human HUD, not
    the exact charge or the rate factor; those go only in the oracle channel. Capacitor state (charge, rate
    factor, RNG stream position) is hashed in `DeterminismSystems::Contribute`.
  - The phase-1 sandbox keeps unlimited pings (it is a tuning tool); a sandbox toggle may enable the capacitor.
- **Acceptance:** a Pulse, then holding the Pulse command, fires the next one between `0.8 x` and `1.2 x`
  `full_charge_s` later, and the exact time differs across seeds but is identical for the same seed and command
  log (replay). A Tick is ready again after about `0.15 x` the full time. The ready lamp never lights while a
  ping would be refused. A flat battery stops charging.
- **Tests:** charge/spend arithmetic, jitter bounds and per-seed determinism (proptest), refusal path through
  `PendingCommands`, lamp-never-early property, fair vs oracle observation contents, replay round trip.

### P2-18 · Passive ambient sweep
- **Depends:** P2-09 (the streamed active slice), P2-17 (the dive's sound and capacitor loop it complements).
- **Paths:** `crates/pinger_acoustics/src/passive.rs`, `crates/pinger/src/perception/passive.rs`,
  `crates/pinger/src/crt/passive.rs`, `assets/shaders/crt_composite.wgsl`, `crates/pinger/src/perception/scope.rs`,
  `crates/pinger_agent_protocol/src/observation.rs`, `crates/pinger/src/agent/observe.rs`, `assets/tuning/passive.ron`
- **Why (the user's first dive, 2026-12-12; decided by the project lead and the user):** between pings the scope
  was completely black, which was too intimidating to play. Of three options the user chose an **ambient sweep**
  (rejected: "contacts only", bearing smears of noise sources without walls; "quiet auto-ping", a weak periodic
  ping creatures can hear), **masked by the sub's own noise** (rejected: a fixed range; "off while thrusting").
  The feel stays darkness between pings, short glow, partial information and waiting: the sweep is a reassurance,
  not a light (open questions Q27, Q28; GDD review B11).
- **Spec:**
  - A slow, silent beam: one turn per `period_s` (10 s), clockwise north-up from bearing 0, cut into
    `rays_per_turn` (720) fixed rays. It makes no `Emission`. Each ray marches the **active slice** (the trench's
    streamed window, so identical on the CPU and GPU backends) to the **first** solid cell (occlusion) within the
    range. A hit paints a world-anchored dot unless it drops out; the dot is jittered (uniform in a disc), its
    strength `dot_brightness · reflection^reflectivity_exponent · (1 − range_falloff · (d / range)²) ·
    (1 ± brightness_jitter)` (silt dimmer than rock, metal a little brighter, from `materials.ron`), and it fades
    linearly to dark over `fade_s` (8 s, at most `period_s`).
  - **Masking:** the power sum in dB of the sub's own emissions in force this tick (continuous sources, plus
    impulses within their `duration_s`, own pings included) sets the range, linear in dB from `full_range_m`
    (30 m) at ≤ `quiet_db` (102) to `min_range_m` (4 m) at ≥ `deaf_db` (130); dropout and jitter grow with it from
    a quiet floor. A sound is the sub's own when it starts within a hull length of the sub.
  - All randomness from a ChaCha8 stream per tick, `seed.derive("perception/passive").derive_index(tick)`. The
    sweep state (beam, range, dots, impulses in force) is hashed.
  - The scope draws the dots and a barely visible beam line in green by `max` with the phosphor, through the same
    tone curve, mapping and curvature (its own uniform and texture; not `CrtOverlay`). The CPU scope raster draws
    them the same way. Outside a dive, or with both brightnesses 0, nothing changes.
  - Fair observation `passive`: beam bearing (1°), range (0.5 m), visible dots relative to the sub (east, north,
    0.5 m) with their displayed brightness byte; `ObsConfig.passive_dots` turns the dot list off. Never the
    material or an unjittered wall position, never anything beyond the range.
- **Acceptance:** sitting still near a wall of `test_sector`, dots appear on it within a turn and none behind it;
  full throttle shrinks the observed range; dots are gone `fade_s` after they were painted; same seed and commands
  give identical observations, and replays match. The `waypoint_pilot` gate still passes.
- **Tests:** range vs dB (quiet, half, full, clamp), own-noise sum and impulse durations, a ping deafening it, ray
  marching, occlusion, range limit, fade, material brightness, determinism, bounded buffer, `validate`; layout of
  `PassiveParams` against the WGSL (naga); headless `crates/pinger/tests/passive_sweep.rs` through commands
  (wall within a turn, nothing behind it, throttle and ping shrink the range, fade, determinism and replay,
  checksum, CPU raster draws it).

### P2-19 · Replay viewer
- **Depends:** P2-15 (transport, `.pingrec` from agent sessions), P2-16 (`waypoint_pilot` flights to watch)
- **Paths:** `crates/pinger/src/viewer/` (new), `crates/pinger/src/agent/transport.rs`, `crates/pinger/src/cli.rs`,
  `crates/pinger/src/main.rs`, `crates/pinger/src/runtime.rs`, `scripts/watch-bot.sh`, `scripts/replay-video.sh`,
  `docs/controls.md`, `docs/agent/README.md`
- **Why (user request, 2026-12-12):** agent and bot runs produce replays nobody can look at; ADR 0008 R7 promised
  that replays play back in windowed mode for humans. The user chose **scope + spectator map** (open question Q29):
  the scope shows what the pilot saw, the map shows where it really went.
- **Spec:**
  - `pinger --replay FILE` (windowed) builds the app through `runtime::build_app` with the header's seed,
    tunables and wave backend (CPU recordings replay on the CPU, bit-exact), feeds commands through `ReplayFeed`
    (keyboard and gamepad never reach the rules), and checks every checkpoint checksum as it passes: a
    divergence shows "DIVERGED at tick N" and playback continues.
  - Viewer-only controls (`docs/controls.md`, "Replay viewer"): pause, single step, 0.25x to 16x and max,
    jumps of 10 s / 60 s, restart, backward seek (re-runs from tick 0 in a new window with a progress readout).
    Pacing is a viewer-side wall-clock accumulator outside the simulation.
  - Overlay in VT323: REPLAY, file, seed, channel, backend, time / total, tick, speed, state, checksum status,
    and the run's notes as subtitles that linger.
  - **Spectator map** (M: overview / follow / off): walls at the sub's depth over a plan of every depth, the
    true track coloured by depth, sub position and heading, pings by kind, impacts and refused pings, depth
    gauge with the thermocline. Oracle presentation for human viewing only (ADR 0008 amendment): nothing in
    `perception`, `agent` or the protocol reads it. Without a sector it shows the track only.
  - `--agent stdio|tcp` sessions write a `.pingrec` when they end (close, reset, disconnect, EOF, after a game
    panic) to `out/agent-sessions/<utc>-seed<N>-pid<P>-s<K>.pingrec` (`--record-dir DIR`, `--no-record`); the
    path goes to stderr. `save_replay` is unchanged.
  - `--headless gpu --replay FILE --export-frames DIR [--export-fps --export-speed --export-from-s
    --export-to-s]` writes the same view as numbered PNG files; `scripts/replay-video.sh` encodes them with ffmpeg.
  - `scripts/watch-bot.sh [SEED] [--video OUT.mp4]` flies `waypoint_pilot` over the test sector route and opens
    the viewer (or renders a video).
- **Tests:** CLI parsing and validation; auto-record process tests over stdio and TCP whose files replay-verify;
  pure pacing, note-linger and map-raster tests; viewer playback at 1 to 2000 ticks per update gives the
  recorded checksums; seek and restart land on the same state as straight playback; notes are active at their
  tick; the spectator log of a scripted dive; viewer state never feeds the checksum; nothing agent-facing names
  the viewer; the committed bot briefing fixture equals the generated one; `gpu_export_writes_png_frames`.
- **Acceptance:** `scripts/watch-bot.sh 16` flies the route and opens a viewer in which the route, the pings and
  the notes can be followed, at any speed, with checksums ok to the end.
