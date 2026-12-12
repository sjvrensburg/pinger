# Open questions

Questions an agent must **not** resolve on its own. Each has a default, so
work is not blocked. The owner (project lead) answers by moving the question to
**Decided** and, if it changes the architecture, updating an ADR.

## Open

| # | Question | Source | Default until answered | Blocks |
|---|----------|--------|------------------------|--------|
| Q1 | Ending: the two-pinger surface beacon, or the bleaker "ordered to scuttle"? | GDD 13.1 | Two-pinger ending | Phase 9 |
| Q2 | Permadeath: replacement hull + persistent wreck by default, plus an optional single-hull hardcore mode? | GDD 13.2 | Yes to both | Phase 7 |
| Q3 | Moss: loyal, or complicit? | GDD 13.3 | Loyal | Phase 9 |
| Q4 | Cockpit diegesis: CRT only, or glance away at breakers and leak patches? | GDD 13.4 | CRT only for the vertical slice | Phase 7/11 |
| Q5 | Opt-in microphone input feeding the hull noise bus? | GDD 13.5 | Out of scope until after phase 8 | Phase 11 |

## Decided

| # | Question | Decision (2026-12-12, project lead) | Recorded in |
|---|----------|-------------------------------------|-------------|
| Q6 | Game sound speed | **90 m/s**, kept tunable (30–240 m/s) and retuned by playtest | ADR 0004 |
| Q7 | AI perception model | **Analytic ledger + GPU refinement** inside the slice | ADR 0006 |
| Q8 | Steering | **Heading + throttle** (yaw thrusters), no strafe | review B2, P2-05 |
| Q9 | Minimum-spec GPU | **Mid-range integrated GPU** (Radeon 780M / Intel Arc iGPU class, 2023+) at 1080p60. Budgets assume ~2× headroom on the dev box. | `docs/architecture.md` |
| Q10 | Licensing | **Proprietary code** (all rights reserved, `LICENSE`). **Permissive third-party assets only**: CC0, public domain, CC-BY, OFL. No share-alike or non-commercial assets. | `LICENSE`, `assets/LICENSES.md`, `AGENTS.md` |
| Q11 | Binary assets | **git-lfs for asset file types**, configured now via `.gitattributes`. Small test-map PNG files are exempt. | P0-03, `.gitattributes` |
| — | Wave window scrolling | World-anchored wrap-around window with absorbing border | ADR 0003 |
| — | Trench storage | 2-byte cells in 32×32 tiles + material palette | ADR 0005 |
| — | Audio stack | bevy_seedling with its built-in HRTF | ADR 0007 |
| — | Headless agent play: what agents see | Player-fair by default; oracle opt-in, flagged, never mixed | ADR 0008 |
| — | Headless agent play: interface | Rust session API + JSON-lines (stdio/TCP) + MCP server | ADR 0008 |
| — | Headless agent play: sim backend | Both CPU and GPU-offscreen; CPU default for batches | ADR 0008 |
| — | Headless agent play: timing | From phase 1; every phase has an agent gate | ADR 0008 |
