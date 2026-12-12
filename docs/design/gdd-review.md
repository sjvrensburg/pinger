# GDD v0.2 review

Review of [`pinger_game_design_document_v0_2.md`](pinger_game_design_document_v0_2.md),
done 2026-12-12 while scaffolding the project. The GDD stays the source of
truth for *what* the game is. This file records where the implementation plan
departs from it or fills a gap, and why. Each change is backed by an ADR in
[`docs/adr/`](../adr/) or a question in [`open-questions.md`](open-questions.md).

Verdict: the pillars, premise and vertical-slice scope are strong and
buildable. The technical section (sections 9–10) needs correcting before
anyone implements it literally. Its shader code has real bugs, the storage
estimate is about 8x too large, and it describes a Bevy render API that
Bevy 0.20 no longer has.

---

## A. Technical corrections (these block phase 1–2 if ignored)

### A1. Bevy 0.20 has no `RenderGraph` `Node` trait to implement → ADR 0002

The GDD says "custom `RenderGraph` `Node`". In Bevy 0.20.1 the render graph
is a **schedule**: compute work is an ordinary system added with
`.add_systems(RenderGraph, my_pass.before(camera_driver))` that takes a
`RenderContext` parameter. GPU→CPU readback is the built-in
`Readback` component with a `ReadbackComplete` observer, so we do not need a
hand-written `map_async` staging buffer. The reference examples are
`compute_shader_game_of_life.rs` and `gpu_readback.rs` at tag `v0.20.1`
(`scripts/fetch-bevy-ref.sh`). Bevy's own examples now use `.wesl`; we keep
plain `.wgsl` so naga can validate the shaders offline.

### A2. Sector storage is ~1.6 GB per sector as written → ADR 0005

`AcousticCell` is 4 × f32 = 16 B. 1024 × 1024 cells × 100 slices × 16 B is about
**1.68 GB** for one sector. Reflection, absorption and noise depend only on the
material, so a cell needs just a material id (u8) and a quantised density (u8),
2 B per cell. Store slices in 32 × 32 tiles and keep uniform tiles (solid rock,
open water) as a single value. Material parameters move into a small, tunable
`MaterialPalette`, which `pinger_core::material` already implements.

### A3. FDTD shader bugs (`fdtd_wave_step.wgsl` in GDD section 10)

1. **Wrong boundary condition.** `sample_pressure` returns `0.0` for wall cells.
   That is a Dirichlet (pressure-release) boundary, which inverts the phase of
   each reflection. The comment says Neumann/Robin. Rock in water is acoustically
   hard, so it should mirror the centre pressure (Neumann) and scale it by the
   material's reflection coefficient.
   *Correction found in P1-02 (2026-12-12):* scaling the mirrored pressure
   (`p_j_eff = R·p_i`) is a purely reactive (Robin) boundary. It conserves
   energy, so every wall still reflects with amplitude ≈ 1 and `R` only shifts
   the phase: silt would ring like metal. The solver instead uses a rigid
   mirror (`p_j_eff = p_i`) plus a resistive face loss `wall_loss` added to the
   cell's damping per solid neighbour (since P1-15, per wall link of the
   isotropic 9-point stencil, weighted 4/6 per face and 1/6 per diagonal),
   calibrated so the reflected amplitude is
   `R` at a reference wavelength of 10 cells (`FdtdParams::wall_ref_wavelength_cells`).
   It is still mildly wavelength-dependent (rock 0.87–0.92 at 6–12 cells,
   silt 0.41–0.24). The palette upload therefore carries a precomputed
   `wall_loss` per material (`GpuMaterial`, 32 B × 8 slots). See
   `pinger_acoustics::fdtd` module docs.
2. **Frame mismatch while scrolling.** The kernel reads wave state at
   `coord + sub_world_delta`, but it reads the material map at `coord` in one
   place and at the shifted coordinate in another, so walls and waves fall out
   of register for any frame in which the window moves. The fix is to address
   the window **toroidally** and anchor it to the world, with a sponge
   (absorbing) border. No per-frame shift is needed then. → ADR 0003.
3. **Out-of-bounds `textureLoad`.** Neighbour material reads at the grid edge
   are not clamped, and WGSL returns an indeterminate value for them.
4. **Sources inject a constant every step.** `amplitude * falloff` is added on
   every substep, `frequency_hz` is never used, and the result is DC build-up.
   Pings need band-limited, zero-mean source waveforms (Ricker wavelet) applied
   as soft sources over a few dozen substeps.
5. **The damping form is ad hoc.** Multiplying the whole update by `damping`
   couples absorption to the time step. Use the standard damped scheme:
   `p⁺ = (2p − (1−σ)p⁻ + C²∇²p) / (1+σ)`.
6. **`clamp(p_next, -4, 4)`** hides instability instead of revealing it. Keep it
   only as a debug assertion.
7. **The shimmer hash** `sin(dot(cell + time, …))` loses precision as `time`
   grows. Use an integer hash of (cell, frame).
8. **Textures vs buffers.** Ping-pong `rg32float` storage textures work, but
   storage buffers with toroidal indexing are simpler, avoid format-support
   questions, and match the CPU reference layout byte for byte. Use buffers for
   simulation state and textures only for display.

### A4. Phosphor shader bugs (`phosphor_display.wgsl`)

1. **Instantaneous `|p|` flickers.** Pressure oscillates, and several substeps
   run per displayed frame. Accumulate a per-frame **envelope** (max `|p|`
   across the frame's substeps) and drive the phosphor from that.
2. **Ghost texture resolution mismatch.** The ghost slices are 256², but the
   shader indexes them with 512² coordinates, so three quarters of the reads
   fall out of bounds. Sample them at `coord / 2` or with a sampler.
3. **The ghost test compares the wrong channels.** `abs(ghost.r - mat.r)` mixes
   *density above* with *density here*. That is intended, but it lights up
   every open-water cell whenever the slice above is solid. Contours should
   trace the **edges** of the ghost slice's solid region, not every place where
   the two slices differ.
4. **The dash pattern crawls.** `gid.x + gid.y` belongs to the window, so the
   dashes crawl as the window scrolls. Use world cell coordinates.

### A5. Sound speed and time scale need a decision → ADR 0004

With 1 m cells at the real 1,500 m/s, a ping crosses the 256 m half-window
in 0.17 s. That is unreadable and would need about 37 substeps per frame.
The plan runs the simulation at a tunable **game sound speed**: 90 m/s,
chosen 2026-12-12 (about 2.8 s to the window edge, 3 substeps per frame),
lowered to 60 m/s after the M1 sandbox playtest (about 4.3 s, 2 substeps),
and back to 90 m/s with Courant 0.8 after the P1-16 phosphor fix (P1-17:
about 2.8 s, 1.875 substeps per frame; absorption, sponge and sources are
rescaled with the Courant number, so ranges do not depend on it).
It stays a playtest dial within 30–240 m/s. The plan also makes AI
hearing, audio delay and echo timing use the same value. This turns the
travel time of sound into a mechanic: creatures react when the wavefront
*arrives*. 1 m cells resolve only about 10–15 Hz wavelengths at that speed,
so the simulation is a stylised visual and gameplay model, not physical sonar.
Write the docs, tooltips and the success criteria with that in mind.

### A6. A 2D slice cannot carry sound vertically or past the window → ADR 0006

The FDTD runs on **one** horizontal slice, 512 m across. It cannot model:
hearing across thermoclines, the Listener 30 m below, SOFAR channels, or any
creature outside the window. These have to be **analytic**: a source-level /
transmission-loss "acoustic ledger" (dB), plus thermocline crossing loss
(`pinger_trench::thermocline`, already implemented). Plan: the ledger
decides hearing everywhere and records the true origin. The GPU readback adds
in-slice occlusion and reverberation for listeners inside the window. That
also gives AI tests a deterministic oracle.

### A7. Smaller technical notes

- `hrtf` crate → not needed. `bevy_seedling` 0.9 has an `hrtf` feature
  (`firewheel-ircam-hrtf`). Check the IRCAM data licence before shipping (P5-09).
- `bevy_audio` must be **disabled**: it conflicts with Firewheel. The workspace
  already builds Bevy with `default-features = false, features = ["2d","ui","png"]`.
- `fdtd` must be deterministic for the procgen readability check (P4-07). The
  CPU reference is canonical, and GPU parity is tested within a tolerance.
- Slices every 5 m against ≥15 m clearances means a main shaft is only 3 slices
  tall. Linear interpolation of density is fine, but the fathometer must
  interpolate the 0.5 crossing rather than snap to a slice (P2-03).

---

## B. Design gaps to fill (defaults chosen so agents are not blocked)

| # | Gap | Default the plan uses | Where |
|---|-----|-----------------------|-------|
| B1 | **No numeric exposure model.** "Pulse = very high exposure" has no unit. | dB source levels per emitter; creature hearing thresholds; ambient masking. Tunable RON. | P2-07, P3-01 |
| B2 | **Sub steering model unspecified.** Sweep is a "forward cone", so the sub has a heading. | **Decided 2026-12-12:** heading + throttle (yaw thrusters), no strafe. | P2-05 |
| B3 | **What happens when caught?** No fail-state design. | Latcher: noise + slow hull damage. Listener contact: one heavy hit, then implosion if hull < threshold → dive failed (wreck persists, phase 7). | P3-06, P6-01 |
| B4 | **Resource numbers.** No battery, O2 or CO2 budgets. | First pass tuned so a 20-minute dive is comfortable with the scrubber on and about 6 minutes of scrubber-off margin. | P2-06 |
| B5 | **Saving.** | No mid-dive saves; save between dives (phase 7). The vertical slice has no saves. | P7 |
| B6 | **Photosensitivity.** CRT static bursts and flicker on thermocline crossings. | Settings for flicker intensity and static, both on by default but reducible. | P6-04 |
| B7 | **Readability metric** for the procgen check is undefined. | Wall-return coverage %, late reverberation clutter ratio, dead-zone %. Thresholds tuned in P4-08 batch runs. | P4-07 |
| B8 | **The Thermocline Drop needs a thermocline below the player.** | Procgen constraint: every chamber with a Listener patrol has a thermocline within 40 m of its floor, or a chimney through one. | P4-05/06 |
| B9 | **Sector size vs dive length.** A 1 km² × 500 m sector at crawl speed. | Vertical slice uses one 200 m band (GDD section 12). Campaign scale is re-planned after the playtest gate. | P6-08 |
| B10 | **Mimic false echoes vs no automap.** Players cannot tell a real wall from a fake one. | Mimic echoes get a learnable tell (a timing jitter and a slight spectral shift on the audio side). | Phase 8 |
| B11 | **Departure: passive listening is "safe but dim", not "safe but blind"** (pillar 2). In the user's first dive (2026-12-12) the scope was completely black between pings, which was too intimidating to play. | **Decided 2026-12-12:** a slow, silent ambient sweep faintly paints walls within ~30 m between pings, masked by the sub's own noise (the louder the sub, the shorter and grainier). It is far dimmer and less informative than any ping, and makes no sound, so pillar 1 ("to see is to be heard") still holds for seeing clearly. Open questions Q27, Q28. | P2-18 |

## C. Things that are good and should not be lost

- Pillar 1 ("to see is to be heard") maps cleanly onto a single emitter
  pipeline: the same emissions drive the visuals, the audio and the AI.
  Keep it a **single** pipeline (ADR 0006).
- Recorders that double as the tutorial are an elegant answer to "how do
  players learn the signatures".
- The vertical slice is well scoped and has falsifiable success criteria.
  Keep the go/no-go gate (P6-08).

## D. Editorial

- Section 10 still says "Moving from Godot 4". Drop that from v0.3.
- The section 12 milestone table and the WGSL listings will go stale. In v0.3,
  point to `docs/plan/` and `assets/shaders/` instead of embedding code.
