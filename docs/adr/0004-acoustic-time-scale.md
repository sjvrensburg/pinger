# ADR 0004: Game sound speed instead of real speed of sound

**Status:** Proposed (2026-12-12), see open question Q6

## Context
With 1 m cells, the real speed (about 1500 m/s) crosses the half-window in 0.17 s.
That is too fast to read, and costs about 37 FDTD substeps per frame.

## Decision
- One tunable `WaveTiming { sound_speed_mps, courant }` (`pinger_acoustics::timing`),
  default 120 m/s and Courant 0.5, which gives about 4 substeps per 60 Hz frame.
- Every consumer of "when does sound arrive" uses `WaveTiming`: GPU substep count,
  AI hearing delay (ledger), audio playback delay of external sounds, echo
  timing on the fathometer.
- Fractional substeps carry over between frames (`substeps_for_frame`), so the rate does not depend on frame rate.

## Consequences
- Fully coherent "sound takes time" gameplay: creatures react when the wavefront arrives.
- Not physically accurate, so don't market it as such. Tune it in P1-11 for readability.
