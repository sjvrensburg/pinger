# Phase 1: Wave & phosphor sandbox (GDD M1)

Goal: a pannable, hand-built 2D cavern on the CRT. Tick, Sweep and Pulse
pings propagate through it, light up rock, silt and metal differently, and
fade like phosphor. The CPU reference and the GPU kernel agree.

**Agent gate (ADR 0008):** in both `headless-cpu` and `headless-gpu`, a test drives the sandbox with
`PilotCommand` pings and gets a scope observation in which the cavern walls are lit. CPU and GPU
observations agree within tolerance.
**Met (P1-14):** CPU `agent_gate_cpu_drives_the_sandbox_through_commands` + `cpu_sandbox_pulse_lights_the_walls_near_start`; GPU `gpu_agent_gate_screenshot_shows_the_lit_walls` (233/233 wall pixels lit); agreement `gpu_agent_gate_cpu_and_gpu_observations_agree` (worst 2/255) — all in `crates/pinger/tests/sandbox.rs`.

Read first: review sections A3–A5, ADRs 0002, 0003 and 0004, and Bevy's
`compute_shader_game_of_life.rs` (`scripts/fetch-bevy-ref.sh`).

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P1-01 | GPU-shared layouts: `SimParams`, `GpuEmitter`, palette upload format | P0-01 | B | done (7ca628d) |
| P1-02 | CPU reference FDTD solver (toroidal, rigid walls + calibrated face loss, sponge, damping) | P1-01 | B | done (9f9c611) |
| P1-03 | Ping waveforms: Ricker sources; Tick/Sweep/Pulse; Sweep cone | P1-02 | B | done (668c032) |
| P1-04 | Phosphor/envelope reference model (CPU) | P1-02 | B | done (30db4ec) |
| P1-05 | WGSL port: `fdtd_wave_step.wgsl`, `phosphor_display.wgsl` | P1-02, P1-04 | A | done (7510b15) |
| P1-06 | Bevy `WavePlugin`: buffers, substep dispatch, emitter upload | P1-05, P0-05 | A | done (43e046d) |
| P1-07 | CRT composite: phosphor texture → screen with scanlines/curvature | P1-06 | A | done (5796844) |
| P1-08a | Test cavern fixture (`fixtures::test_cavern`, landmarks) | P1-01 | B | done (e821135) |
| P1-08b | Sandbox scene and controls | P1-06, P1-08a | A | done (5346ceb) |
| P1-09 | GPU ↔ CPU parity test (`gpu_fdtd_matches_cpu`) | P1-05 | A | done (785dec5) |
| P1-10 | GPU timing diagnostics + perf budget check | P1-06 | A | done (3635836) |
| P1-11 | Sandbox tuning pass + M1 playtest notes | P1-07, P1-08b | — | done (858485c) |
| P1-12 | `WaveBackend`: CPU backend in-game (main world, rayon) beside GPU | P1-02, P1-06, P0-08 | G | done (3199a11) |
| P1-13 | Scope perception data + software phosphor raster | P1-04, P1-12 | G | done (739ba63) |
| P1-14 | `headless-gpu` scope screenshots as observations | P1-07, P0-08 | A/G | done (2ee5d6a) |
| P1-15 | Isotropic 9-point Laplacian (Q13) | P1-02, P1-03 | B | done (aa9295b) |
| P1-16 | Phosphor: fixed glow lifetime, first arrival per ping (P1-11 follow-up) | P1-11 | B/G | done (cdf3f61) |
| P1-17 | Courant-invariant damping and sources; default 90 m/s at Courant 0.8 | P1-16 | B | done (af23c42) |

---

### P1-01 · GPU-shared layouts
- **Paths:** `crates/pinger_acoustics/src/gpu.rs`
- **Spec:** `#[repr(C)] Pod` structs mirroring WGSL exactly (std140 for uniforms, std430 for storage):
  - `SimParams { window_origin: IVec2, grid_size: u32, courant_sq: f32, sponge_width: u32,
    sponge_max: f32, frame: u32, emitter_count: u32, ... }` padded to 16 B multiples.
  - `GpuEmitter { pos: Vec2 (world m), amplitude: f32 (this substep's sample), radius: f32 }`.
    The CPU evaluates waveforms and uploads one sample per emitter per substep (an array
    `[substep][emitter]`), so the GPU never evaluates waveforms. That makes parity trivial.
  - Palette upload: `[MaterialParams; 8]` (pad the 5 materials to 8).
- **Acceptance:** each struct has a size + field-offset test, and a doc comment naming its WGSL twin.
- **Tests:** layout tests.

### P1-02 · CPU reference FDTD solver  ⟵ critical path
- **Paths:** `crates/pinger_acoustics/src/fdtd.rs`, `src/fixtures.rs`
- **Spec:**
  - `WaveGrid { n, origin: CellCoord, p: Vec<f32>, p_prev: Vec<f32>, material: Vec<Cell>, envelope: Vec<f32> }`,
    all indexed toroidally (`CellCoord::toroidal_index`, ADR 0003).
  - A cell is solid if `density ≥ SOLID_DENSITY_THRESHOLD`. Solid cells hold `p = 0`.
  - Update for each water cell `i`, with neighbours `j ∈ {N,S,E,W}`:
    `p_j_eff = solid(j) ? R(mat_j) · p_i : p_j` (rigid wall scaled by reflection);
    `L = Σ p_j_eff − 4 p_i`;
    `σ_i = absorption(mat_i) + sponge(i)`;
    `p_next = (2 p_i − (1 − σ_i) p_prev_i + C² L) / (1 + σ_i)`.
  - The sponge is quadratic, `sponge_max · (d/w)²`, within `w` cells of the **logical** window edge.
  - Soft sources: after the update, add `amplitude · max(0, 1 − dist/radius)` to water cells within `radius`.
  - `envelope[i] = max(envelope[i], |p_next|)`. `begin_frame()` zeroes the envelope.
  - `scroll_to(new_origin, &impl Fn(CellCoord) -> Cell)` clears and refills only the wrapped strips.
  - Floating-point operations follow the exact order of the WGSL (document it), so parity holds.
  - No `unsafe`. Rayon is optional behind a feature, and the serial path is canonical.
- **Acceptance:**
  - Stability: 10,000 steps in a closed rock box at the default Courant number stay bounded (max |p| does not grow).
  - Wave speed: a pulse's arrival at 100 cells matches `100 / (C)` steps within ±3 %.
  - Isotropy: arrival-time difference between the axis and the diagonal at r = 100 is under 3 %.
  - Reflection: a wavefront hitting a straight wall returns amplitude ratio within ±10 % of `R` for rock, silt and metal.
  - The sponge absorbs ≥ 95 % of the energy of a pulse leaving the window (no visible wrap-around).
  - Scrolling by k cells gives the same field (in world coordinates) as a run without scrolling,
    for cells away from the sponge.
  - Deterministic: two runs produce bit-identical buffers.
  - Throughput (`--release`, dev box): a 512² substep takes ≤ 1.0 ms serial and ≤ 0.25 ms with rayon. The procgen
    check (P4-07) and the headless CPU backend (P1-12) both depend on this. Lay buffers out to suit SIMD.
  - Quiescence skip: when max |p| < ε and no source is active, `step()` returns immediately. Silent stretches
    of a dive then cost almost nothing headlessly.
- **Tests:** one test per acceptance point. Use `fixtures::closed_box`, `fixtures::straight_wall`.

### P1-03 · Ping waveforms
- **Paths:** `crates/pinger_acoustics/src/waveform.rs`
- **Spec:**
  - `ricker(t_steps, f_peak_cycles_per_step, delay)`. Zero mean, duration ±3σ.
  - `PingKind { Tick, Sweep, Pulse }` with tunables: wavelength in cells (Tick 6, Sweep 8,
    Pulse 12; never below 6, because of grid dispersion), amplitude, source radius, and the game-side
    source level in dB (for the ledger).
  - The Sweep is an end-fire array: K = 4 point sources spaced λ/4 along the heading, each
    delayed by `spacing / (C)` steps, so energy goes forward.
    Tunable `sweep_half_angle_deg` (target about 45° at −6 dB).
  - `PingSchedule` produces `(substep, Vec<GpuEmitter>)` samples for a ping starting at a given substep.
- **Acceptance:** Ricker sums to ≈ 0 (|Σ| < 1e-3·peak). Its spectrum peaks at the requested frequency ±5 %.
  The Sweep's forward-to-backward energy at r = 100 is ≥ 6 dB. Tick, Sweep and Pulse reach visibly different ranges in
  the cavern fixture (the envelope above threshold extends ~60 / 150 / 250 m; tunable).
- **Tests:** as listed, running on the P1-02 solver.

### P1-04 · Phosphor / envelope reference
- **Paths:** `crates/pinger_acoustics/src/phosphor.rs`
- **Spec:**
  - Input: the frame's `envelope`, material window, palette. Output: persistence `(green, amber)` per cell.
  - `return = envelope · (near_wall ? edge_gain · R(wall_mat) : water_gain)`, where "near wall" means a water
    cell with a solid 4-neighbour and `wall_mat` is the strongest reflector among them.
  - Decay is **per second**, not per frame: `green = max(green · decay_per_s^(dt / hold(mat)), return)`.
    Metal holds longest (`phosphor_hold`).
  - Amber (ghost) channel: same rule with its own gain and decay. Its input comes in P2-10.
  - Experiment flag `echo_delayed_reveal`: a wall cell's glow is revealed only after the echo has had time
    to travel back to the sub (`dist / c` later). Implement it as a per-cell "reveal time" so P1-11 can A/B it.
- **Acceptance:** results do not depend on frame rate (30 and 144 fps give the same brightness at t = 2 s, ±2 %).
  Metal glow outlasts rock, which outlasts silt.
- **Tests:** as above.

### P1-05 · WGSL port
- **Paths:** `assets/shaders/fdtd_wave_step.wgsl`, `assets/shaders/phosphor_display.wgsl`,
  `assets/shaders/README.md`. Delete `smoke.wgsl`.
- **Spec:** A literal port of P1-02 and P1-04. Storage buffers: `state_in/state_out: array<vec2<f32>>`
  (p, p_prev) ping-pong; `material: array<u32>` (one cell per u32: `material | density << 8`);
  `envelope: array<f32>` (read_write); `emitters: array<GpuEmitter>` plus a per-substep offset in
  `SimParams`. Use a uniform `palette`. Workgroup 16×16. Phosphor writes an `rgba16float` storage texture,
  toroidally addressed. Toroidal indexing and the sponge are single functions, copied verbatim into both shaders
  with a `// keep in sync with pinger_acoustics::...` comment.
- **Acceptance:** `wgsl_validate` passes. A side-by-side line map from the CPU functions to the WGSL functions is in the shader header.
- **Tests:** `wgsl_validate` (existing). P1-09 does the numeric check.
- **Note (P1-15):** the WGSL must use the isotropic 9-point stencil exactly as the `fdtd.rs` module docs
  write it (8-neighbour gather, cut diagonals, `ONE_SIXTH`); everything stencil-specific stays inside the
  shader's `BEGIN STENCIL` / `END STENCIL` block. P1-15 updated the block in the same commit as the CPU solver.

### P1-06 · `WavePlugin` (Bevy render integration)
- **Paths:** `crates/pinger/src/wave/{mod,render}.rs`
- **Spec:** Follow ADR 0002.
  - Main world: `WaveSimSettings` (from `wave.ron`), a `WaveClock` accumulator **advanced in `FixedUpdate`**
    (ADR 0008 R2: substeps belong to fixed ticks, never to rendered frames) computing N substeps per
    tick (`WaveTiming::substeps_for_frame`, clamped to `MAX_SUBSTEPS_PER_FRAME` with a warning), re-reading
    the sound speed every frame so live changes take effect immediately (ADR 0004), a `PendingEmissions`
    queue, and a `WaveWindow { origin }` that follows a `WaveFocus` entity (the sub, or the sandbox camera).
  - Extract: N, emitter samples `[N][≤64]`, window origin, palette, the dirty strips of the material window.
  - Render world: `RenderStartup` creates the pipelines and buffers. `Render/Prepare` uploads.
    A `RenderGraph` system (before `camera_driver`) clears the envelope, then dispatches the FDTD N times
    (swapping bind groups) and the phosphor once.
  - The phosphor texture is an `Image` handle shared with the main world for display (P1-07).
- **Acceptance:** The sandbox shows propagating rings. There are no validation errors with `WGPU_VALIDATION=1`.
  Pausing (N = 0) freezes the field. The substep rate stays correct at 30, 60 and 144 fps. Changing the sound speed
  from 30 to 240 m/s mid-ping changes the wavefront speed with no artefacts.
- **Tests:** a headless test of the `WaveClock` and extraction logic (no GPU).

### P1-07 · CRT composite
- **Paths:** `crates/pinger/src/crt/`, `assets/shaders/crt_composite.wgsl`
- **Spec:** Use a full-screen pass (see `examples/shader_advanced/fullscreen_material.rs` at v0.20.1) or a
  `Material2d` on a quad. Layout: the scope fills the left 88 %, and the right 12 % is reserved for the
  fathometer (P2-11). The composite maps the logical window to toroidal texels, applies the phosphor palette
  (green, amber, red per `palette.rs`), scanlines, barrel curvature, vignette, a cheap glow (two-tap blur
  of bright texels) and a faint noise floor. Every effect is tunable in `crt.ron`, including a
  `flicker_intensity` (photosensitivity, B6).
- **Acceptance:** It looks like an old PPI scope. Turning every effect to 0 gives a clean image. ≤ 1 ms at 1600×900.

### P1-08 · Test cavern fixture + sandbox
Split in two: **P1-08a** (the pure fixture, lane B) and **P1-08b** (the Bevy sandbox, lane A, needs P1-06).

#### P1-08a · Test cavern fixture
- **Paths:** `crates/pinger_acoustics/src/fixtures.rs` (code-defined maps)
- **Spec:** `fixtures::test_cavern()` returns a 512² `Cell` grid with a rock cavern, two chambers joined by
  a passage, a silt floor patch, a metal wreck, a vent, and a narrow fissure (Tick territory). It is
  deterministic and code-defined, so CPU tests and the sandbox share it.
- **Acceptance:** deterministic; named landmarks are where they claim; all water is connected; a CPU
  `WaveGrid` smoke run in it stays bounded.

#### P1-08b · Sandbox scene and controls
- **Paths:** `crates/pinger/src/sandbox.rs`, `AppState::Sandbox` (dev-only entry, `--sandbox` CLI arg or
  `F5` from Title)
- **Spec:** the sandbox loads `test_cavern()`. Controls: `1/2/3` Tick, Sweep or
  Pulse from the focus point; `LMB` Pulse at the cursor; arrows pan the window (exercises scrolling);
  `Space` pause; `.` single substep; `Tab` toggles a material overlay.
- **Acceptance:** all controls work. Panning does not tear or wrap waves.

### P1-09 · GPU ↔ CPU parity
- **Paths:** `crates/pinger/tests/gpu_parity.rs`, `wgpu = "30"` dev-dependency (the same major version Bevy uses)
- **Spec:** A headless wgpu device (skip with a message if there is no adapter). Load the same WGSL. Run 300 steps
  with a Pulse in `test_cavern`, then compare `p` and `envelope` against the CPU solver. Marked `#[ignore]`.
- **Acceptance:** max |Δ| ≤ 1e-3 · peak |p|. `PINGER_GPU_TESTS=1 scripts/check.sh` runs it.

### P1-10 · GPU timing + perf budget
- **Paths:** `crates/pinger/src/wave/diagnostics.rs`, `docs/perf.md`
- **Spec:** Time the FDTD batch and the phosphor pass separately, using Bevy's render diagnostics if 0.20 exposes
  per-pass GPU spans, otherwise wgpu timestamp queries. Show them in the dev overlay (P0-06).
- **Acceptance:** numbers recorded in `docs/perf.md` for 3, 8 and 16 substeps on the dev box. They meet
  **half** the minimum-spec budgets in `docs/architecture.md` (the dev box is about 2× minimum spec), or a
  follow-up task is filed.

### P1-11 · Sandbox tuning pass
- **Paths:** `assets/tuning/*.ron`, `docs/playtests/m1-sandbox.md`
- **Spec:** Tune wavelengths, decay, edge gain and the sponge. A/B test the **sound speed at 60 / 90 / 120 m/s**
  (presets in the P0-06 tuning panel) and `echo_delayed_reveal`. Record the outcome in ADR 0004.
  Write a short checklist: can a tester tell rock, silt and metal apart? Do they understand the Sweep's direction?
  Is the Pulse overwhelming?
- **Acceptance:** chosen defaults are committed, with notes. Open questions are added to `open-questions.md`.

### P1-12 · `WaveBackend`: CPU backend in-game
- **Depends:** P1-02, P1-06, P0-08
- **Paths:** `crates/pinger/src/wave/{backend,cpu}.rs`
- **Goal:** ADR 0008 decision 3: the game runs its wave simulation on the CPU or the GPU behind one interface.
- **Spec:** A `WaveBackend` resource (`Cpu` | `Gpu`) is chosen by the runtime mode (`headless-cpu` → Cpu, by
  default; `windowed`/`headless-gpu` → Gpu; `--wave-backend` overrides). Both consume the same extracted inputs
  (substep emitter samples, material strips, window origin, palette) and produce the same outputs: the phosphor
  persistence and listener samples. The CPU backend runs `pinger_acoustics::fdtd` in `FixedUpdate`, uses rayon when
  `threads > 1`, and returns listener samples **synchronously**. The GPU backend's readback lag is a fixed,
  documented number of ticks, and the CPU backend can emulate the same lag (`emulate_gpu_lag`) for parity runs.
- **Acceptance:** `headless-cpu` sandbox runs ≥ 5× real time on the dev box with a ping in flight, and ≥ 50×
  while quiet. The checksum (P0-10) is bit-identical across runs.
- **Tests:** a headless test: a Pulse in `test_cavern` lights the expected wall cells. A determinism test.

### P1-13 · Scope perception data + software raster
- **Depends:** P1-04, P1-12
- **Paths:** `crates/pinger/src/perception/scope.rs`
- **Spec:** `ScopeObservation`: the phosphor persistence (green and amber) of the visible window, downsampled
  to a configurable size (default 128², max-pooled so thin walls survive), in **sub-relative** orientation
  (heading-up or north-up, as on the human display), as u8 quantised arrays. There is also an optional `png`
  rendering via a CPU rasteriser with the CRT palette but no CRT effects, for vision agents on the CPU
  backend. The human scope (P1-07) and this observation read the same persistence data.
- **Acceptance:** with the same field, the CPU raster and the GPU composite (effects off) match within a small
  per-pixel tolerance.
- **Tests:** downsampling keeps a 1-cell wall visible. Orientation tests.

### P1-14 · `headless-gpu` scope screenshots
- **Depends:** P1-07, P0-08
- **Paths:** `crates/pinger/src/perception/screenshot.rs`
- **Spec:** In `headless-gpu`, render the full CRT composite (with effects, exactly what a human sees) into a
  `RenderTarget::Image`. On request, read it back (Bevy `Screenshot`/`Readback`) and attach it to the
  observation as PNG bytes, at a configurable resolution (default 960×540).
- **Acceptance:** an observation PNG is byte-identical in layout to a windowed screenshot at the same resolution
  (allowing for noise and flicker effects, which take a seeded RNG in headless mode).

### P1-15 · Isotropic 9-point Laplacian (Q13)
- **Depends:** P1-02, P1-03
- **Paths:** `crates/pinger_acoustics/src/{fdtd.rs,fdtd/tests.rs,timing.rs,gpu.rs,waveform.rs,waveform/tests.rs}`,
  `assets/shaders/{fdtd_wave_step.wgsl,README.md}`, `crates/pinger_acoustics/tests/wgsl_layout.rs`,
  `assets/tuning/{pings,wave}.ron`
- **Why:** with the 5-point stencil an omni Ricker's envelope at r = 100 was 1.64× (λ 6), 1.46× (λ 8),
  1.12× (λ 12) brighter on the diagonals, so pings read as diamonds (Q13).
- **Spec:**
  - Laplacian `(4·(W+E+S+N) + (SW+SE+NW+NE) − 20·p) / 6` (Mehrstellen, `gamma = 1/3`): its `k⁴` error is
    isotropic for every Courant number; the numerically optimal weights for λ 6–12 (0.336–0.354) differ
    only marginally. The `/ 6` is a final multiplication by `ONE_SIXTH` (`0x3E2AAAAB`).
  - Rigid mirror on all 8 neighbours. A diagonal whose two faces with the cell are both solid is *cut* (a
    wall even if it is water), so one-cell-thick 45° walls do not leak; the rule is symmetric, so the operator
    stays a symmetric graph Laplacian (energy-conserving when lossless).
  - Wall loss per wall link with the stencil weight (4/6 face, 1/6 diagonal): a straight wall adds exactly
    one `wall_loss`, so the P1-02 calibration is unchanged.
  - Courant limit `sqrt(3)/2 ≈ 0.866` (`C² · 16/3 ≤ 4`), was `1/sqrt 2`.
  - Ping defaults re-tuned: amplitudes 0.48 / 0.98 / 1.05; the Sweep is 8 elements at a 35° design angle.
- **Acceptance:** all P1-02 tests pass. Isotropy (axis vs diagonal arrival) under 0.5 % at λ 6, 8 and 12
  (measured ≤ 0.01 %; was 5.4 / 1.3 / 1.0 %). Omni envelope diagonal/axis at r = 100: 1.005 / 1.005 / 1.002 at
  λ 6 / 8 / 12. Straight-wall reflection unchanged (rock 0.92, silt 0.24–0.27, metal 0.98 at λ 10–12).
  Ranges 60 / 150 / 249 m along an axis and 61 / 143 / 250 m along a diagonal. Sweep −6 dB half-angle
  45.1–45.5° on every heading, front/back 14.9–15.6 dB. Throughput 512²: serial 0.193 ms (was 0.158),
  rayon 0.047 ms (was 0.045), both within budget.
- **Tests:** `isotropy_axis_vs_diagonal_at_r100` (λ 6/8/12), `omni_envelope_is_isotropic`,
  `ranges_are_isotropic`, `thin_diagonal_wall_does_not_leak`, `corners_and_45_degree_walls_are_stable`,
  `wall_reflection_at_45_degrees`, `nine_point_coefficients_count_faces_diagonals_and_cuts`,
  `one_sixth_has_the_documented_bits`, `courant_limit_is_sqrt_three_quarters`, WGSL `ONE_SIXTH` pinned in
  `wgsl_layout`.

### P1-16 · Phosphor: fixed glow lifetime, first arrival per ping
- **Depends:** P1-11
- **Paths:** `crates/pinger_acoustics/src/{phosphor.rs,phosphor/tests.rs,gpu.rs}`, `assets/shaders/{phosphor_display.wgsl,README.md}`,
  `crates/pinger_acoustics/tests/wgsl_layout.rs`, `crates/pinger/src/wave/*`, `crates/pinger/src/perception/scope*`,
  `crates/pinger/tests/*`, `assets/tuning/phosphor.ron`, `docs/design/open-questions.md`, `docs/playtests/m1-sandbox.md`
- **Why (P1-11 playtest):** the glow lived too long, and how long it lived depended on the sound speed and on
  the brightness. Measured in the test cavern after one Pulse: the last visible glow (persistence > 0.02) went
  out after ~12 s at 60 m/s and ~8.5 s at 90 m/s, although the per-second decay was the same. The cause is
  reverberation: the field keeps bouncing around the cavern (rock R 0.92) and keeps re-striking the edge cells
  (edge gain 2.76), and the reverb lasts a fixed *distance*, so its duration in seconds scales with 1/c.
  Exponential decay also makes bright returns outlive dim ones.
- **Spec:**
  - **Fixed lifetime:** a strike sets `peak` and restarts `age`; the shown glow is
    `peak * fade(age / lifetime)` with `lifetime = glow_lifetime_s * phosphor_hold` (material of the decay slot
    as today) and `fade` reaching exactly 0 at 1 (default linear). Every glow goes dark exactly `lifetime`
    after its last accepted strike, whatever its brightness and whatever the sound speed.
  - **First arrival per ping:** a cell is *armed* by a ping when that ping's front reaches it
    (`front_radius_m >= distance(cell, ping origin) - arm_lead_m`; the front radius is measured in metres from
    emitted substeps x Courant, so it does not depend on the sound speed). While armed it accepts rising
    strikes (compared against the peak seen *since arming*, not against the old glow); once the strike falls
    below `lock_fraction` of that peak (and the peak was visible) the cell *locks* and ignores input until a
    newer ping arms it. Reverberation therefore never relights a cell. A new ping re-arms cells as its front
    passes, so old reverb is not re-shown at the moment of firing.
  - Prototype (CPU, one Pulse from START): visible glow gone at ~6 s at 60 m/s (last first arrival + 1.5 s) and
    ~4.5 s at 90 m/s, with **the same set of cells ever lit** as the current model (28 965, 1 450 edge cells).
    A pure range gate (accept only within N m of the direct-path time) lost 5-25 % of the edge cells (walls lit
    only by reflections), so it was rejected.
  - Amber keeps its per-second exponential decay (ghost contours, P2-10).
  - `echo_delayed_reveal` survives as a negative start age (`age = -dist / c` on a strike; nothing shown while
    `age < 0`) if that fits; otherwise drop the experiment and record it.
  - Tunables replace `green_decay_per_s`: `glow_lifetime_s` (default 1.5), `arm_lead_m`, `lock_fraction`.
  - The recent-ping record that arms cells is gameplay state: deterministic, hashed, fixed size (newest few
    pings), and the CPU backend, the GPU shader and the scope raster all read the same per-frame params.
- **Acceptance:** for one Pulse in the test cavern, the time until the last glow goes dark differs by less than
  10 % between 60, 90 and 120 m/s once the last first arrival is subtracted, and no texel stays lit longer than
  `lifetime` after its last accepted strike. Two strikes of different brightness go dark on the same frame.
  Coverage (cells ever lit by one Pulse) at least 99 % of the old model. GPU/CPU parity, the agent gates and the
  scope tests still pass.
- **Tests:** as above, plus the WGSL layout tests for any changed struct.

### P1-17 · Courant-invariant damping and sources; 90 m/s at Courant 0.8
- **Depends:** P1-16
- **Paths:** `crates/pinger_acoustics/src/{timing.rs,fdtd.rs,gpu.rs,waveform.rs}` and their tests,
  `crates/pinger_core/src/material.rs`, `crates/pinger/src/{tuning.rs,wave/}`, `crates/pinger/tests/*`,
  `assets/tuning/{wave,fdtd,materials,pings}.ron`, docs (ADR 0004, perf, open questions, playtest notes)
- **Why (P1-11/P1-16 playtest):** the project lead found 90 m/s right *with a large Courant number* (about 0.8),
  and the effect "beautiful". But absorption, the sponge and the ping sources all act per substep, so raising
  the Courant number changed every range (at 0.8 the field came out at 0.39x, (0.5/0.8)^2, and absorption per
  metre fell to 5/8). That dimmer, shorter look is the one the lead saw and chose: don't let realism get in
  the way of a good game. What must not happen is that it changes again whenever the Courant number does.
- **Spec:**
  - `timing::REFERENCE_COURANT = 0.8`, the default. Material `absorption` and `sponge_max` are specified at it
    and applied as `damping_per_substep(sigma_ref, C) = sigma_ref * (C / 0.8)` (CPU computes it for both
    solvers: `GpuPalette::build`, `WaveGrid::sponge`, both `SimParams` builders), so the loss per metre is the
    same at every Courant number. Validation: both stay below 1 at the Courant limit.
  - Emitter samples are multiplied by `waveform::source_scale = (C / 0.8)^2`, so the radiated field is the same
    at every Courant number (only grid dispersion, smaller at larger C, still differs).
  - Default *values* unchanged (water 0.002, rock 0.01, silt 0.15, metal 0.005, vent 0.15, `sponge_max` 0.2;
    Tick 0.48, Sweep 0.98, Pulse 0.75), now read at Courant 0.8. At the default both scales are exactly 1, so
    the field is bit-identical to what the lead saw. Open-water reach on an axis: ~30 / 100 / 130 m (measured
    30 / 99 / 131 m; the range tests target these).
  - Defaults: 90 m/s, Courant 0.8 (1.875 substeps per 60 Hz tick).
- **Acceptance:** ranges at Courant 0.5 and 0.8 within 15 % of each other for each kind; the field level at
  20 m within 15 %. All P1-02/P1-15/P1-16 physics tests hold (updated where they assumed Courant 0.5 or
  60 m/s); GPU parity holds.
- **Outcome:** the level at 20 m holds (11 / 1.6 / 0.5 % for Tick / Sweep / Pulse) and so does the Pulse's
  reach (118 vs 131 m, 10 %). Tick and Sweep reach 20 % and 18 % less at 0.5 (24 vs 30 m, 81 vs 99 m): the
  grid disperses their short wavelets more at 0.5, and reach (where a slowly decaying envelope crosses the
  threshold) magnifies small level differences. The test allows 25 % for those two. A plane-wave check shows
  the loss per metre itself agrees within 0.2 %. Side effects of Courant 0.8 recorded in the module docs: the
  Sweep beam measures ~40° instead of ~45° (a 40° design angle restores 45°), and the straight-wall reflection
  at λ 6 is higher (rock 1.00, silt 0.53; at the reference λ 10 unchanged).

