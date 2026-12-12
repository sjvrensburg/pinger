# Open questions

Questions an agent must **not** resolve on its own. Each has a default, so
work is not blocked. The owner (project lead) answers by editing this file
and, if it changes the architecture, an ADR.

| # | Question | Source | Default until answered | Blocks |
|---|----------|--------|------------------------|--------|
| Q1 | Ending: the two-pinger surface beacon, or the bleaker "ordered to scuttle"? | GDD 13.1 | Two-pinger ending | Phase 9 |
| Q2 | Permadeath: replacement hull + persistent wreck by default, plus an optional single-hull hardcore mode? | GDD 13.2 | Yes to both | Phase 7 |
| Q3 | Moss: loyal, or complicit? | GDD 13.3 | Loyal | Phase 9 |
| Q4 | Cockpit diegesis: CRT only, or glance away at breakers and leak patches? | GDD 13.4 | CRT only for the vertical slice | Phase 7/11 |
| Q5 | Opt-in microphone input feeding the hull noise bus? | GDD 13.5 | Out of scope until after phase 8 | Phase 11 |
| Q6 | Accept the game sound speed (ADR 0004) as a design rule? | review A5 | Yes, 120 m/s, tunable | Phase 1 tuning |
| Q7 | Accept hybrid AI perception: analytic ledger + GPU readback (ADR 0006)? | review A6 | Yes | Phase 3 |
| Q8 | Steering: heading + throttle, no strafe? | review B2 | Yes | P2-05 |
| Q9 | Minimum-spec GPU? Dev box is a Radeon 8060S iGPU (Strix Halo). | — | "Any Vulkan 1.2 / DX12 GPU from 2020+"; perf budget measured on the dev box | P1-10, P6-07 |
| Q10 | Licence for the repository and for third-party audio (NOAA, IRCAM HRTF)? | — | Proprietary/all-rights-reserved; track every asset in `assets/LICENSES.md` | Phase 5, release |
| Q11 | Binary assets: install git-lfs before the first audio and art land? | — | Yes, install git-lfs when the first binary asset over 1 MB lands (P0-03) | Phase 5 |
