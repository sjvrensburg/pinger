# Open questions

Questions an agent must **not** resolve on its own. Each has a default, so
work is not blocked. The owner (project lead) answers by moving the question to
**Decided** and, if it changes the architecture, updating an ADR.

## Open

| # | Question | Source | Default until answered | Blocks |
|---|----------|--------|------------------------|--------|
| Q1 | Ending: the two-pinger surface beacon, or the bleaker "ordered to scuttle"? | GDD 13.1 | Two-pinger ending | Phase 9 |
| Q2 | Permadeath: replacement hull + persistent wreck by default, plus an optional single-hull hardcore mode? | GDD 13.2 | Yes to both | Phase 7 |
| Q3 | Moss: loyal, or complicit? | GDD 13.3 | Loyal | Phase 9 |
| Q4 | Cockpit diegesis: CRT only, or glance away at breakers and leak patches? | GDD 13.4 | CRT only for the vertical slice | Phase 7/11 |
| Q5 | Opt-in microphone input feeding the hull noise bus? | GDD 13.5 | Out of scope until after phase 8 | Phase 11 |
| Q12 | Phosphor at walls (P1-04): light the water cell along the wall (1-cell outline), or also copy the edge glow onto the solid cell (2-cell outline, glow inside the rock)? | P1-04 | Water cell only; solid cells stay dark. Revisit in the P1-11 sandbox pass if outlines read too thin | P1-11 |

## Decided

| # | Question | Decision (2026-12-12, project lead) | Recorded in |
|---|----------|-------------------------------------|-------------|
| Q6 | Game sound speed | **90 m/s**, kept tunable (30–240 m/s) and retuned by playtest | ADR 0004 |
| Q7 | AI perception model | **Analytic ledger + GPU refinement** inside the slice | ADR 0006 |
| Q8 | Steering | **Heading + throttle** (yaw thrusters), no strafe | review B2, P2-05 |
| Q9 | Minimum-spec GPU | **Mid-range integrated GPU** (Radeon 780M / Intel Arc iGPU class, 2023+) at 1080p60. Budgets assume ~2× headroom on the dev box. | `docs/architecture.md` |
| Q10 | Licensing | **Proprietary code** (all rights reserved, `LICENSE`). **Permissive third-party assets only**: CC0, public domain, CC-BY, OFL. No share-alike or non-commercial assets. | `LICENSE`, `assets/LICENSES.md`, `AGENTS.md` |
| Q11 | Binary assets | **git-lfs for asset file types**, configured now via `.gitattributes`. Small test-map PNG files are exempt. | P0-03, `.gitattributes` |
| — | Wave window scrolling | World-anchored wrap-around window with absorbing border | ADR 0003 |
| — | Trench storage | 2-byte cells in 32×32 tiles + material palette | ADR 0005 |
| — | Audio stack | bevy_seedling with its built-in HRTF | ADR 0007 |
| — | Headless agent play: what agents see | Player-fair by default; oracle opt-in, flagged, never mixed | ADR 0008 |
| — | Headless agent play: interface | Rust session API + JSON-lines (stdio/TCP) + MCP server | ADR 0008 |
| — | Headless agent play: sim backend | Both CPU and GPU-offscreen; CPU default for batches | ADR 0008 |
| — | Headless agent play: timing | From phase 1; every phase has an agent gate | ADR 0008 |
| — | Wall reflection model (implementation, P1-02) | Rigid mirror + calibrated resistive face loss instead of `R·p` mirroring, which cannot reflect with amplitude `R` | review A3.1, `pinger_acoustics::fdtd` |
| — | FDTD quiescence (implementation, P1-02) | `step()` also skips when the field is at rest (max \|Δp\| < ε), because a non-zero-sum source leaves a permanent DC offset. Waveforms (P1-03) and noise sources must be zero-mean | `pinger_acoustics::fdtd` |
| — | Measurement wavelength (implementation, P1-02) | Speed/isotropy ±3 % hold at ≥ 10–12 cells, not at 6–8 (stencil dispersion ≈ 5–6 %). P1-03 keeps the 6-cell minimum but should prefer ≥ 8 for Sweep/Pulse | P1-02 tests |
| — | Initial tunable load (implementation, P0-05) | Read synchronously at app build, not by waiting in Boot for an async load, so tick 1 is identical in every run | `crates/pinger/src/tuning.rs` |
| — | Test cavern vent (implementation, P1-08a) | The vent is a solid chimney of `MaterialId::Vent` (reflects and absorbs like the palette says). The fixture emits no noise; vent noise sources come from whoever owns ambient sound, placed at `TestCavern::VENT` | `pinger_acoustics::fixtures::TestCavern` |
| — | Test cavern fissure (implementation, P1-08a) | 12 cells wide (2 Tick wavelengths, 1 Pulse wavelength) and bent twice. A rigid-walled channel has no cutoff for its plane mode, so Sweep and Pulse still enter it; they lose more only through the bends and the wall loss along the sides. P1-03/P1-11 judge whether that reads as "Tick territory" | `pinger_acoustics::fixtures::TestCavern` |
| — | Phosphor model (implementation, P1-04) | Edge cells take gain **and** hold from the strongest neighbouring reflector; per-frame decay factors `decay_per_s^(dt/hold)` are precomputed per palette slot in deterministic `f64` (no libm) and uploaded, so the kernel has no `pow`. `echo_delayed_reveal` delays only edge cells, never open water or amber; a stronger strike restarts the countdown. Glow starts at the end of the frame a strike happens in (≤ 1 frame of decay late, ≈ 2 % at 30 fps) | `pinger_acoustics::phosphor` |
