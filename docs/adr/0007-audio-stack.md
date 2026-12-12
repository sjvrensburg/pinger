# ADR 0007: bevy_seedling (Firewheel) with built-in HRTF; no bevy_audio

**Status:** Proposed (2026-12-12)

## Context
The GDD lists `bevy_seedling` plus the `hrtf` crate plus custom biquads.
`bevy_seedling` 0.9.0 (compatible with bevy 0.20.1, checked 2026-12-12)
has an `hrtf` feature backed by `firewheel-ircam-hrtf`, and Firewheel ships filter nodes.

## Decision
- Audio uses `bevy_seedling` with features `hrtf`, `ogg`, `wav`, `cpal`, `reflect`.
  `bevy`'s own `audio` feature stays off (already true in the workspace manifest).
- Buses: `HullBus` (dry, unspatialised) and `HydrophoneBus` (per-emitter low-pass, then HRTF).
- Custom DSP (thermocline LPF sweeps, CRT static bed) is written as Firewheel nodes.

## Consequences
- The external `hrtf` crate and its HRIR file format are not needed.
- Check the licence of the IRCAM Listen HRIR data before release (P5-09, Q10).
