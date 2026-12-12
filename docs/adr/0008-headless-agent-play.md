# ADR 0008: The game is fully playable headlessly by AI agents

**Status:** Accepted (2026-12-12, project lead)

## Context
We want automated playtesting. LLM agents should play like thoughtful human testers
(and think aloud), and scripted bots should play thousands of dives for balance and
regression data. This means the **whole** game has to be playable with no window and no
audio device: menus, briefing, dive, extraction, debrief, and later the Ostrander hub.
The agent must also see no more than a player would, or its results say nothing
about human players.

## Decisions (project lead, 2026-12-12)
1. **What agents perceive:** *player-fair by default*. An agent observes only what a
   human could: the CRT image and/or its structured equivalent, the fathometer, gauges,
   comms text, and a transcript of what the hydrophone lets you hear. A flagged **oracle**
   channel (true world state) exists for analysis bots only. Results record which channel
   was used and never mix the two.
2. **Interface:** one in-process Rust **session API** (`reset / observe / act / step`), used
   directly by scripted bots. A **JSON-lines protocol** over stdio or TCP
   (`pinger --agent stdio|tcp:<port>`) carries it to any language, and an **MCP server**
   (`pinger-mcp`) built on that protocol lets LLM agents play through tools.
3. **Simulation backend:** *both*, behind one interface. The **CPU** wave backend
   (`pinger_acoustics` reference solver) is the default for headless batches: no GPU,
   bit-exact replays, many parallel runs. **GPU-offscreen** uses the real shaders via Bevy's
   externally driven headless renderer, for pixel-true CRT screenshots for vision agents.
4. **Timing:** built **from phase 1**. Every phase's exit gate includes an agent check.

## Architectural rules that follow
These are binding on all phases. `AGENTS.md` repeats them.

### R1 · One command stream
The game rules read **only** `PilotCommand` (a per-fixed-tick struct: throttle, yaw, trim, impulses,
toggles, pings, manipulator, decoy) and `UiCommand` (semantic menu actions such as `Select("start_dive")`,
`Back`, `SetSetting{..}`). Human input goes through `bevy_enhanced_input` → commands. Agents write commands
directly. Nothing in the rules reads keyboard, gamepad or mouse state. (BEI's `ActionMock` is only for
testing the human mapping layer.)

### R2 · Fixed-tick determinism
Every rule that affects outcomes runs in `FixedUpdate` (60 Hz), **including the wave
simulation clock**: substeps accumulate per fixed tick, not per rendered frame. Rendering only presents
the latest state. The harness owns time. Same build + seed + tunables + backend + command log gives the
same run: bit-exact on the CPU backend, and within a tolerance on GPU (the readback lag is fixed at a set
number of ticks).

### R3 · Perception as data
Everything a player can perceive is produced as **data** by headless-safe systems in a `perception`
module. That covers: the scope (phosphor persistence and ghost layers), the fathometer trace, HUD gauges and
warnings, comms lines, the `UiScreen` model of whichever menu is open, and **`HeardCue`s**. A `HeardCue` is
what the hydrophone renders: signature id, band, level, and bearing/elevation quantised to the precision
a human gets from HRTF, with the arrival delay. The presentation and audio plugins **only render** this
data, and never compute gameplay information of their own. An agent observation is a serialisation of it.

### R4 · Two observation channels
- `fair` (the default): perception data, plus an optional CRT image (GPU-offscreen backend, or a
  software rasterisation of the phosphor grid on the CPU backend).
- `oracle` (opt-in): true positions, creature states, and the map. It needs an explicit flag at
  session start, and it is stamped into every result and replay header.

### R5 · Runtime modes
| Mode | Plugins | Use |
|---|---|---|
| `windowed` | DefaultPlugins + presentation + audio | humans |
| `headless-cpu` | MinimalPlugins + StatesPlugin + core + perception + CPU wave backend | batches, CI, LLM agents |
| `headless-gpu` | RenderPlugin offscreen (externally driven, `RenderTarget::Image`), no winit/audio | vision agents, screenshots, GPU parity |

### R6 · Agent time model
The simulation is paused between agent calls (virtual time), so a slow LLM is not penalised.
`step(ticks)` advances time while holding the current commands. **Macro actions** reduce the number of calls:
`hold(cmd, seconds)`, `wait_until(event | seconds)` where events include "heard new cue", "warning raised",
"arrived at depth", "ping returns faded" and so on, and `ping_and_listen(kind, seconds)`. A real-time mode
(1×) exists for spectating.

### R7 · Replays
Every session can write a `.pingrec`. Its header holds the protocol and build version, git sha, seed,
tunables (full values), backend and observation channel. The body is the command log run-length encoded
per tick, plus agent notes (think-aloud text) stamped with the tick. Replays play back in windowed mode
for humans to watch, and verify determinism in CI.

## Crates and binaries
- `pinger_agent_protocol` (pure): versioned `serde` schemas (Observation, PilotCommand, UiCommand,
  Request/Response, events), the JSON-lines codec, the `.pingrec` format, and a process client that spawns
  `pinger --agent stdio`. JSON Schema is generated with `schemars` for external tools.
- `pinger_bots` (pure): scripted policies `fn act(&Observation) -> Commands`. They use only the fair channel
  unless they are explicitly oracle bots.
- `pinger_playtest` (pure; bins `pinger-playtest`, `pinger-mcp`): batch orchestration over seeds ×
  agents × tunables as parallel processes, reports, and the MCP server (`rmcp`).
- `pinger` (Bevy): the `command`, `perception` and `agent` modules (session API, transports, runtime modes).

## Consequences
- More up-front structure in phases 0–2 (command stream, perception layer, CPU backend in-game), in
  exchange for headless scenario tests, replays and automated playtests from phase 2 onwards.
- Presentation code becomes thinner and more uniform: it only draws data.
- **Limits:** agents can show that a seed or mechanic is completable, readable or exploitable, and can
  measure proxies for the GDD section 12 criteria. They cannot tell us whether the game is *tense* or
  *scary*. Human playtests stay mandatory at P6-08.

## Amendment (P2-19, 2026-12-12)
- R7's windowed playback exists: `pinger --replay FILE` shows the scope and HUD exactly as the run
  produced them, beside a top-down **spectator map** (true track, walls, pings, impacts, depth). The map is
  **oracle presentation for human replay viewing only**. It lives in the viewer module (`crates/pinger/src/viewer/`),
  is built from simulation state after the rules ran, never feeds the checksum, and is never part of an
  observation: neither channel gains anything, and a test fails if `perception`, `agent` or
  `pinger_agent_protocol` mention it. The `.pingrec` header's `channel` is unchanged and only labels what
  the agent saw.
- Agent sessions record themselves when they end (`out/agent-sessions/`, `--record-dir`, `--no-record`),
  so every agent run can be watched afterwards. The same view can be exported offscreen as frames for a
  video (`--headless gpu --replay FILE --export-frames DIR`).
