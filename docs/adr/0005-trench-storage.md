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
