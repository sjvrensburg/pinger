# ADR 0004: Game sound speed instead of real speed of sound

**Status:** Accepted (2026-12-12, project lead; was open question Q6)

## Context
With 1 m cells, the real speed (about 1500 m/s) crosses the half-window in 0.17 s.
That is too fast to read, and costs about 37 FDTD substeps per frame.

## Decision
- One tunable `WaveTiming { sound_speed_mps, courant }` (`pinger_acoustics::timing`),
  **default 90 m/s** and Courant 0.5: about 2.8 s for a ping to reach the window edge
  (256 m), and 3 substeps per 60 Hz frame. The project lead chose 90 m/s as a compromise between a
  readable 120 m/s and a dread-heavy 60 m/s.
- **The speed is a playtest dial, not a constant.** Requirements:
  - every system must work anywhere in `PLAYTEST_RANGE_MPS` (30–240 m/s), and tests sweep that range;
  - nothing caches a value derived from the speed: read the `WaveTiming` resource each frame;
  - waveforms, ranges and creature hearing distances are defined in cells/metres or dB, never in
    seconds or substeps, so changing the speed does not silently retune them;
  - it can be changed live: hot reload of `assets/tuning/wave.ron` (P0-05) and a slider in the dev
    overlay (P0-06), with no restart and no visual tear (the field keeps propagating at the new speed);
  - playtests compare at least 60 / 90 / 120 m/s (P1-11, P6-08) and record the outcome here.
- Every consumer of "when does sound arrive" uses `WaveTiming`: GPU substep count,
  AI hearing delay (ledger), audio playback delay of external sounds, echo
  timing on the fathometer.
- Fractional substeps carry over between frames (`substeps_for_frame`), so the rate does not depend on frame rate.

## Playtest outcome (P1-11, M1 sandbox, 2026-12-12)
The project lead played the test cavern at 90 m/s and found all three pings too fast. The default is now
**60 m/s**: about 4.3 s to the window edge and 2 substeps per 60 Hz frame (`assets/tuning/wave.ron`,
`WaveTiming::default`). In the same pass the green phosphor decay went from 0.5 to 0.25 per second, so old
returns clear before the next ping, and the Pulse was cut from 250 m to about 205 m. Notes:
`docs/playtests/m1-sandbox.md`. 90 and 120 m/s stay available as presets for later A/B tests (P6-08).

## Consequences
- Fully coherent "sound takes time" gameplay: creatures react when the wavefront arrives.
- Not physically accurate, so don't market it as such. Tune it in P1-11 for readability.
