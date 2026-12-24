# Shaders

- Plain WGSL, **self-contained** (no `#import`), so that
  `crates/pinger_acoustics/tests/wgsl_validate.rs` can validate every file offline with naga 30
  (the version Bevy 0.20.1's wgpu uses).
- Structs shared with Rust: the Rust side is `#[repr(C)]` + `Pod`, with a layout test, and both sides carry a
  `keep in sync with ...` comment. `crates/pinger_acoustics/tests/wgsl_layout.rs` also asks naga for the WGSL
  layout of every shared struct and compares it with `size_of` / `offset_of!` of the Rust twin. It also pins
  the bindings below, the entry points, the workgroup size (16 × 16 × 1), and the shared toroidal block.
- The CPU reference in `pinger_acoustics` is canonical. The compute shaders port it operation for operation,
  and `gpu_fdtd_matches_cpu` (P1-09) checks parity.
- **Toroidal addressing** (ADR 0003): every per-cell buffer is `n × n`, indexed
  `storage = wrap(world.y) * n + wrap(world.x)` (`CellCoord::toroidal_index`). The helpers live in one block,
  `// ---- BEGIN SHARED toroidal` … `// ---- END SHARED toroidal`, copied verbatim into both shaders (a test
  checks that the two copies are identical). The sponge is needed only by the FDTD, so it lives only in
  `fdtd_wave_step.wgsl` (`sponge`, `sponge_depth`).
- Cells are packed one per `u32`: `material | density << 8` (`pinger_acoustics::gpu::pack_cell`).

## `fdtd_wave_step.wgsl`: one FDTD substep

A port of `pinger_acoustics::fdtd::WaveGrid::step`. The floating-point operation order is the one in the
`fdtd.rs` module docs.

| Group | Binding | Name | WGSL type | Rust twin / contents |
|---|---|---|---|---|
| 0 | 0 | `params` | `var<uniform> SimParams` (48 B) | `gpu::SimParams` (from `WaveGrid::sim_params`), one per substep: use a dynamic offset (256 B aligned slots) or one buffer per substep |
| 0 | 1 | `palette` | `var<uniform> GpuPalette` (256 B) | `gpu::GpuPalette` (`WaveGrid::gpu_palette`, rebuilt when the Courant number changes) |
| 0 | 2 | `state_in` | `var<storage, read> array<vec2<f32>>` | `(p, p_prev)` per cell, `n²` |
| 0 | 3 | `state_out` | `var<storage, read_write> array<vec2<f32>>` | `(p_next, p)` per cell, `n²` |
| 0 | 4 | `material` | `var<storage, read> array<u32>` | `gpu::pack_cell(Cell)`, `n²` |
| 0 | 5 | `envelope` | `var<storage, read_write> array<f32>` | max `|p|` over the frame, `n²`; zero it at frame start (`WaveGrid::begin_frame`) |
| 0 | 6 | `emitters` | `var<storage, read> array<GpuEmitter>` (16 B each) | `gpu::GpuEmitter`, laid out `[substep][emitter]`, `emitter_count` per row; bind at least one element |
| 1 | 0 | `clear` | `var<uniform> ClearRect` (32 B) | `gpu::ClearRect` (only `clear_rect` uses group 1) |

Entry points (both `@workgroup_size(16, 16, 1)`):

- `wave_step`: dispatch `ceil(n/16) × ceil(n/16) × 1`. Run it N times per fixed tick. Two group-0 bind
  groups ping-pong the two state buffers (A: `in = s0, out = s1`; B: `in = s1, out = s0`), and
  `params.substep` selects the emitter row.
- `clear_rect`: dispatch `ceil(size.x/16) × ceil(size.y/16) × 1`. Zeroes `(p, p_prev)` and the envelope in a
  rectangle of world cells. Bind the group-0 bind group whose `state_out` is the *current* state buffer (the
  one the next `wave_step` reads as `state_in`). Its pipeline layout is `[group 0, group 1]`, and
  `wave_step`'s is `[group 0]`.
- `zero_solid`: dispatch `ceil(n/16) × ceil(n/16) × 1`. Zeroes `(p, p_prev)` and the envelope of every solid
  cell, after the material buffer was rewritten in place (a trench depth resample, P2-09; the field is kept).
  Bind the group-0 bind group whose `state_out` is the *current* state buffer, with a `SimParams` slot (it reads
  `grid_size` and `solid_density_min`). Pipeline layout `[group 0]`.

Line map (also in the shader header):

| CPU (`pinger_acoustics`) | WGSL |
|---|---|
| `pinger_core::CellCoord::toroidal_index` | `toroidal_index` |
| `i32::rem_euclid(n)` | `wrap_i` |
| `WaveGrid::neighbours`, the wrap in `Kernel::row` (`ys`, `yn`, edge columns) | `neighbour_indices` |
| `WaveGrid::world_of`, the `wy` in `Kernel::apply_sources` | `world_of_storage` |
| `WaveGrid::sponge` (logical position, `depth` closure, ramp) | `logical_of_storage`, `sponge_depth`, `sponge` |
| `gpu::palette_slot`, `gpu::is_solid` | `palette_slot`, `is_solid` |
| the SW/SE/NW/NE gather in `Kernel::row` | `diagonal_indices` (STENCIL block) |
| cut diagonals (`fdtd.rs` docs, `WaveGrid::cut`) | `diagonal_cuts` (STENCIL block) |
| `WaveGrid::rebuild_coefficient` (neighbour loops: `k`, `wall`) | `stencil_walls`, `wall_loss_of` (STENCIL block) |
| `fdtd::laplacian`, the 8-neighbour gather in `Kernel::row` | `laplacian` (STENCIL block) |
| `fdtd::ONE_SIXTH` | `ONE_SIXTH` (STENCIL block; `0.16666667`, same `f32` bits, pinned by `wgsl_layout`) |
| `WaveGrid::rebuild_coefficient` (`sigma`, `damp`, `inv`) | `coefficients` |
| `fdtd::update` (`p_next` from `lap`) | `pressure_update` |
| `Kernel::apply_sources` | `apply_sources` |
| `Kernel::row` (envelope loop), the `finish_step` swap | the tail of `wave_step` (`state_out = (p_next, p)`) |
| `WaveGrid::step` | `wave_step` |
| `WaveGrid::scroll_to` / `refill_logical` (the field part) | `clear_rect` |
| `WaveGrid::set_material` (cells that turn solid lose their field) | `zero_solid` |

**Stencil block.** Everything that depends on the neighbour set sits between
`// ---- BEGIN STENCIL` and `// ---- END STENCIL`. Since P1-15 it is the isotropic 9-point Laplacian
`(4·(W+E+S+N) + (SW+SE+NW+NE) − 20·p) / 6` with rigid-mirror walls on all 8 neighbours:

- `diagonal_indices` gives the SW, SE, NW, NE storage indices (the face indices still come from the shared
  `neighbour_indices`, which stays identical in both shaders).
- A diagonal is **cut** when both faces between it and the cell are solid (`diagonal_cuts`): the link crosses
  a wall, for example a one-cell-thick 45° wall. A cut diagonal counts as a wall even when it is water.
- `stencil_walls` returns `k = 4·nface + ndiag − 20` and `wall = (4·wall_face + wall_diag) · ONE_SIXTH`: each
  solid face adds its `wall_loss` to `wall_face`, each solid diagonal its own `wall_loss` to `wall_diag`, and
  each cut water diagonal the larger `wall_loss` of its two faces.
- `laplacian` returns `((4·face + diag) + k·p) · ONE_SIXTH` with `face = (W + E) + (S + N)` and
  `diag = (SW + SE) + (NW + NE)`, cut diagonals read as `0.0`. The `/ 6` is the final multiplication, so
  `pressure_update` is the same as for the 5-point stencil.

Deliberate differences: the GPU recomputes `(k, damp, inv)` and the cuts every substep (the CPU caches them
per cell), in the same operation order. It never skips a substep, because it has no quiescence test. Solid
cells write exactly `0.0`. The GPU selects `0.0` for every cut diagonal, the CPU only for cut diagonals that
are water (a solid one holds 0 already), so at most the sign of an exact zero differs. It evaluates every
emitter at every water cell (the CPU visits only nearby columns, and the cells it skips have `wgt <= 0`).

## `console_wrap.wgsl`: the console folded round the pilot (Q336)
A `FullscreenMaterial` pass on the presentation camera, after the UI, only while the console view of a desktop
screen is up. Bindings: `@group(0)` 0 the picture so far, 1 a sampler (unused), 2 `WrapParams` (288 bytes, twin of
`console::wrap::ConsoleWrap`). Three faces are looked up through a matrix from the pixel seen to the pixel drawn,
with a Catmull-Rom filter so that lettering stays crisp; the sonar's panel is copied unchanged.

## `phosphor_display.wgsl`: one display frame of phosphor persistence

A port of `pinger_acoustics::phosphor::phosphor_cell` / `PhosphorGrid::update`. The floating-point
operation order is the one in the `phosphor.rs` module docs. Since P1-16 a green glow lives a **fixed
lifetime** after the **first arrival of each ping** (a ping arms a cell when its front passes it; the cell
locks once the first arrival has passed, so reverberation never relights it). Since P2-10 the amber channel
draws the **ghost contours** (`pinger_acoustics::ghost`): the edges of the slices 15 m above and below, as
dashes anchored to world cells, lit by a rising first arrival whose envelope reaches `ghost_threshold`, then
fading linearly over `amber_lifetime_s`. The per-slot lifetimes and their inverses, the amber fade step and
each recent ping's integer arming radius are precomputed on the CPU (`PhosphorParams::build`), so the shader
has no `pow` and no division. The arming and ghost contour tests are integer arithmetic, and no float expression has the `a * b + c` shape a GPU may fuse into
an FMA, so with `echo_delayed_reveal` off the kernel is bit-exact with the CPU (P1-09).

| Group | Binding | Name | WGSL type | Rust twin / contents |
|---|---|---|---|---|
| 0 | 0 | `params` | `var<uniform> PhosphorParams` (368 B) | `phosphor::PhosphorParams` (with `PhosphorSlot[8]` and the newest pings, `PhosphorPing[8]`), rebuilt every frame |
| 0 | 1 | `envelope` | `var<storage, read> array<f32>` | the FDTD `envelope` buffer (binding 5 above) |
| 0 | 2 | `material` | `var<storage, read> array<u32>` | the FDTD `material` buffer |
| 0 | 3 | `ghost` | `var<storage, read> array<u32>` | the ghost slices (P2-10): `ghost_size²` packed ghost cells (`ghost::pack_ghost`: above `material \| density << 8` in the low 16 bits, below in the high 16), toroidal order on ghost coordinates (world `div_euclid(2)`); only the changed rectangles are uploaded each tick |
| 0 | 4 | `state` | `var<storage, read_write> array<PhosphorTexel>` (stride 36) | `phosphor::PhosphorTexel` `(green, amber, peak, age, arm_peak, ping, quiet_m, locked, body)`, `n²`; **canonical state**, updated in place |
| 0 | 5 | `display` | `texture_storage_2d<rgba16float, write>` | `n × n` display copy for the CRT composite: `r = green` (walls and water), `g = amber`, `b = green of a creature's outline` (Q303), `a = 1`; texel `(x, y)` is storage cell `(x, y)` (toroidal; storage `y` grows north) |
| 1 | 0 | `clear` | `var<uniform> ClearRect` (32 B) | `gpu::ClearRect` (only `clear_rect` uses group 1) |

Entry points (both `@workgroup_size(16, 16, 1)`):

- `phosphor_update`: dispatch `ceil(n/16) × ceil(n/16) × 1`, once per frame after the frame's FDTD substeps.
- `clear_rect`: dispatch `ceil(size.x/16) × ceil(size.y/16) × 1`. Darkens the state and the display texel of
  a rectangle of world cells.

Line map (also in the shader header):

| CPU (`pinger_acoustics`) | WGSL |
|---|---|
| `pinger_core::CellCoord::toroidal_index` | `toroidal_index` |
| `i32::rem_euclid(n)` | `wrap_i` |
| `PhosphorGrid::update` (`xw`, `xe`, `ys`, `yn`) | `neighbour_indices` |
| `PhosphorGrid::update` (`wx`, `wy`) | `world_of_storage` |
| `gpu::palette_slot` | `palette_slot` |
| `u32::from(c.density) >= solid_density_min` | `is_solid` |
| `phosphor::edge_slot` (`None` = `NO_EDGE`) | `edge_slot` |
| `phosphor::echo_delay` | `echo_delay` |
| `phosphor::arming_ping` (`None` = 0) | `arming_ping` |
| `phosphor::glow` | `glow` |
| `ghost::dash_lit` | `dash_lit` |
| `ghost::ghost_contour` (its `solid` / `water` closures) | `ghost_contour` (`ghost_solid`, `ghost_water`) |
| `phosphor::phosphor_cell` | `phosphor_cell` |
| `PhosphorGrid::update` | `phosphor_update` |
| `PhosphorGrid::scroll_to` / `clear` | `clear_rect` |

### Departure: buffer state plus a display texture (P1-05, approved)

The plan has the phosphor write an `rgba16float` storage texture. The phosphor state, however, is several
32-bit words per cell (four `f32` in P1-04; since P1-16 eight words: the shown `green` and `amber`, the
strike's `peak` and `age`, and the first-arrival bookkeeping), and storing it as `f16` would break parity
with the CPU (`age` counts seconds over many frames). So the canonical state is an `array<PhosphorTexel>`
storage buffer. The shader *also* writes the displayed `(green, amber)` into an
`rgba16float` write-only storage texture for the CRT composite (P1-07). `rgba16float` with write-only
access is a core WebGPU storage format, and wgpu guarantees `STORAGE_BINDING` for it, so no feature is
needed. Create the texture with `STORAGE_BINDING | TEXTURE_BINDING`. The state is updated in place rather
than ping-ponged: a cell reads only its own previous texel (neighbours contribute material only), so there
is no race. Recorded in `docs/design/open-questions.md` (Decided).

## `crt_composite.wgsl`: the CRT composite (P1-07)

The only render (not compute) shader: a `Material2d` **fragment** shader (`fragment`) on a full-screen
quad, drawn by its own camera (`crates/pinger/src/crt/mod.rs`). Bevy's 2D mesh pipeline supplies the vertex
stage. The file stays self-contained, with no `#import`: it declares only the fragment inputs it reads (`uv` at
`@location(2)` of Bevy's `VertexOutput`, plus `@builtin(position)`). It also hard-codes the material group
`@group(2)` (`MATERIAL_2D_BIND_GROUP_INDEX`) instead of the `#{MATERIAL_BIND_GROUP}` shader def.
`crates/pinger/tests/crt.rs` pins both.

| Group | Binding | Name | WGSL type | Rust twin / contents |
|---|---|---|---|---|
| 2 | 0 | `params` | `var<uniform> CrtParams` (160 B) | `pinger::crt::CrtParams` (`#[repr(C)]` + `Pod` + `ShaderType`) |
| 2 | 1 | `phosphor` | `texture_2d<f32>` | `WavePhosphorImage` (read with `textureLoad`, no sampler) |

The geometry functions (`scope_coords`, `barrel`, `rotate`, `ppi_offset`, `logical_to_storage`, `tone`) are
mirrored one for one in `pinger::crt::mapping` and tested there. Screen pixels ↔ world use `pinger::crt::CrtLayout`.

## `fathometer.wgsl`: the fathometer strip (P2-11)

A `UiMaterial` **fragment** shader (`fragment`) on a `bevy_ui` node over the right `1 − scope_fraction` of the
screen (`crates/pinger/src/fathometer/mod.rs`). Bevy's UI material pipeline supplies the vertex stage; the file
declares its `UiVertexOutput` fragment inputs itself (no `#import`) and binds at `@group(1)`
(`SetUiMaterialBindGroup<M, 1>`). It draws `FathometerState` (`crates/pinger/src/perception/fathometer.rs`)
and computes nothing of its own. `crates/pinger/tests/fathometer_render.rs` pins the layout and the bindings.

| Group | Binding | Name | WGSL type | Rust twin / contents |
|---|---|---|---|---|
| 1 | 0 | `params` | `var<uniform> FathometerParams` (400 B) | `pinger::fathometer::FathometerParams` (`#[repr(C)]` + `Pod` + `ShaderType`): scale, caret, `v_z`, crush line, thermoclines, blips, warnings, frame |
| 1 | 1 | `trace` | `texture_2d<f32>` (`Rgba32Float`, `1024 × 1`) | trace samples newest first: `(ceiling, floor, sub depth, age_s)` in metres; open = `∓1e9` (read with `textureLoad`) |

## `sample_listeners.wgsl`: wave-field listener sampling (P3-02)

A port of `pinger_acoustics::listener::ListenerBank::record` (the operation order is in the `listener.rs`
module docs). **Diagnostic only** (open question Q30): the result feeds debug overlays, presentation and
the ledger calibration, never gameplay. After every FDTD substep of a tick that has listeners, one
workgroup of 64 threads samples the field the substep just wrote: thread `i` updates listener slot `i`
(peak `|p|` of the bilinear pressure, the absolute substep of the peak, the gradient there), thread 0
also the bank header (which ticks and substeps the bank covers). The host zeroes the bank with
`clear_buffer` before the frame's first sample, so the bank read back after a frame holds that frame's
peaks; it is read back with `Readback::buffer` (ADR 0002). The listener sites (four toroidal storage
indices and the bilinear weights) are resolved on the CPU with `CellCoord::toroidal_index` (ADR 0003), so
the kernel only gathers and has no toroidal block.

| Group | Binding | Name | WGSL type | Rust twin / contents |
|---|---|---|---|---|
| 0 | 0 | `params` | `var<uniform> ListenerStep` (32 B) | `listener::ListenerStep`, one per sampled substep (dynamic offset, 256 B aligned slots): this tick's first site, the site count, the absolute substep and the tick (`u64`s as low/high words) |
| 0 | 1 | `field` | `var<storage, read> array<vec2<f32>>` | the FDTD state buffer the substep wrote (`state_out`): `(p, p_prev)` per cell |
| 0 | 2 | `listeners` | `var<storage, read> array<GpuListener>` (32 B each) | `listener::GpuListener`: every site of the frame's ticks |
| 0 | 3 | `bank` | `var<storage, read_write> ListenerBank` (2080 B) | `listener::ListenerBank`: header + 64 `ListenerSlot`s; a Bevy `ShaderBuffer`, read back whole |

Entry point: `sample_listeners`, `@workgroup_size(64, 1, 1)`, dispatch `1 × 1 × 1` (the only kernel not
16 × 16). Measured cost: about 2 µs per dispatch (`gpu_perf_listener_cost`, `docs/perf.md`).

Line map:

| CPU (`pinger_acoustics::listener`) | WGSL |
|---|---|
| `GpuListener::sample` | `bilinear` |
| `record_slot` | `sample_listeners` (each thread) |
| `ListenerBank::record` (the header) | `sample_listeners` (thread 0) |

## Scrolling: strips that enter the window (for P1-06)

When the window origin moves from `old` to `new`, the CPU (`WaveGrid::scroll_to`,
`PhosphorGrid::scroll_to`) keeps every cell that stays inside, refills the material of the cells that enter,
and puts them at rest and dark. Each frame on the GPU, **before** the FDTD substeps:

1. `gpu::ClearRect::scroll_strips(old, new, n)` lists the rectangles of world cells that entered: at most
   two (the new columns over the full height and the new rows over the full width), or the whole window
   for a jump of `n` or more. A test checks that they match `PhosphorGrid::scroll_to` exactly.
2. For each rectangle, write the `ClearRect` uniform and dispatch `clear_rect` of both shaders. In the
   FDTD, bind the group whose `state_out` is the current state buffer.
3. Upload the new material of those cells into `material` (P1-06 owns this, for example a strided
   `write_buffer` per row segment). The sponge and the wall coefficients need no upload, because the FDTD
   recomputes them every substep from the window origin and the material.

## Parity with the CPU (for P1-09)

`+`, `-` and `*` are correctly rounded in WGSL, but the shader compiler may contract `a * b + c` into an
FMA. `/` is accurate to 2.5 ULP and `sqrt` to about 2.5 ULP. GPUs may also flush subnormals to zero.
Operations affected:

- FDTD: `4.0 * face + diag` and `+ k * p` in `lap`, `4.0 * wall_face + wall_diag` in `wall`,
  `2.0 * p - damp * prev`, `+ c2 * lap` (FMA candidates); `inv = 1.0 / (1.0 + sigma)`
  and the sponge's `f32(d) / f32(w)` (division); the source weight's `sqrt` and `dist / radius`, and
  `p_next + amplitude * wgt`.
- Phosphor: only `echo_delay` (`dx * dx + dy * dy`, `sqrt`, `/`), and only with `echo_delayed_reveal` on.
  Otherwise the update is exact for identical inputs (only `*`, `-` and `max`; the ghost contour test is
  integer).

Each substep adds a few ULP of relative error, and the scheme does not amplify it, so after 300 steps the
expected error is about `1e-5`–`1e-4 · peak |p|`. The plan's `1e-3 · peak` leaves a margin of at least 10×.
Compare only while the CPU is not skipping: the CPU's quiescence skip freezes a field that the GPU keeps
evolving below `quiet_epsilon`.
