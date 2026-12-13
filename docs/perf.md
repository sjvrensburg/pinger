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
diagnostics and re-check the "phosphor + composite" line. (Done in P6-07: see "Whole dives" below.)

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

## Whole dives, soak and the MSAA fix (P6-07, 2026-12-13)

### Method

- **The log.** `pinger --perf-log FILE` (any mode; `crates/pinger/src/perf.rs`) appends one CSV row every
  60 frames. A row holds:
  - frame interval, main-schedule CPU, fixed-tick CPU, and `Update` + `PostUpdate` CPU (mean, p95 and max
    per row);
  - the GPU spans per frame from Bevy's render diagnostics: wave work, FDTD, phosphor, the 2D opaque pass
    (the CRT composite, the only opaque draw), `ui`, and upscaling;
  - entity and asset counts;
  - process RSS, this process's VRAM and GTT (DRM `fdinfo`), and the GPU-wide VRAM and GTT;
  - the load average, and the time this process's threads waited for a CPU (`runq_wait_ms`, from
    `schedstat`).

  `scripts/perf-summary.py` turns a log into the tables below.
- **The dive.** `scripts/perf-dive.sh` runs `pinger-soak --dives 1`. The `completionist` flies one whole
  dive through the flow (title → briefing → dive → debrief) in **headless-gpu**. Every frame is rendered
  offscreen at the given size and **paced at 60 updates per second** (`--pace-hz 60`), so the GPU idles
  and clocks down between frames as it does behind vsync. A windowed measurement was not possible
  unattended: on this Wayland session a background window gets no frames at all, under X11 too (open
  question Q201).
- **Contention.** Other agents' builds and bot sweeps shared the box (load average 6–53 during the runs).
  Wall-clock CPU times and GPU times inflate when other processes take the cores or the GPU. So each
  table also gives the **uncontended seconds**: rows where this process waited less than 50 ms for a CPU
  in that second (out of about 60 thread-seconds).
- Test sector at **1600×900** (the budget table's resolution) and generated sector 0 of campaign 1 at
  **1920×1080** (the minimum spec's resolution). Release build; seed 1; the `completionist`, lost to the
  Listener after 396 s (test) and 792 s (generated).

Reproduce:

```bash
scripts/perf-dive.sh --sector test --size 1600x900
scripts/perf-dive.sh --sector generated --size 1920x1080
scripts/perf-summary.py out/perf/<run>/perf.csv --state Dive --skip 3
```

### Results (ms; per-second means: median, and the p95 of the per-second p95s)

| Measure | Test 1600×900, all | Test, uncontended | Generated 1080p, all | Generated, uncontended |
|---|---|---|---|---|
| Seconds in the dive / uncontended | 396 | 201 | 792 | 297 |
| Frame interval: median / p95 | 16.73 / 33.0 | 16.73 / **16.76** | 16.74 / 26.4 | 16.73 / **16.77** |
| Frames over 25 ms | 463 | **1** (warm-up) | 620 | **0** |
| Main schedule CPU: median / p95 | 1.64 / 24.6 | 1.54 / 2.86 | 1.87 / 18.3 | 1.45 / 2.64 |
| Fixed tick CPU (rules), per tick: median / p95 | 0.34 / 8.7 | **0.31 / 0.97** | 0.38 / 5.4 | **0.30 / 0.80** |
| `Update` + `PostUpdate` CPU: median / p95 | 0.75 / 11.3 | 0.71 / 1.50 | 0.84 / 7.1 | 0.67 / 1.38 |
| GPU, all timed work per frame: median / p95 | 0.89 / 2.11 | 0.86 / 2.07 | 1.23 / 4.82 | 0.93 / 2.01 |
| GPU FDTD (substeps + listeners): median / p95 | 0.087 / 0.097 | 0.088 / 0.096 | 0.091 / 0.105 | 0.090 / 0.107 |
| GPU phosphor update: median / p95 | 0.140 / 0.148 | 0.141 / 0.147 | 0.140 / 0.152 | 0.140 / 0.158 |
| GPU CRT composite: median / p95 | 0.38 / 0.74 | 0.36 / 0.61 | 0.61 / 0.99 | 0.42 / 0.91 |
| GPU wave work (copies, clears, FDTD, phosphor): median / p95 | 0.32 / 1.64 | 0.31 / 1.59 | 0.31 / 3.66 | 0.30 / 1.57 |
| GPU ui / upscaling: median | 0.056 / 0.113 | 0.055 / 0.113 | 0.073 / 0.142 | 0.050 / 0.129 |

**Every hitch came from contention.** Of 1083 frames over 25 ms in the two dives, 1082 fell in seconds
in which the process waited at least 100 ms for a CPU (median 1.3 s, summed over its threads). In the
uncontended seconds the frame interval is 16.73 ms, with a p95 of 16.77 and no hitch after warm-up.

**The wave span's p95 of about 1.6 ms is not work.** The FDTD and phosphor passes inside it stay at or
below 0.16 ms. The whole span stays at or below 0.3 ms in an unpaced run, where the GPU never idles.
The extra time appears on the first GPU work of a frame after the GPU has idled. The likely cause is
the clocks ramping up again. It is at most about 2 ms in a 16.7 ms frame.

### Against half the minimum-spec budgets (whole dives)

| Budget item (minimum spec) | Half (dev-box target) | Measured (uncontended, median / p95) | Result |
|---|---|---|---|
| FDTD 512², up to 8 substeps + envelope: ≤ 2.0 ms GPU | ≤ 1.0 ms | 0.09 / 0.11 (about 1.9 substeps per tick at 90 m/s) | **met** (9× headroom) |
| Phosphor + CRT composite at 1600×900: ≤ 1.0 ms GPU | ≤ 0.5 ms | 1600×900: 0.14 + 0.36 = **0.50** / 0.76; 1080p: 0.14 + 0.42 = 0.56 / 1.07 | **at the line** at 1600×900; 10 % over at 1080p; within the full budget. Open question Q204 |
| Listener sampling + readback: ≤ 0.2 ms GPU | ≤ 0.1 ms | inside the FDTD span above (P3-02: +0.004 ms) | **met** |
| FixedUpdate (vessel + AI + ledger): ≤ 1.0 ms CPU | ≤ 0.5 ms | the whole fixed tick: 0.30–0.31 / 0.80–0.97 | **met** on the mean; the per-second p95 is within the full budget |
| Sector memory: ≤ 100 MB | (not a GPU figure: the full budget) | the volume itself: `perf_volume_memory_and_reads` (P2-01) asserts ≤ 100 MB for a 30 %-carved sector. Process RSS at the start of a dive: 179 MB (test) and 327 MB (generated). The difference includes procgen's freed working memory, which the allocator keeps | **met** (volume); RSS stays flat across dives (soak below) |
| 60 fps for the whole dive | 16.7 ms frames | 16.73 ms, no hitch without contention | **met** |

The frame's whole timed GPU work (median 0.86–0.93 ms, p95 about 2 ms) is about 6 % of a 60 Hz frame at
idle clocks. The CPU main schedule takes about 1.5 ms. On the dev box the game is far from either
limit. The one item at the edge of its own share, the composite, is a fragment shader over every pixel
of the screen, so it scales with resolution. The look is frozen, so it stays as it is (Q204).

### The fix: no MSAA on the game cameras

Both game cameras (the CRT camera and the scene/UI camera) used Bevy's default 4× MSAA. That meant a
multisampled 1920×1080 target, a resolve, and an `msaa_writeback` pass for the scene camera, which
draws over the composite without clearing. The composite is one full-screen quad and the HUD is text, so
MSAA changed no pixel. Both cameras now have `Msaa::Off`. Verified by exporting 25 frames (title, dive,
death sequence, debrief) of the same GPU replay before and after: they are **byte-identical**. The
`msaa_writeback` pass is gone, and the frame's timed GPU work dropped from about 1.05 to 0.87 ms (1080p,
paced, quiet).

### Soak (30 minutes)


`scripts/soak.sh 30 --record`: one release game process, headless GPU at 1600×900 (every frame rendered
offscreen), unpaced, the `completionist` in generated sector 0 of campaign 1 (built again for every
dive), seed 1. Each lap runs title (150 ticks idle) → briefing → dive → debrief → title. 7 dives, 5069
game seconds (304,124 ticks) in about 37 wall minutes. 6 dives were lost to the Listener and 1 was
abandoned from the pause menu at 900 game seconds. The leak check compares the title rows (Q203).

**First run: a leak.** Images went from 19 on the second title to 49 on the last, +5 on every lap,
and RSS grew by 7–16 MB per lap without levelling off (389 → 473 MB). The cause: every screen loads
the VT323 HUD font itself. Between the title and the debrief no screen holds a handle (the
headless agent dive has no HUD), so the font unloaded, and the next screen loaded it again under a
new asset id. bevy_text 0.20 keys its glyph atlases (`FontAtlasSet`) by font id and never removes
them, so every reload added a new set of atlas images.

**The fix.** `PresentationPlugin` keeps one strong `HudFontHandle` for the whole run
(`presentation.rs`). The font now loads once and its atlases are reused. Nothing changes on screen.
`gpu_soak_short` (headless GPU, 4 short dives, `PINGER_GPU_TESTS=1`) guards it: the counts must not
grow between title screens. The short tests (`agent_soak_short` too) run the game with
`MALLOC_ARENA_MAX=1`. A few seconds of generated dives otherwise still grow glibc's per-thread
arenas (headless CPU: +102, +46, +7 MB per lap), and with one arena RSS is flat from the second lap.

**After the fix** (the same seed and the same dives, so the same outcomes):

| Column | Start | 2nd title | Last title | Max | Before the fix (2nd → last title) |
|---|---|---|---|---|---|
| entities | 478 | 493 | 493 | 495 | 492 → 492 |
| images | 11 | 14 | 14 | 15 | 19 → **49** |
| fonts | 2 | 2 | 2 | 2 | 2 → 2 (1 during dives) |
| meshes / materials | 3 / 2 | 3 / 2 | 3 / 2 | 3 / 3 | flat |
| RSS (MB) | 163 | 373 | 424 | 424 | 389 → 473 |
| process GTT (MB) | 298 | 312 | 314 | 314 | 312 → 314 |
| process VRAM (MB) | 0.5 | 0.5 | 0.5 | 0.5 | 1 → 1 |

RSS on successive title screens rises by +26, +10, +6.5, +5.5, +3 and −0.7 MB. It levels off: the
allocator's arenas fill up (procgen builds a sector on every dive) and then stay at their peak. The
fixed rate of about 6 MB per lap from the font is gone. Process GTT (the wave grids, the render
targets) rises by 2 MB over 6 laps and then holds. Entities return to 493 on every title. The jump
from the start (478 entities, 11 images, 163 MB) to the second title is everything a first dive builds
lazily, which is why Q203 takes the second title as the baseline. **No leak found.** Artefacts
(perf logs, reports, replays) are not committed. Run `scripts/soak.sh` to repeat it.
