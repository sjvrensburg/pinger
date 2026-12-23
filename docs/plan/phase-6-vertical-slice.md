# Phase 6: Vertical slice & playtest gate (GDD M6)

Goal: one complete, procedurally generated dive (6–8 chambers, 3 recorders,
extraction) that can be judged against the GDD section 12 success criteria.
It ends in a go/no-go decision.

**Agent gate (ADR 0008):** an LLM agent connected through MCP (P6-09) can play a full dive from the title
screen to the debrief using only the fair channel. The automated playtest report (P6-10) is part of the gate evidence.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P6-01 | Dive flow + fail states | P4-10, P2-06, P3-06 | — | done (de1855a) |
| P6-02 | Manipulator arm, recorders, cargo, extraction buoy | P6-01 | D | done (3b5312e) |
| P6-03 | Moss comms (minimal) | P6-01, P5-04 | F | mostly done (f55ecb1): voiced lines with clips on dive start, recorder aboard, link back after a layer, Listener warning, strike, Latcher; left: extraction and low-battery lines |
| P6-04 | Settings & pause menu (incl. photosensitivity, accessibility) | P5-06 | — | done (5c5dff9) |
| P6-05 | Local playtest telemetry + heatmaps | P6-01, P4-08 | C | done (ae20f34) |
| P6-06 | Playtest protocol + questionnaire | — | — | done (16bdadf) |
| P6-07 | Performance/stability pass + Windows build | P6-01 | A | done (33f084a), Windows smoke test pending |
| P6-08 | **Go/no-go gate** and re-plan of phases 7+ | all above | — | todo |
| P6-09 | MCP server `pinger-mcp` for LLM agents | P2-15, P6-01 | G | done (37da4d5); manual LLM run 2026-12-15: title to debrief works, contract not fulfilled |
| P6-10 | `pinger-playtest` batch runner + automated report | P4-11, P3-12, P6-05 | G | done (4f0b71e) |
| P6-11 | LLM agent playtest protocol + first automated playtest round | P6-09, P6-10 | G | done |
| P6-12 | Prey fauna: a hunted species that occupies the Listener | P3-06, P6-10 | D | done (1d0376f) |
| P6-13 | Campaign balance, encounter and presentation polish | P6-03, P6-10, P6-12 | — | done (p6/P6-13-campaign-polish; [report](../playtests/campaign-polish-2026-12-19.md)) |
| P6-14 | Encounter aftermath and escape strategy matrix | P6-13 | E/G | done (p6/P6-14-encounter-aftermath; [report](../playtests/encounter-aftermath-2026-12-19.md)) |


**Next up (lead, 2026-12-19, after the first dive), in order:**
1. ~~Merge the closing-in branch~~ **done** (04d92c3): vignette, dimming, condensation, damage creaks and the
   recorded breath loops (Q288). Gate incl. GPU and the release agent suite (19/19) green.
2. **The lead's second dive** with everything from the first dive's feedback in: the air clock (Q284), Moss's
   hurry, bump and knock lines (Q285, Q286), crash damage and system knocks (Q286), Moss's idle loops (Q287), the
   close range first and the closing-in effects (Q288). Done with the first dive: the retrim fix.
   **Flown 2026-12-19** (20:00, lost to oxygen, 0/3 recorders). Its three decisions are merged
   (1382d0e): breath and vignette follow the oxygen too (Q289), a recorder in reach is announced
   (tone, Moss, a lit prompt naming the key: Q290), Moss calls a recorder's height relative to the fix (Q291).
   The tone, the new take and the oxygen breath need the lead's ear. Two more from the same dive, merged
   (aadf91f; gate incl. GPU and the release agent suite 19/19 green): Moss's no-progress nudge names its cause (too high, too low, heading the
   wrong way: Q292), and the neutral trim lever brakes and holds the depth (Q293, a vessel rule change). Left
   as it is: the clock as the only pressure on a first dive (the lead: not an issue while learning the
   controls); a ping cost nothing in sector 0, which belongs to the ping-economy item below.
   **The lead's watch of the demo dive (2026-12-20)** gave six more, done on `p6/Q294-Q299-video-feedback`:
   Moss no longer sends the sub back and forth at a leg's start (Q294), ten bump remarks by mood with one
   cool-off in place of "you'll hole her" (Q295), the lines that ask for quiet are urgent whispers (Q296), the
   closing-in vignette covers the whole cockpit (Q297), bots fly on the scope's close range and look out on
   the long range in open water (Q298), and the campaign bot goes dark and still to shake off a Latcher (Q299).
   The new takes and the vignette's strength need the lead's ear and eye.
   **The lead's third dive (2026-12-20, `out/third-dive`, lost to oxygen with 1 of 3 recorders)** gave five,
   done on `p6/Q300-Q304-third-dive`: Moss turns the legs to the buoy when the air only just covers the way
   (Q300), the buoy has its own ring on the scope's rim and beacons from the start (Q301), the buoy takes up a
   sub with nothing aboard (Q302), a ping outlines creatures in the contact colour, the Listener as a swimming
   shape with no depth at which it draws nothing (Q303), and a hit the sub's speed cannot explain gets a
   whispered "something hit you" (Q304). The six new takes need the lead's ear and the Listener's look the
   lead's eye. Open with the lead, each with its default in `docs/design/open-questions.md`: whether the hit
   should follow the drawn shape (Q305), whether the CO2 and battery lines should turn the legs too (Q306, yes: 2026-12-21), the
   Listener warning that was skipped as "from above" at 1.5 m (Q307, fixed 2026-12-21), and whether the Listener's outline is
   plain enough (Q308).
   **After the merge (2026-12-20):** the recordings made before it no longer replay to their checksums and were
   removed (the lead's own dives are kept); `assets/` was checked against what the game loads and holds no
   unused file; a second demo was cut on the merged build (`out/demo-2026-12-20-v2/`, one bot dive that hooks
   the buoy with four seconds of air, and a short clip of the Listener's outline). Nobody has listened to it.
   **Next: the lead's fourth dive** on this build, to try the buoy's mark, the turn-back call and the
   Listener's outline by hand, and to settle Q305 and Q308. Still waiting for the lead's ear: every take since
   Q290, the in-reach tone and the oxygen breath; for the lead's eye: the vignette's strength.
3. **Give B/V (blow / flood ballast) and cabin temperature a role**: the lead found neither mattered in the first dive.
   Present the options one decision at a time.
4. ~~**P6-11:** the first automated LLM playtest round~~ done 2026-12-21: `docs/playtests/vs-01-agents.md`. Q307
   (its first finding) and Q313 (a dock that has begun saves the pilot) are fixed; the amber lines are explained
   in the briefing and by Moss (Q314).
   **Q315 (the lead, 2026-12-21): organic, varied caves with real wrong turns**, on `p6/Q315-organic-caves`:
   room kinds, squeezes and galleries, blind spurs, and four sector characters. Next: the lead flies one of
   each, for the feel and for whether the air budget still fits.
   The second LLM round flew them (`docs/playtests/vs-02-caves.md`): 4 of 12 home, all six deaths a chain of
   Listener bites. **Q316 (the lead, 2026-12-22): the Listener knocks before its first bite and holds off until
   the sub is out of its reach.** Still open from that round, to put to the lead one at a time: no threat in
   sector 0, legs that do not name the objective, the scrubber, layer and decoys unexplained, the arm's
   cancel reason, and two harness gaps (the pilot can override the seed; `hold` stops on every cue).
   **The lead's fourth dive (2026-12-23, `out/fourth-dive`, three dives in sector 0, none cleared)**: fun, but lost
   at the start, no threat from a Listener met at arm's length, and leaving at any time takes the tension out.
   The first is done on `p6/Q324-briefing-map`: a wireframe map of the sector on the briefing, and Moss keeps to
   one recorder (Q324). The second on `p6/Q325-first-sector-listener`: the first sector's Listener warns, then
   bites (Q325 replaces Q322). The third on `p6/Q326-one-life`: one life and one bottle of air for the whole
   game, and the recorders hold the way out (Q326). Next: the lead flies the three together.
   Moss's lines are reviewed with the lead on `p6/Q327-moss-says-less`: fewer words, longer pauses (Q327).
   The story's loose ends are closed on `p6/Q328-story-holds`, with text and one new sentence (Q328).
5. The 2026-12-18 tuning list, reordered by what the dives show: ping economy, the sector ramp, the Latcher
   shed. (The cost of a lost dive is decided: Q326.)
6. **P6-08 gate**, then write phases 7-9 as task files. The story is decided (`docs/design/story-draft.md`):
   eight dives plus the check-out dive for phase 7's campaign; for phase 9 the playback console with an
   oscilloscope trace and Ines's log notes (no crew scenes), scripted Moss lines by dive, the Mimic's voice,
   the trap check word and both endings.
7. Still pending from P6-07: the Windows smoke test.

Known limits: Moss's idle loops show only breathing, small head moves and blinks (EchoMimic is audio-driven, so
the prompted gestures do not appear). P6-03's lines are in: dive start, legs, air at half / warning / critical,
low battery, no progress, bump, knock, extract.

---

### P6-01 · Dive flow + fail states
- **Spec:** Every screen is data first (ADR 0008 R3): a headless `UiScreen` model (title, body text, a list of
  selectable items with stable ids, and settings with their ranges) driven by `UiCommand`. bevy_ui only
  renders it. So agents can navigate menus with `Select("start_dive")`. `AppState`: Title → Briefing (text contract) → Dive (descent from the entry) → Extraction → Debrief
  (recovered items, time, damage). Failure covers hull breach, O2 exhausted, CO2 blackout, battery dead, and the Listener.
  Each failure has a short CRT and audio death sequence and a cause-specific debrief line. No saves (B5).
- **Acceptance:** every path is reachable through `UiCommand`/`PilotCommand` alone, and every fail state has a
  headless test.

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
- **Spec:** One event log shared by humans and agents (the replay `.pingrec` plus a derived JSON summary, ADR 0008 R7). Per dive: pings by kind and position, depth over time, chamber visits, time per chamber,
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
- **Done (2026-12-13):** tooling, measurements and the cross-build. **The Windows smoke test is pending:**
  there is no Windows machine and no `wine` on the dev box. Steps are in `docs/windows.md`.
  - *Tooling.*
    - `pinger --perf-log FILE` (any mode, also agent sessions; `crates/pinger/src/perf.rs`) logs per
      60 frames: frame, main, fixed-tick and update CPU; the GPU spans (wave, FDTD, phosphor, CRT
      composite, ui, upscaling); entity and asset counts; RSS and GPU memory (DRM fdinfo, amdgpu sysfs);
      the load average and the run-queue wait.
    - `--pace-hz N` (headless) paces updates as vsync would.
    - `pinger-soak` (`pinger_playtest::soak`) plays dive after dive in one process through title →
      briefing → dive (the `completionist`; abandoned from the pause menu after `--max-dive-s`) →
      debrief → title, then checks the log's title rows for leaks (Q203).
    - Scripts: `scripts/perf-dive.sh` (one paced whole dive), `scripts/soak.sh` (30 min) and
      `scripts/perf-summary.py`.
    - Tests: `tests/perf_log.rs`, `agent_soak_short` (4 dives, headless CPU) and `gpu_soak_short`
      (4 short dives, headless GPU: the presentation too).
  - *Performance* (`docs/perf.md`, "Whole dives"). Headless GPU paced at 60 Hz, whole `completionist`
    dives in the test sector at 1600×900 and in a generated sector at 1080p (Q201). **60 fps held**: a
    16.73 ms frame interval and no hitch in uncontended seconds. All 1082 non-warm-up hitches fell in
    seconds when other processes held the CPUs (`runq_wait_ms`). Half-budgets:
    - FDTD: 0.09–0.11 ms, **met**.
    - FixedUpdate: 0.30 ms mean, **met**; per-second p95 0.8–0.97 ms, within the full budget.
    - Listener sampling: **met**.
    - Phosphor + composite: **0.50 ms at 1600×900, at the line**, and 0.56 at 1080p (Q204: no change,
      the look is frozen).

    The frame's timed GPU work is about 0.9 ms.
  - *Fix.* `Msaa::Off` on the CRT and scene cameras. It removes the 4× target, the resolve and the
    `msaa_writeback` pass, about 0.18 ms of GPU per frame at 1080p. The look is unchanged: 25 exported
    frames are byte-identical before and after.
  - *Soak* (`docs/perf.md`, "Soak"). 30 minutes in headless GPU, 7 generated-sector dives in one
    process. The first run found a **leak**: the HUD font unloaded and reloaded on every lap, and
    bevy_text 0.20 never frees the old glyph atlases (+5 images and about 6 MB of RSS per dive). *Fix:*
    `presentation::HudFontHandle` keeps the font loaded for the whole run. After the fix, from the second
    title to the last: entities 493 → 493, images 14 → 14, fonts, meshes and materials flat, process GTT
    312 → 314 MB, RSS 373 → 424 MB, levelling off (the last lap −0.7 MB). No leak.
  - *Windows.* `scripts/package-windows.sh` cross-builds `x86_64-pc-windows-gnu` with MinGW (the runtime
    linked statically, system DLLs only), strips the executable (72 MB) and zips it with `assets/`
    (31 MB; layout and steps in `docs/windows.md`). The build is verified; running it is not (Q200
    cross-platform checksums, Q202 distribution).
  - *Departures.* The measurements are headless GPU, not windowed: an unattended background window gets
    no frames on this session. There is no minimum-spec hardware. GPU memory columns are Linux-only.

### P6-08 · Go / no-go gate
- **Paths:** `docs/playtests/vs-01.md`
- **Spec:** Run ≥ 5 playtests with the protocol. Score each success criterion: pass, partial or fail, with evidence.
  Include the sound speed A/B (ADR 0004) and the automated report (P6-10, P6-11). Compare agent proxies with
  human results, and note where they disagree. Agents cannot judge tension or fear: those criteria are scored
  from humans only. Decide: **Go** (start phase 7 planning), **Iterate** (list specific fixes and re-test), or **Rethink** (a core
  mechanic is not working; revise the GDD). Then break phases 7–12 of
  [`roadmap-post-slice.md`](roadmap-post-slice.md) into tasks in this same format.

### P6-09 · MCP server `pinger-mcp`
- **Depends:** P2-15, P6-01
- **Paths:** `crates/pinger_playtest/src/bin/pinger-mcp.rs` (`rmcp`)
- **Spec:** Tools: `start_session{seed?, backend, image?: bool}`, `observe{image?: bool}`, `act{pilot | ui}`,
  `step{ticks}`, `hold{cmd, seconds}`, `wait_until{events, max_seconds}`, `ping_and_listen{kind, seconds}`,
  `note{text}`, `end_session{save_replay}`. Each session is a `pinger --agent stdio` child process (crash
  isolation, parallel sessions). Observations are summarised for LLMs: a compact text rendering of the HUD,
  fathometer and cues, plus an optional scope image (CPU raster, or a GPU screenshot in `headless-gpu`). There is
  no oracle access through MCP, ever. A `docs/agent/llm-player-guide.md` gives the LLM the same briefing and
  controls sheet a human gets, and nothing more.
- **Acceptance:** Claude Code with the MCP server configured completes the P6 tutorial dive in a manual run, and the
  replay plays back in windowed mode.
- **Note:** the windowed replay viewer exists since P2-19 (`pinger --replay FILE`, scope + spectator map,
  `scripts/replay-video.sh` for a video), and `--agent` sessions record themselves when they end.
- **Done:** `pinger-mcp` in crate `pinger_playtest` (`rmcp` 3.13, stdio; the tools in
  `pinger_playtest::mcp`). Setup, tools and an answer sample: `docs/agent/mcp.md`; the LLM's briefing:
  `docs/agent/llm-player-guide.md` (the `guide` tool; until 2026-12-21 the server's MCP instructions, which
  Claude Code cuts at half its length). The text mirrors the
  cockpit's words and describes sounds without naming creatures (Q195); levers change only where named,
  macros stop on salient events (Q196); the scope in text (Q197); replays and notes (Q198; the telemetry
  summary now lists the notes, `recording.note_log`). Tests: unit tests, and the ignored
  `agent_mcp_session_end_to_end` / `agent_mcp_survives_a_dead_game`. **Manual run, 2026-12-15:** two headless
  Claude Code sessions played from the title to the debrief and their replays re-run cleanly; one recovered a
  recorder and was killed by the Listener, neither fulfilled the contract
  (`docs/playtests/llm-acceptance-2026-12-15.md`, with the confusion points for P6-11). Watching those replays in
  the window is left to a human.

### P6-10 · `pinger-playtest` runner + report
- **Depends:** P4-11, P3-12, P6-05
- **Paths:** `crates/pinger_playtest/src/bin/pinger-playtest.rs`
- **Spec:** `pinger-playtest --agents cautious,reckless,waypoint_pilot --seeds 1..200 --tunables
  speed=60,90,120 --jobs 16 --out playtest_logs/<date>`. Runs a matrix of parallel headless-cpu processes. Writes
  replays, per-run JSON and a Markdown/HTML report with **GDD section 12 proxies**: % of rooms "lost" in (P6-05
  definition), time from first threat cue to systems-off, thermocline-drop success rate, completion rate,
  causes of death, ping usage by kind, and resource margins. Reports compare tunable variants with confidence
  intervals and flag the worst 5 replays per agent to watch.
- **Acceptance:** a 3-agent × 3-speed × 50-seed matrix finishes overnight on the dev box, and the report renders.
- **Done:** crate `pinger_playtest` (engine-free; `cargo build --release -p pinger_playtest`), usage in
  `docs/playtests/telemetry.md` ("Automated playtests"). Metrics follow the P6-06 protocol's C2/C3 definitions
  (Q181, Q182) and also read human recordings (`--from-recordings`). Variants: `--tunables stem.path=V1,V2`
  (nested fields, `*K` scaling, `{a,b}` groups) and named `--variant`s (Q183). The telemetry summary gained
  `thermoclines_m`, `cues` and `resources`. Fair bots flew the test sector only until 2026-12-16; they now fly a
  chart of the contract in generated sectors too (Q180, `pinger_procgen::chart`). The acceptance matrix ran in full (plus the completionist, 600 runs,
  about 76 min with 6 games at once): `docs/playtests/auto-2026-12-13.md`. Headline: every bot dies to the
  default test sector's Listener; the sound speed makes no measurable difference.

### P6-11 · LLM agent playtest protocol
- **Depends:** P6-09, P6-10
- **Paths:** `docs/playtests/llm-protocol.md`, `docs/playtests/vs-01-agents.md`
- **Spec:** A fixed system prompt (a playtester persona: "think aloud with `note`") and a fixed briefing.
  Use ≥ 3 LLM runs per variant and compare models where possible. Analyse the think-aloud notes for confusion
  points ("I can't tell if that's a wall") and tag them against the success criteria. Run this **before** the human
  playtests, to catch blockers and unreadable moments cheaply.
- **Acceptance:** the report is filed, and its blocker list is triaged into tasks before P6-08 human sessions.

### P6-12 · Prey fauna
- **Depends:** P3-06 (Listener), P6-10 (runner, to measure it). Requested by the user, 2026-12-13: the sub is the only
  thing the Listener hunts, so it finds the sub every time (P6-10 report and lever sweeps: 0/600 and 0/360 goals in the
  test sector; the Listener hears a moving sub from ~150 m, well before the sub hears it).
- **Paths:** `pinger_fauna` (species, brain inputs), `crates/pinger/src/ai/`, `assets/tuning/fauna.ron`, sector
  placement (`pinger_procgen` placement and the test sector's world), audio signatures (`docs/design/signatures.md`).
- **Spec:** at least one prey species of a different size from the Listener and the Latcher (e.g. a shoal of small
  clicking grazers drifting between chambers) that makes sounds, flees, and can be caught. The Listener (and maybe the
  Latcher) chooses its target among everything it hears, not only the sub: freshest/loudest track wins, with a
  tunable preference. A hunt on prey ends in a kill or a lost track; the pilot can hear it happen (a signature for
  the prey and one for the kill), so prey also reveal where the Listener is. Deterministic, `StateHash`ed, fair
  observations only (prey are heard like any contact; oracle lists them separately). Placement in both sectors.
- **Acceptance:** the P6-10 matrix on the test sector shows the fair bots surviving measurably longer than without
  prey (CI-separated), and the Listener spends a measurable share of its hunts on prey; headless tests drive a hunt on
  prey and a hunt switching from prey to sub; new sounds get MOSS prompts in the signature sheet (synth placeholders
  until the user approves takes).
- **Done:** the **Chatterer swarm** (Q210): one entity per swarm of 24 small clicking grazers (2 m body), grazing two
  nav nodes, clicking `chatterer.click` (Mid, 105 dB, every ~1.5 s), fleeing a Listener it hears (panic clicks for
  4 s, then silent), hiding, and eaten 8 members a catch, regrowing 120 s after it is eaten out (Q213, Q214). Brain:
  `pinger_fauna::prey` (`fauna.ron` `chatterer`); runtime: `crates/pinger/src/ai/prey.rs` (`creatures.ron`
  `chatterer`, `swarms: 0` turns prey off). **Target choice** (Q211): the Listener's memory keeps a sub and a prey
  quarry; score = interest + `prey_bias` (0.3, prey only) − `stale_per_s` (0.05) × seconds since heard; it switches
  when the other quarry scores `switch_margin` (0.1) higher. A catch (a Listener hunting prey reaching a swarm) makes a
  `listener.kill` (Mid, 125 dB) and a new **`feed`** state, deaf for 30 s (Q212). Sub hunting is unchanged; with no
  prey kinds (the Latcher) the brain is the old one. Prey are `StateHash`ed, heard as cues with a bearing, listed
  apart in `oracle.prey`, drawn on the spectator map; fair observations carry no position. Placement (Q215): 3
  swarms on the test sector's deep side (D, C, the C–D tunnel), and in generated sectors one per patrol chamber
  other than the entry (`procgen.ron` `prey_swarms`; no draws, so acceptance is unchanged; snapshot hashes
  re-blessed). Telemetry records each creature state's `quarry`; the playtest report gained "The Listener's
  quarry" and the dive length, and C3 drops now count a Listener on the sub only. Synth placeholders for the two
  sounds (`Sound::SYNTH_ONLY`), MOSS prompts in `docs/design/signatures.md`. Tests: `pinger_fauna` brain and prey
  unit tests, `crates/pinger/tests/ai_prey.rs` (catch, lost track, prey → sub → prey, fair cues, replay through
  the binary), procgen placement properties.
- **Measured** (2026-12-13, test sector, `--agents cautious,waypoint_pilot,completionist --seeds 1..=20 --variant
  noprey=creatures.chatterer.swarms=0 --variant prey`, 120 runs, 17.5 min with 6 games at once; 95 % intervals,
  bootstrap for means, Wilson for rates):

  | agent | variant | dive length, s (mean) | died | goal met | Listener engaged time on prey | hunts on prey (pooled) | prey caught per dive |
  |---|---|---|---|---|---|---|---|
  | cautious | noprey | 235 [228–242] | 100 % [84–100] | 0/20 | – | 0/40 | – |
  | cautious | prey | **459 [428–495]** | **60 % [39–78]** | 0/20 (8 stalls alive) | 90 % [84–95] | 92 % (219/239) [87–95] | 8.1 [7.2–9.0] |
  | waypoint_pilot | noprey | 143 [137–150] | 100 % [84–100] | 0/20 | – | 0/40 | – |
  | waypoint_pilot | prey | **247 [215–289]** | 90 % [70–97] | 2/20 [3–30 %] | 85 % [81–90] | 68 % (144/211) [62–74] | 5.2 [4.5–6.0] |
  | completionist | noprey | 411 [394–442] | 100 % [84–100] | 0/20 | – | 0/40 | – |
  | completionist | prey | **1073 [929–1230]** | 85 % [64–95] | 0/20 | 94 % [92–96] | 90 % (453/504) [87–92] | 16.6 [14.6–18.8] |

  The acceptance holds: survival time is CI-separated for all three bots (1.7× to 2.6× longer), and 68–92 % of the
  Listener's hunts are on prey. Completion barely moves (2/60 goals, both `waypoint_pilot`): the Listener still
  catches every bot in the end, and prey only buy time. Side effects worth a look: the completionist's C2 (going quiet
  on the first threat cue) falls from 20/20 to 12/20, and the cautious bot stalls alive in 8 dives. The completionist
  rows were played before the bot learnt to read `quarry` (it hid from every Listener that had just heard anything,
  prey included; it now ignores one after prey or feeding). `agent_completionist_sneaks_past_the_creatures` is
  re-pinned from seeds 5, 7 to 7, 15: with prey, seed 5 stalls alive by a swarm the Listener lingers at.
  `trenchgen --seed 0 --batch 24 --playability` with creatures and prey completes 5 of 15 accepted seeds (33 %;
  P4-12's 70-seed batch without prey: 21 %). The C3 drop numbers in this run used the old
  rule (any engaged Listener); the report now counts a Listener on the sub only. Sensitivity: prey are heard on the
  same ledger as the sub (Listener ears, threshold 60 dB), so a full swarm is heard ~100 m off by both; a louder
  sub or a lower threshold shifts the balance back to the sub through the score, not through any prey-specific
  number. `prey_bias`, `stale_per_s`, `feed_s` and the swarm count are the levers (Q216).

### P6-13 · Campaign balance and polish
- **Requested:** unattended campaign playthrough and polish, 2026-12-19; backup before changes.
- **Paths:** fauna/vessel tuning and their tests; `crates/pinger/src/{perception,audio,crt,console}`;
  shaders and tuning under `assets/`; Moss text, recordings and generation scripts;
  campaign playtest tooling/tests and `docs/playtests/`.
- **Spec:** measure all three current campaign sectors, fix demonstrated balance and guidance problems,
  preserve recoverable encounters, and add material depth to the existing cockpit without changing
  layout or world scale. Audit shipped speech against its triggers; re-record misleading advice.
- **Acceptance:** baseline and revised runs with replay checks recorded in a report; a campaign driven
  through commands; deterministic encounter regressions; recorded speech and subtitles agree;
  before/after GPU captures at unchanged dimensions; `scripts/check.sh` passes.
- **Tests:** headless Moss hazard/priority tests, Listener progression behavior, campaign playthrough,
  shader validation/layout checks and GPU render checks. Fear remains a human judgement; report
  observable encounter timing and survival, not an invented fear score.

### P6-14 · Encounter aftermath and escape strategy matrix
- **Requested:** explore and implement encounter aftermath and broader escape testing, 2026-12-19.
- **Paths:** `crates/pinger_fauna/src/brain*`, fauna tuning; `crates/pinger/tests/ai_{listener,clatter,scenarios}.rs`;
  campaign driver, playtest scripts, `docs/playtests/`, and the design decision log.
- **Spec:** after losing a contact, the Listener pauses and makes a bounded, slow check around
  its remembered sound estimate before withdrawing. Ordinary movement sounds are the only new
  clues. Preserve early silence, the post-strike escape window, prey diversion and seeded replay.
- **Acceptance:** compare unchanged baseline and candidate across multiple campaign seeds with
  matched sonar cadence and with/without clatter; retain failures and verify replays. Test the
  aftermath through real commands/hearing, including quiet escape and noisy re-engagement.
  Keep the approved graphics, geometry and resource budgets. Run `scripts/check.sh`.
- **Tests:** bounded and deterministic search, no hidden-position dependency, meaningful heard
  movement separated by silence, preserved strike grace, and campaign strategy outcomes reported
  separately from controlled encounters. Human fear remains an unmeasured outcome.
