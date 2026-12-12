# Performance measurements

The budgets are in `docs/architecture.md` ("Performance budgets"). They are set for the
**minimum spec**, a Radeon 780M-class iGPU at 1080p60. The dev box is about 2× faster, so on the dev box
each GPU figure must come in at **half** its budget. Re-measure on real minimum-spec hardware at P6-07.

## Dev box

- AMD Ryzen AI MAX+ 395 with the **Radeon 8060S** (Strix Halo iGPU), 124 GB of unified memory.
- Fedora 44, kernel 7.3.8, Mesa 26.2.8 **RADV**, Vulkan, through wgpu 30 / Bevy 0.20.1.
- Other agents' builds and game processes were running during these measurements (load average 10 to 35).
  The GPU numbers repeat to within about 10 % across runs. The CPU real-time factors are noisier.

## GPU wave backend (P1-10, 2026-12-12)

### Method

- **Timer.** Bevy's render diagnostics (`RenderDiagnosticsPlugin`) supply the timer. `dispatch_wave`
  (`crates/pinger/src/wave/render.rs`) opens these spans:
  - a `time_span` over all of the frame's wave work;
  - a `pass_span` per tick over that tick's N `wave_step` dispatches;
  - a `pass_span` per tick over its `phosphor_update`.

  Bevy turns each span into wgpu timestamp queries, reads them back a few frames later and converts
  them to ms with the queue's timestamp period. `crates/pinger/src/wave/diagnostics.rs`
  then republishes them as Bevy `Diagnostic`s, listed below. The F2 panel of `cargo dev` shows them.

  | Diagnostic | Measures |
  |---|---|
  | `wave/fdtd_ms` | one tick's substeps |
  | `wave/phosphor_ms` | one tick's phosphor update |
  | `wave/gpu_ms` | a frame's total wave work: material copies, clears, steps and phosphor |
  | `wave/substeps` | N |
  | `wave/substep_ms` | `fdtd_ms` / the recent mean N |

  If the adapter lacks `TIMESTAMP_QUERY`, `…_INSIDE_ENCODERS` or `…_INSIDE_PASSES`, Bevy records only
  CPU time and the GPU diagnostics stay empty.
- **Bench.** The bench is `gpu_perf_wave_substeps` in `crates/pinger/tests/wave_diagnostics.rs`, an
  `#[ignore]`d test (`PINGER_GPU_TESTS=1 scripts/check.sh` runs it). It runs `headless-gpu` with a
  **512² wave window** and the **1600×900** offscreen target. N per 60 Hz tick is set through
  `WaveTiming`:

  | N | Sound speed | Courant number |
  |---|---|---|
  | 3 | 90 m/s | 0.5 |
  | 8 | 240 m/s | 0.5 |
  | 16 | 240 m/s | 0.25 |

  The test asserts that every measured tick ran exactly N substeps.
- **Warm-up and averaging.** The bench first runs 30 ticks so the shaders and pipelines are ready. For
  each configuration it then runs **120 warm-up ticks** and clears the history, then measures **300
  ticks**. Results are the median, mean and nearest-rank p95 of every per-tick sample read back.

  Bevy keeps only the latest frame's results until the main world syncs them, so about 20 to 30 % of
  the samples are dropped. That costs samples but adds no bias.
- **Load.** There are two runs:
  - **Quiet:** no emitters.
  - **Pinging:** a Sweep every 4 ticks. A Sweep has 8 elements, so each substep row is 18 to 44
    emitters wide. That is far above normal play, and each `wave_step` cell then loops over the
    emitters.
- **Pacing.**
  - **Paced at 60 Hz** (`PINGER_PERF_PACE_HZ=60`): the GPU idles between frames and its clocks drop, as
    in the game. These are the numbers compared with the budgets.
  - **Back to back:** the GPU stays busy and clocked up, and the same work takes about 3.5× less time.
    This is the hardware's best case. It is not representative.

Reproduce:

```bash
PINGER_PERF_PACE_HZ=60 cargo test --release -p pinger --test wave_diagnostics -- --ignored gpu_perf --nocapture
cargo test --release -p pinger --test wave_diagnostics -- --ignored gpu_perf --nocapture   # back to back
```

### Results, paced at 60 Hz (release, ms of GPU time)

Two runs: each cell shows run 1 / run 2.

| N | Pings | fdtd median | fdtd p95 | Per substep | Phosphor median | Phosphor p95 | All wave work / frame (median) |
|---|---|---|---|---|---|---|---|
| 3 | no | 0.108 / 0.107 | 0.131 / 0.131 | 0.036 | 0.097 / 0.096 | 0.106 / 0.102 | 0.260 / 0.258 |
| 8 | no | 0.325 / 0.254 | 0.329 / 0.327 | 0.032–0.041 | 0.100 / 0.095 | 0.103 / 0.100 | 0.489 / 0.403 |
| 16 | no | 0.526 / 0.489 | 0.645 / 0.642 | 0.031–0.033 | 0.097 / 0.093 | 0.107 / 0.102 | 0.686 / 0.636 |
| 3 | yes | 0.142 / 0.144 | 0.175 / 0.166 | 0.047–0.048 | 0.097 / 0.092 | 0.103 / 0.100 | 0.294 / 0.292 |
| 8 | yes | 0.290 / 0.277 | 0.361 / 0.348 | 0.035–0.036 | 0.097 / 0.096 | 0.103 / 0.102 | 0.442 / 0.429 |
| 16 | yes | 0.563 / 0.534 | 0.709 / 0.682 | 0.034–0.035 | 0.096 / 0.093 | 0.107 / 0.099 | 0.714 / 0.683 |

Back to back (release, clocks up), quiet:

| N | fdtd median | Phosphor median | Per substep |
|---|---|---|---|
| 3 | 0.031 | 0.029 | 0.010 |
| 8 | 0.077 | 0.031 | 0.0097 |
| 16 | 0.130 | 0.028 | 0.0082 |

A debug build (`[profile.dev]` is optimised) gives about the paced numbers. Its frames take longer, so
the GPU idles in the same way.

### Against half the minimum-spec budgets

| Budget item (minimum spec) | Half (dev-box target) | Measured, paced, p95 | Result |
|---|---|---|---|
| FDTD 512², up to 8 substeps + envelope: ≤ 2.0 ms | ≤ 1.0 ms | 8 substeps: 0.33 quiet, 0.36 pinging | **met** (about 3× headroom) |
| (the 16-substep cap, same budget) | ≤ 1.0 ms | 16 substeps: 0.64 quiet, 0.71 pinging | met |
| Phosphor + CRT composite at 1600×900: ≤ 1.0 ms | ≤ 0.5 ms | phosphor only: 0.11 | phosphor met. The composite (P1-07) is not measured yet: it gets the remaining ~0.4 ms |
| Listener sampling + readback: ≤ 0.2 ms | ≤ 0.1 ms | 64 listeners (P3-02, `gpu_perf_listener_cost`, medians, back to back): +0.004 ms per frame at the default ~2 substeps, +0.029 ms at 16 substeps (≈ 2 µs per sample dispatch); the 2 KB bank copy is Bevy's readback, outside the span | **met** |

All measured items are within half the budget, so **no follow-up task is needed**. With clocks up, the
hardware has about 4× more headroom. When P1-07 lands, add the CRT composite's pass to the same
diagnostics and re-check the "phosphor + composite" line.

## CPU wave backend (P1-12)

`cargo test --release -p pinger --test wave_cpu -- --ignored perf_ --nocapture`.
`headless-cpu`, 512² window, test cavern at the start position. The real-time factor is simulated
seconds per wall-clock second. "In flight" means 180 ticks after the ping.

| Threads | Quiet | Pulse @ 90 m/s | Sweep @ 90 m/s | Pulse @ 240 m/s | Quiet again |
|---|---|---|---|---|---|
| rayon (32), run 1 | 257× | 34.3× | 36.0× | 24.3× | 200× |
| rayon (32), run 2 | 280× | 33.4× | 35.6× | 24.6× | 350× |
| 1 (serial), run 1 | 241× | 9.6× | 9.8× | 6.1× | 326× |
| 1 (serial), run 2 | 348× | 9.9× | 10.0× | 6.3× | 341× |

The P1-12 commit (3199a11) recorded about 300× quiet, 27× in flight at 90 m/s and 16× at 240 m/s
(serial 9.6× / 6.2×). The rerun matches or beats that.

The budget is ≥ 50× quiet and ≥ 5× with a ping in flight. **Met**, including serially.

**P1-17 (90 m/s at Courant 0.8, 1.875 substeps per tick).** The rerun gave quiet 238× / 275× (rayon /
serial), Pulse @ 90 m/s 34.3× / 10.4×, Sweep @ 90 m/s 38.8× / 10.1×, Pulse @ 240 m/s 30.4× / 7.3× (5
substeps per tick instead of 8: about 20–25 % faster). At 90 m/s the solver now runs 1.875 substeps per
tick instead of 3 (at Courant 0.5), but the in-flight factor barely moves: the per-tick phosphor update
and bookkeeping dominate there. On the GPU the cost per substep is unchanged (~0.036 ms paced, table
above), so the default's FDTD work is about 0.07 ms per tick: 6 % less than 60 m/s at Courant 0.5 (2
substeps) and 38 % less than 90 m/s at 0.5 (3). The bench's fixed N = 3 / 8 / 16 configurations do not
depend on the default.

## Wave-field listener sampling (P3-02)

`cargo test --release -p pinger --test listeners -- --ignored perf_ gpu_perf --nocapture`.

| Measure | Value | How |
|---|---|---|
| GPU, 64 listeners, default timing (~2 substeps per tick) | +0.004 ms per frame (wave frame 0.084 → 0.087 ms) | `gpu_perf_listener_cost`: `wave/gpu_ms` (timestamp queries) with 64 listeners minus without, alternating blocks of 120 ticks, medians, ticks back to back |
| GPU, 64 listeners, 16 substeps per tick | +0.029 ms per frame (0.222 → 0.251 ms), ≈ 2 µs per dispatch | same |
| GPU readback latency | 2 frames: the hearing of tick `T` is on the entities when update `T + 2` returns | `gpu_listeners_match_cpu_two_frames_late`, every one of 150 hearings |
| CPU, 64 listeners | 0.09 µs per substep (1.4 ns per listener) | `perf_listener_bank_cost` |

Acceptance (≤ 0.2 ms GPU, ≤ 2 frames) **met**.

## The Listener's overlay (P3-06a)

`cargo test --release -p pinger --test listener_body -- --ignored perf_ --nocapture` (`perf_listener_overlay`):
a 512² window, the sub drifting, the body moving through the slice at 2 m/s and turning, 600 ticks.

| Measure | Value |
|---|---|
| Overlay system (raster, overlaid snapshot copy when the stream or the raster changed: 426 of 600 ticks) | 0.009–0.013 ms per tick on average; worst 0.2–0.8 ms (the first tick's allocation) |
| CPU backend patch (`set_cell` on the cells that differ in the patched rectangle, ~440 cells scanned, ~2 changed per tick) | 0.002 ms per tick |
| GPU upload | the patched rectangle's packed cells, ~1.7 KB per tick, in the existing material copy |

## Creature runtime (P3-05)

`cargo test --release -p pinger --test ai_latcher -- --ignored perf_latcher --nocapture` (best of 3,
dev box, headless CPU, `test_sector`, sub idling in the C silt basin).

| Measure | Value | How |
|---|---|---|
| Whole headless tick, one Latcher vs none | 112.7 µs vs 110.1 µs (+2.6 µs) | 600 ticks each, same seed and commands |
| One Latcher hunting (hear + brain + line-of-water shortcut + steer) | 2.1 µs per tick (≈ 250 sounds in flight, 3 heard) | per-creature bench on the live world |
| One Latcher attached | 1.0 µs per tick (6 heard) | same |

Budget: `FixedUpdate` (vessel + AI + ledger) ≤ 1.0 ms. **Met** with a wide margin; the line-of-water check
samples only the centre line (1 m steps) and checks the radius at the end point, which took hunting from 17.7 µs
to 2.1 µs.
