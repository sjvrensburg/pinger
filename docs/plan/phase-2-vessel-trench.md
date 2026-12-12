# Phase 2: 2.5D trench, sub controller & fathometer (GDD M2)

Goal: fly a sub through a hand-built **3D** sector. Depth changes the active
slice, ghost contours show what lies 15 m above and below, and the fathometer
strip keeps the player off the ceiling.

Pure tasks (P2-01…P2-07) can start as soon as phase 0 is done, in parallel
with phase 1. Bevy tasks (P2-08…P2-13) need phase 1's wave plugin.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P2-01 | `TrenchSectorVolume`: tiled 2-byte cell storage | P0-01 | C | todo |
| P2-02 | Slice windows: interpolated active slice + ghost slices | P2-01 | C | todo |
| P2-03 | Fathometer column query + `DensityField` trait | P2-01 | C | todo |
| P2-04 | Hand-built 3D test sector fixture | P2-01 | C | todo |
| P2-05 | Vessel motion model: heading/throttle, cavitation, ballast, buoyancy, collisions | P2-03 | D | todo |
| P2-06 | Vessel resources: battery, O2/CO2, heater, hull, depth rating | P2-05 | D | todo |
| P2-07 | `Emission` type + vessel noise signature model | P2-05 | D | todo |
| P2-08 | Bevy vessel bridge: input actions, FixedUpdate model, emissions → wave | P2-05, P2-07, P1-06 | D | todo |
| P2-09 | Slice-window streaming to the GPU (z changes, strip scrolling) | P2-02, P1-06 | A | todo |
| P2-10 | Ghost contours (amber, dashed, world-anchored) | P2-09, P1-07 | A | todo |
| P2-11 | Fathometer strip | P2-03, P2-08, P1-07 | A | todo |
| P2-12 | Cockpit HUD gauges + phosphor typography | P2-06, P2-08 | D | todo |
| P2-13 | Collisions & hull impacts in-game (damage, impact emission, camera shake) | P2-08 | D | todo |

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
- **Spec:** `bevy_enhanced_input` 0.27 with a `Dive` input context. Actions: throttle (axis), yaw (axis), silent-running
  toggle, trim up/down, blow, flood, scrubber/heater/thruster toggles, ping Tick/Sweep/Pulse, manipulator (context).
  Gamepad and keyboard defaults are documented in `docs/controls.md`. `FixedUpdate` runs `pinger_vessel::step`.
  Emissions go into an ECS `Message`/event stream. The wave plugin consumes the in-slice ones (P1-06), and
  `WaveFocus` follows the sub.
- **Acceptance:** you can fly the sub in `test_sector` on keyboard and gamepad. Pings come from the sub's position and heading.
- **Tests:** a headless scenario: inject "flood" and the sub's depth increases. Inject "Sweep" and one Emission of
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
- **Paths:** `crates/pinger/src/fathometer/`, `assets/shaders/fathometer.wgsl` (or bevy_ui with a custom material)
- **Spec:** It takes the right 12 % of the screen. A scrolling depth-vs-time trace of the ceiling and the seabed
  comes from `column()` at the sub, sampled at 10 Hz and kept for 60 s. It also shows the sub caret at the current
  depth, a `v_z` vector, the red crush-depth line, shimmering thermocline bands, and vertical echo blips (P3-06
  feeds blips for vertical contacts; for now, blips are ceiling and floor returns after each ping, delayed by
  `2·d / c`). The depth scale auto-ranges ±50 m around the sub.
- **Acceptance:** in a panic ascent under the shelf, the ceiling trace warns before contact (≥ 2 s at max rise speed).

### P2-12 · Cockpit HUD
- **Paths:** `crates/pinger/src/hud/`, `assets/fonts/` (an OFL monospace font, licence recorded)
- **Spec:** Minimal phosphor-styled readouts for depth, heading, speed, battery, O2, CO2, hull, trim state and
  system toggles, plus warnings in amber or red. The layout must not cover the scope centre.
- **Acceptance:** every value updates live, and warnings appear at the P2-06 thresholds.

### P2-13 · In-game collisions & impacts
- **Paths:** `crates/pinger/src/vessel/`
- **Spec:** `StepEvents` impacts lead to hull damage (P2-06), an impact `Emission`, a short CRT jolt, and gamepad
  rumble (stub until P5-07).
- **Acceptance:** scraping a wall at crawl speed does no damage. Ramming at full speed does 10–20 %, tunable.
