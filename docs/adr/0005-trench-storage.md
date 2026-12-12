# ADR 0005: 2-byte cells, tiled slices, material palette

**Status:** Accepted (2026-12-12, project lead)

## Context
The GDD's 16 B `AcousticCell` × 1024² × 100 slices is about 1.68 GB per sector (review A2).

## Decision
- A cell is `pinger_core::Cell { material: u8, density: u8 }` (2 B, `Pod`).
- Material behaviour lives in a `MaterialPalette` (`MaterialParams`: reflection,
  absorption, ambient noise, phosphor hold). It is loaded from RON and uploaded to the GPU as a small array.
- `TrenchSectorVolume` stores each slice as 32 × 32 tiles: `Uniform(Cell)` or
  `Dense(Box<[Cell; 1024]>)`. Expected footprint is well under 100 MB per sector.
  P2-01 reports the actual figure.
- The GPU never sees the whole sector, only the sampled windows (active 512², ghosts 256²) as `RG8` data.

## Consequences
- Per-cell material variation such as "slightly more reflective rock" needs either more
  palette entries or a third byte later. That is acceptable.
- Slice interpolation interpolates density. Material comes from the slice with the higher density.

## Amendment (P2-01, 2026-12-12)
- Tiles have a third form, `Palette`: up to 16 distinct cells with a 4-bit index per cell (545 B instead of
  2 KB). With 32 m tiles almost every tile of a carved sector touches a wall, so uniform/dense alone measured
  173 MB for a 30 %-carved 1024 × 1024 × 100 sector. With palette tiles it is 47 MB (hard walls) or 49 MB (walls
  ramped over 8 density levels). Full 8-bit wall ramps still need dense tiles (≈ 175 MB): see open question Q14.
- A slice whose cells are all equal is stored as one cell, so an untouched sector takes a few kilobytes.
- Every read outside the sector returns solid rock.
- Slice interpolation (P2-02) takes the material from the slice that contributes more density to the blend
  (`density × weight`), not from the denser slice outright. At t = 0.5 that is the same rule; at t = 0 or 1 it
  returns the stored slice unchanged, so open water just above a floor is not labelled rock.

## Amendment (P3-06a, 2026-12-12): overlay materials
- A material may exist **only as an overlay** on the wave window, never in a `TrenchSectorVolume`:
  `MaterialId::Absorber` (5), the Listener's acoustic absence. It is open water to the solver (density 0, never
  solid, so walls, collision, the passive sweep and the ledger never see it) with a high absorption (0.2 per substep
  at Courant 0.8) and `phosphor_hold` 0 (never glows). It takes palette slot 5 of the 8 the GPU palette already
  had, so neither shader changed; slots 6 and 7 stay free.
- **How it composes with streamed material.** The trench samples the window as before (`SliceStream`, untouched).
  Each tick the overlay copies that snapshot, writes the footprint over its *water* cells only (rock under a
  footprint stays rock), and publishes the copy as the tick's `StreamedMaterial.window`. Cells the footprint leaves
  get the streamed material back because every rebuild starts from the stream's snapshot. Where the footprint
  moved, `StreamedMaterial.patched` lists rectangles whose material both backends rewrite **in place, keeping the
  field** (`WaveGrid::set_cell` on the CPU, material copies on the GPU). Scrolled-in strips, whole refills and
  depth resamples read the overlaid snapshot, so the overlay survives them; since an overlay never makes a cell
  solid, a patch needs no `zero_solid`. The same mechanism writes a projected footprint, as solid ghost cells, into
  the tick's copy of a ghost slice (P2-10 contours), with its rectangles added to `GhostSlices.changed`.
- An overlay is derived state: it is a function of the creature and the stream on that tick, and both (and the
  overlay's rasters) are hashed.
