# Implementation plan

A phased plan for coding agents (and humans) to build PINGER from the scaffold
to the vertical slice, then on to a full game. Phases 0–6 are specified
down to the task level. Phases 7–12 are a roadmap that gets broken into tasks
**after** the vertical-slice gate (P6-08), because the playtest will change them.

**The game must be fully playable headlessly by AI agents** (ADR 0008): from phase 1 on, every
phase has an **agent gate**, and every feature ships with its command and perception data.

Read first: [`AGENTS.md`](../../AGENTS.md), [`ADR 0008`](../adr/0008-headless-agent-play.md), [`docs/architecture.md`](../architecture.md),
[`docs/design/gdd-review.md`](../design/gdd-review.md).

## Phases

| Phase | File | Goal | GDD milestone | Exit gate | Agent gate (ADR 0008) |
|---|---|---|---|---|---|
| 0 | [phase-0-foundation.md](phase-0-foundation.md) | Workspace, tooling, tunables, test harness, runtime modes, command stream, protocol crate | — | `check.sh` green; tunables hot-reload | `--headless cpu --ticks N` runs; checksums are reproducible |
| 1 | [phase-1-wave-phosphor.md](phase-1-wave-phosphor.md) | GPU FDTD + CRT phosphor sandbox on a hand-built cavern; CPU backend in-game | M1 | Pings readable in the sandbox; CPU/GPU parity; ≤ 3 ms GPU | Commands fire pings headlessly; scope observation matches on CPU and GPU |
| 2 | [phase-2-vessel-trench.md](phase-2-vessel-trench.md) | 2.5D trench volume, sub controller, slice streaming, ghost contours, fathometer; session API + JSON-lines | M2 | Fly a hand-built 3D sector by sonar + fathometer | `waypoint_pilot` bot flies `test_sector` over stdio, ≥ 5× real time |
| 3 | [phase-3-acoustic-ai.md](phase-3-acoustic-ai.md) | Emission pipeline, ledger, GPU listener readback, Latcher + simplified Listener; `HeardCue`s, oracle | M3 | Scripted scenarios pass; Listener can be shaken via the thermocline drop | `cautious` bot shakes the Listener in ≥ 60 % of runs, `reckless` in ≤ 20 % |
| 4 | [phase-4-procgen.md](phase-4-procgen.md) | Seeded sector generator with loop graph, carving, materials, readability check | M4 | ≥ 70 % of seeds accepted; deterministic; ≤ 10 s | Oracle `completionist` finishes ≥ 95 % of accepted seeds |
| 5 | [phase-5-audio.md](phase-5-audio.md) | Dual-bus audio, HRTF, thermocline muffling, signatures, accessibility ring | M5 | Blindfold test: bearing of a contact within ±30° | Played audio ⇔ `HeardCue`s parity |
| 6 | [phase-6-vertical-slice.md](phase-6-vertical-slice.md) | One full dive: 3 recorders, extraction, fail states, playtest; MCP + playtest runner | M6 | **Go/no-go gate** against the GDD section 12 success criteria | An LLM plays title → debrief via MCP; automated report feeds the gate |
| 7–12 | [roadmap-post-slice.md](roadmap-post-slice.md) | Campaign, fauna, narrative, world scale, upgrades, release | — | Re-planned at P6-08 | Every feature agent-playable on arrival; nightly agent matrix |

## Dependency graph and parallel lanes

```mermaid
flowchart LR
  P0[Phase 0 foundation] --> P1[Phase 1 wave + phosphor]
  P0 --> P2a[P2 pure: trench volume, vessel model]
  P1 --> P2b[P2 Bevy: streaming, ghosts, fathometer]
  P2a --> P2b
  P2a --> P4[Phase 4 procgen]
  P1 -->|CPU FDTD P1-02| P4
  P2b --> P3[Phase 3 acoustic AI]
  P2a -->|noise model P2-07| P3
  P2b --> P5[Phase 5 audio]
  P3 --> P6[Phase 6 vertical slice]
  P0 --> G[Lane G: agent play]
  G -->|session API P2-14| P3
  G -->|bots + runner| P6
  P4 --> P6
  P5 --> P6
```

Lanes that can run **concurrently** (separate agents, separate worktrees):

| Lane | Tasks | Touches |
|---|---|---|
| **A: GPU/render** | P1-05…P1-08, P1-10, P2-09…P2-11, P3-02 | `crates/pinger/src/{wave,crt,trench,fathometer}`, `assets/shaders` |
| **B: acoustics (pure)** | P1-02…P1-04, P3-01 | `crates/pinger_acoustics` |
| **C: world data (pure)** | P2-01…P2-04, then phase 4 | `crates/pinger_trench`, `crates/pinger_procgen` |
| **D: vessel (pure + bridge)** | P2-05…P2-08, P2-12, P2-13 | `crates/pinger_vessel`, `crates/pinger/src/vessel` |
| **E: AI** | P3-03…P3-09 | `crates/pinger_fauna`, `crates/pinger/src/ai` |
| **F: audio** | phase 5 | `crates/pinger/src/audio`, `assets/audio` |
| **G: agent play** | P0-08…P0-11, P1-12…P1-14, P2-14…P2-16, P3-10…P3-12, P4-11, P5-10, P6-09…P6-11 | `crates/pinger/src/{command,perception,agent}`, `crates/pinger_agent_protocol`, `crates/pinger_bots`, `crates/pinger_playtest` |

Lane B's P1-02 (CPU FDTD) is the **critical path**: P1-05 ports it to WGSL, P4-07
reuses it, and P1-12 turns it into the headless CPU backend. Start it first. Lane G's P0-08…P0-10
(runtime modes, command stream, determinism) should land **before** the Bevy-side tasks of phases 1–2, because
those tasks build on them.

## Task format

Every task in the phase files has:

- **ID** `P<phase>-<nn>`. It is stable: never renumber, append new tasks at the end.
- **Depends:** IDs that must be `done` first.
- **Lane / paths:** where the work happens. Stay inside them, or say why not in the commit.
- **Goal:** one paragraph.
- **Spec:** what to build, with the decisions already made.
- **Acceptance:** checkable statements. A task is done only when all of them hold
  **and** `scripts/check.sh` passes.
- **Tests:** the tests that must exist when the task is done.

## Status tracking

Each phase file starts with a status table. When you take a task, set it to
`in progress (<agent/branch>)`. When it is merged, set `done (<short sha>)`.
Edit **only your task's row** to keep merges trivial. Status values:
`todo`, `in progress (…)`, `blocked (<reason>)`, `done (<sha>)`, `dropped (<reason>)`.

## Definition of done (all tasks)

1. Acceptance criteria met. Tests listed under **Tests** exist and pass.
2. `scripts/check.sh` passes (fmt, clippy `-D warnings`, all tests, typos).
3. Public items in pure crates have doc comments. New conventions go into `docs/architecture.md`.
4. A tunable number lives in a tunables struct, not in code (from P0-05 on).
5. **Agent parity (ADR 0008):** if the task adds something the player can *do*, it is a `PilotCommand`/`UiCommand`.
   If it adds something the player can *perceive*, it is produced as perception data, serialised into the fair
   observation, and the renderer/audio only draw it. A headless test exercises it through commands.
6. If the task departs from the GDD or an ADR: a new/updated ADR or an entry in
   `docs/design/open-questions.md`, flagged in the commit message.
7. One focused commit (or a small series) on a task branch, merged to `main` fast-forward
   or squash. Message: `P1-02: CPU reference FDTD solver`.
8. Status row updated.

## When stuck

- An API does not exist as described: check `target/bevy-ref` (run `scripts/fetch-bevy-ref.sh`)
  and docs.rs for the **pinned** version, then adapt. Do not downgrade crates.
- A design question an agent should not answer: add it to `open-questions.md` with a
  default, implement the default behind a tunable, and continue.
- A task is too big: split it into `P<phase>-<nn>a/b` rows in the same table and say so.
