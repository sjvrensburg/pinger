# ADR 0006: One emission pipeline; analytic ledger + GPU readback

**Status:** Accepted (2026-12-12, project lead; was open question Q7)

## Context
The FDTD runs on one 512 m horizontal slice. Creatures can be above or below
the sub, behind thermoclines, or outside the window. The GDD also says creatures
investigate **where a sound originated**, which a pressure field does not encode.

## Decision
- Every sound in the world is an **Emission** event: kind, world position,
  time, source level (dB), band, duration. One ECS event stream feeds three consumers:
  1. the GPU wave simulation (if the emission is in the active slice band and window),
  2. the audio engine (hydrophone bus),
  3. the **acoustic ledger** (`pinger_acoustics::ledger`, P3-01).
- The ledger computes received level for each AI listener, using spreading loss,
  thermocline crossings, material absorption along a coarse path and ambient
  masking, plus arrival time at game sound speed. It is authoritative for
  *whether* and *when* something is heard, and it knows the true origin.
- For listeners inside the window and near the active slice, the GPU readback
  (per-listener envelope peak and arrival frame) **modulates** the ledger
  result: occlusion by rock, reverberation, masking by chatterers.
- The origin estimate given to the AI is the true origin plus an error that
  grows as SNR falls (P3-03).

## Consequences
- AI is testable without a GPU (ledger only), and GPU effects are an enhancement.
- The visuals, the audio and the AI can never disagree about which sounds exist.

## Amendment (2026-12-12, project lead, provisional; open question Q30)

The GPU readback does **not** modulate what creatures hear. Readbacks arrive a variable number of frames
late (two in headless runs, more when the windowed game catches up), so any gameplay effect would make
replays diverge from their recorded checksums. Gameplay hearing is the deterministic ledger alone. The
wave-field listener sampling (P3-02, `crates/pinger/src/wave/listeners.rs`) runs on both backends and
produces a `WaveHearing` measurement for debug overlays, presentation, and calibrating the ledger's
occlusion and reverberation constants offline (`calibration_test_sector_tl_table`). The first calibration
run shows two things the ledger must account for: a 2D slice spreads cylindrically (about `10·log10 r`,
not `20·log10 r`), and its rigid rock walls transmit nothing, so rock-only paths are silent in the slice
and corners cost about 9–11 dB of diffraction loss regardless of rock thickness.
