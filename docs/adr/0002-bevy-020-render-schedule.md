# ADR 0002: GPU work as Bevy 0.20 `RenderGraph`-schedule systems

**Status:** Accepted (scaffold, 2026-12-12)

## Context
GDD section 10 describes a custom `RenderGraph` `Node` and a hand-written
`map_async` staging buffer. Bevy 0.20.1 (the pinned version) changed both:
- The render graph is a **schedule** named `RenderGraph`. A pass is a system
  taking `RenderContext`, ordered with `.before(camera_driver)`
  (`bevy::core_pipeline::schedule::camera_driver`).
- Pipelines are created in `RenderStartup` systems (`PipelineCache::queue_compute_pipeline`).
  Bind groups are made in `Render` systems in `RenderSystems::PrepareBindGroups`.
- GPU→CPU readback is `bevy::render::gpu_readback::{Readback, ReadbackComplete}`:
  spawn `Readback::buffer(handle)` and observe `On<ReadbackComplete>`.
- Bevy examples use `.wesl` shaders. `.wgsl` still loads.

## Decision
- Follow the patterns in Bevy's `examples/shader/compute_shader_game_of_life.rs`
  and `examples/shader/gpu_readback.rs` at tag `v0.20.1`. Fetch them with
  `scripts/fetch-bevy-ref.sh`.
- Keep shaders as **self-contained `.wgsl`** (no `#import`) so
  `pinger_acoustics/tests/wgsl_validate.rs` validates them offline with naga 30.
  Shared WGSL structs are duplicated deliberately and kept in sync with
  `#[repr(C)]` Rust structs plus layout tests.

## Consequences
- Agents must not copy pre-0.17 tutorials (the `Node` trait, `RenderLabel`, `add_render_graph_node`).
  If an API is unclear, read the fetched reference, then the docs.rs page for the exact version.
