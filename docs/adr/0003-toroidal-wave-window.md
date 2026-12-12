# ADR 0003: World-anchored toroidal wave window with sponge border

**Status:** Accepted (2026-12-12, project lead)

## Context
The wave simulation covers 512 × 512 cells (1 m) around the sub, and the sub
moves. The GDD shifts the whole field by `sub_world_delta` inside the update
kernel. That is the source of the frame-mismatch bug (review A3.2), and it costs
a full-field copy for every move.

## Decision
- Store simulation buffers indexed by `world_cell mod 512`
  (`CellCoord::toroidal_index`). A world cell keeps its slot while it stays
  inside the window.
- The window origin snaps to whole cells. When it moves, clear the strips that
  wrap around and rewrite their material from the trench (P2-09).
- A **sponge layer** (about 24 cells, quadratic absorption ramp) along the
  *logical* window edge (relative to the origin, not the storage index) absorbs
  waves before they can wrap around the torus.
- The material window uses the same addressing, so wave and material never fall out of register.

## Consequences
- No shift copies, and scrolling costs O(strip).
- Anything indexing the buffers (display, listener sampling, readback) must use the
  toroidal mapping. Keep it in one WGSL function and one Rust function, and test both.
- The visible area must be smaller than the window minus the sponge (about 460 m usable).
