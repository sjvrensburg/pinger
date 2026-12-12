# Phase 6: Vertical slice & playtest gate (GDD M6)

Goal: one complete, procedurally generated dive (6–8 chambers, 3 recorders,
extraction) that can be judged against the GDD section 12 success criteria.
It ends in a go/no-go decision.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P6-01 | Dive flow + fail states | P4-10, P2-06, P3-06 | — | todo |
| P6-02 | Manipulator arm, recorders, cargo, extraction buoy | P6-01 | D | todo |
| P6-03 | Moss comms (minimal) | P6-01, P5-04 | F | todo |
| P6-04 | Settings & pause menu (incl. photosensitivity, accessibility) | P5-06 | — | todo |
| P6-05 | Local playtest telemetry + heatmaps | P6-01, P4-08 | C | todo |
| P6-06 | Playtest protocol + questionnaire | — | — | todo |
| P6-07 | Performance/stability pass + Windows build | P6-01 | A | todo |
| P6-08 | **Go/no-go gate** and re-plan of phases 7+ | all above | — | todo |

---

### P6-01 · Dive flow + fail states
- **Spec:** `AppState`: Title → Briefing (text contract) → Dive (descent from the entry) → Extraction → Debrief
  (recovered items, time, damage). Failure covers hull breach, O2 exhausted, CO2 blackout, battery dead, and the Listener.
  Each failure has a short CRT and audio death sequence and a cause-specific debrief line. No saves (B5).
- **Acceptance:** every path is reachable, and every fail state has a headless test.

### P6-02 · Recorders & extraction
- **Spec:** The manipulator is a context action within 6 m of a recorder: it takes 3 s, makes a whine emission, and
  cancels on input. Recovered recorders are counted. Docking at the extraction buoy for 5 s with ≥ 1 recorder
  ends the dive (successful only with all 3; a partial haul is allowed).
- **Acceptance:** a full dive is playable start to finish.

### P6-03 · Moss comms (minimal)
- **Spec:** Text lines (and optional placeholder voice) triggered at dive start, first recorder, thermocline
  crossing, low battery and extraction. They degrade with depth and below thermoclines (dropped words, static).
  Lines live in `assets/text/comms.ron`.

### P6-04 · Settings & pause
- **Spec:** Volumes per bus, bearing ring, haptics, flicker/static intensity, CRT effects intensity, key rebinding
  (bevy_enhanced_input), invert axes. Persisted to the platform config dir (RON).

### P6-05 · Telemetry
- **Spec:** A local JSON log per dive: pings by kind and position, depth over time, chamber visits, time per chamber,
  creature states, death cause. `trenchgen --heatmap log.json` overlays paths on slice PNG images. It is opt-in and never leaves the machine.
- **Acceptance:** the "lost in more than 20 % of rooms" metric can be computed from logs (definition: a chamber
  re-entered ≥ 3 times without progress, or time in a chamber > 3× the median).

### P6-06 · Playtest protocol
- **Paths:** `docs/playtests/protocol.md`
- **Spec:** A script for moderators (headphones, no coaching after the briefing), think-aloud prompts, and a
  post-session questionnaire mapped one-to-one onto the four GDD section 12 success criteria. Record whether
  testers describe sonar in both visual and auditory terms.

### P6-07 · Performance, stability, Windows
- **Spec:** Meet the budgets in `docs/architecture.md`. Run a 30-minute soak test with no leaks (track entity count and
  GPU memory). Windows: install `mingw64-gcc` for `x86_64-pc-windows-gnu` cross-builds, or build on a Windows VM
  with MSVC. Smoke-test there (audio device, Vulkan/DX12).
  The minimum spec is a mid-range iGPU (Radeon 780M / Intel Arc class) at 1080p60. Test on such hardware
  (or a Steam Deck-class device) if available. Otherwise, require half-budget headroom on the dev box.
  `mingw64-gcc` is installed on the dev box (`cargo build --target x86_64-pc-windows-gnu`).
- **Acceptance:** 60 fps for the whole dive at the minimum spec (or within half the budgets on the dev box).
  The Windows build launches and completes a dive.

### P6-08 · Go / no-go gate
- **Paths:** `docs/playtests/vs-01.md`
- **Spec:** Run ≥ 5 playtests with the protocol. Score each success criterion: pass, partial or fail, with evidence.
  Include the sound speed A/B (ADR 0004). Decide: **Go** (start phase 7 planning), **Iterate** (list specific fixes and re-test), or **Rethink** (a core
  mechanic is not working; revise the GDD). Then break phases 7–12 of
  [`roadmap-post-slice.md`](roadmap-post-slice.md) into tasks in this same format.
