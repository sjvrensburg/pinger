# ADR 0007: bevy_seedling (Firewheel) with built-in HRTF; no bevy_audio

**Status:** Accepted (2026-12-12, project lead)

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
- `firewheel-ircam-hrtf` 0.6 is MIT OR Apache-2.0 as code. The **embedded IRCAM Listen HRIR data** may carry its own
  terms: verify them in P5-09 against the asset policy (permissive only, see `assets/LICENSES.md`). If they are not
  compatible, swap in an HRIR set with a compatible licence behind the same node.

## Notes
- **P5-01 (2026-12-13):** enabled `cpal`, `reflect` and `hrtf`. `wav` and `ogg` are deferred until the first
  recorded file lands, because the placeholder sounds are synthesised in memory (open question Q91).
  The game drives the `cpal` stream itself, with a null-sink fallback when there is no device, and audio runs in
  the windowed game only (Q88).
- **P5-09 (2026-12-13):** the IRCAM LISTEN HRIR terms permit any use, including commercial use. Two conditions
  apply: the copyright notice must be kept, and IRCAM asks for a written acknowledgment for commercial products.
  `hrtf` stays on, and the HRIR set is recorded in `assets/LICENSES.md` (Q90).
- **Licence flag (P5-01):** `bevy_seedling` always depends on `triple_buffer`, which is MPL-2.0, a file-level
  copyleft licence. With seedling's `wav` and `ogg` features on, it would also bring in `symphonia`, which is
  MPL-2.0 too. This is awaiting the user's approval (Q92).
- **P5-03 (2026-12-13):** the per-emitter low-pass is the hydrophone sampler's own `HrtfNode`
  muffle filter (`muffle_cutoff_hz`, a one-pole low-pass applied with the HRTF), not a separate
  Firewheel filter node: one node per voice, and no `effects` feature (open question Q113). Distance
  gain comes from the cue's received level, so the HRTF node's distance attenuation is off (Q114).
- **Music (Q345, 2026-12-24):** the menu loops are Ogg Vorbis, decoded with `lewton` 0.10 (MIT or Apache-2.0) into a
  16-bit stereo resource, instead of seedling's `ogg` feature, for the reason `hound` reads the WAVs: no `symphonia`.
- **`EffectsQuery::get_effect(_mut)` of `bevy_seedling` 0.9 fails for a sample with more than one effect** under Bevy 0.20
  (its count includes the effects that do not match). Use `audio::buses::effect_mut`.
