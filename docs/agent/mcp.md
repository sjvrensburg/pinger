# `pinger-mcp`: PINGER for LLM agents (MCP)

`pinger-mcp` (P6-09) is an MCP server over stdio. An LLM client such as Claude Code plays PINGER
through it. Each session is a `pinger --agent stdio` child process, so several sessions can run at
once and a crashed game ends only its own session. Every session plays on the **fair** channel. No
tool can ask for oracle data, and the server refuses any observation that carries it (ADR 0008 R4).
Observations come back as compact text: the cockpit gauges, the depth strip, the hydrophone, the
menus and the scope. A PNG of the scope can be attached on request.

What the LLM is told is [`llm-player-guide.md`](llm-player-guide.md): the human tester's briefing and
controls card, plus how the tools map to them. The `guide` tool
returns that file whole. The server's MCP `instructions` only point to it, because clients cut long ones: Claude
Code stops after about 4000 characters, which is half the guide. Source: `crates/pinger_playtest/src/bin/pinger-mcp.rs` and
`crates/pinger_playtest/src/mcp/`. Design defaults: open questions Q195–Q198.

## Setup for Claude Code

1. Build the game and the server (release; the game must sit next to the server):

   ```bash
   git lfs checkout          # fonts and audio
   cargo build --release -p pinger -p pinger_playtest
   ```

2. Register the server. In the repository root, either run

   ```bash
   claude mcp add pinger -- target/release/pinger-mcp
   ```

   (local scope, for you only), or put this into `.mcp.json` at the repository root (project scope;
   Claude Code asks once whether to trust it):

   ```json
   {
     "mcpServers": {
       "pinger": {
         "command": "target/release/pinger-mcp",
         "args": ["--out", "out/mcp-sessions"]
       }
     }
   }
   ```

   Claude Code starts the server in the repository root, which is where the game finds `assets/`. If
   you start it from somewhere else, pass `--asset-root /path/to/pinger`, or `--game PATH` when the
   game binary is not next to `pinger-mcp`. Use an absolute `command` path if the client does not
   start in the repository root.
   `cargo run --release -q -p pinger_playtest --bin pinger-mcp --` also works as the command (with
   the same arguments after `--`), once both crates are built. The first build takes longer than the
   client waits for a server to start.

3. Start `claude` in the repository root and check `/mcp`: `pinger` should be connected, with 11
   tools.

### The acceptance run (manual)

The P6-09 acceptance is a manual run: Claude Code completes the P6 tutorial dive, and its replay plays
back in the windowed game. To do it:

1. Do the setup above. Optionally, start a fresh Claude Code session with no other project context.
2. Prompt, for example: *"Use the pinger MCP tools to play one dive of PINGER. Call `guide`
   first. Start a session, play from the title screen to the debrief, think aloud with
   `note` as you go, then end the session with save_replay and tell me the replay path."*
3. `end_session` answers with the replay's path and a command to watch it:
   `target/release/pinger --replay PATH` (windowed; the scope, the HUD, a spectator map on `M`, and
   the notes as subtitles).
4. Optionally, summarise the replay: `target/release/pinger --headless cpu --replay PATH --summary
   out.json`. `recording.note_log` lists the notes.

## Tools

| Tool | Arguments | What it does |
|---|---|---|
| `guide` | | The player guide, whole. |
| `start_session` | `seed?`, `backend?` (`cpu` default, `gpu`), `image?` | Starts a game process and returns the session id (`s1`, ...) and its first screen (the title). |
| `observe` | `session?`, `image?`, `grid?` | Shows the screen again; time does not pass. `grid` adds the scope as a character grid. |
| `act` | `session?`, `pilot?` (levers and `actions`), `ui?` (menu commands) | Moves levers, fires one-shot actions on the next tick, or uses the menus. Only the levers named change (Q196). |
| `step` | `session?`, `ticks` (1–18000), `image?` | Lets time pass (60 ticks per game second), then observes. |
| `hold` | `session?`, `cmd` (levers and actions), `seconds` (≤ 300), `image?` | Sets the levers and lets `seconds` pass. Stops early on a new sound, a warning, an impact, the arm's result or a screen change. |
| `wait_until` | `session?`, `events` (any of `heard_new_cue`, `warning_raised`, `impact`, `screen_changed`, plus at most one of `arrived_at_depth`, `arrived_at_heading`, `ping_faded`), `max_seconds`, `image?` | Lets time pass until one of the events happens. |
| `ping_and_listen` | `session?`, `kind`, `aim_deg?` or `bearing_deg?`, `seconds`, `image?` | Pings, then listens. The answer ends with the walls as the ping drew them at its clearest, one second in, and a picture is of that moment. A sweep is aimed from the heading (`aim_deg`) or by the compass (`bearing_deg`). |
| `turn_to` | `session?`, `heading_deg`, `max_yaw?` (default 1), `max_seconds?` (default 20), `image?` | Turns the short way to a compass heading, steering by the compass in the observation, then lets go of the yaw lever (Q312). A `TURN` line says how it went. An impact, a warning, the arm's result or a screen change stops it; a new sound does not. |
| `note` | `session?`, `text` (≤ 2000 characters) | Stores a think-aloud note in the replay at the current tick. |
| `end_session` | `session?`, `save_replay?` (default true) | Closes the game. Returns the replay path, or deletes the replay. |

`session` may be left out while only one session is open. Errors come back as tool results with
`isError`, and the text says what to do: a bad argument, an unknown session, a refusal from the game,
or a dead game process (the server and the other sessions go on; `end_session` clears a dead one).

### What an answer looks like

After `hold {"cmd":{"yaw":0.2},"seconds":2}` early in a dive:

```text
[s1] tick 127 (2.1 s) | screen dive
RESULT ran 120 ticks (2.0 s), full time
DEPTH 3040.0 m (rated 3150 m) | HEADING 011 | SPEED 0.2 m/s | THROTTLE 10% | TRIM neutral, pumps idle
POWER battery 100%, 700 W | O2 100% | CO2 0.5% | HULL 100%
SYSTEMS scrubber on, thrusters on | silent running on
SONAR charge 5/5, ready: tick sweep pulse | decoys 3
RECORD 0/3
WARNINGS none
GUIDANCE from your last fix, 2.0 s ago: leg 1 to the next point on the way brg 045, about 220 m, depth 3070 m
FATHOMETER rock above 3020.5 m, below 3059.5 m | vertical steady | strip 2990-3090 m, crush 3150 m
HEARD
  nothing but your own sounds
  own: scrubber 55 dB, thrusters 63 dB
SCOPE north up, rim 220 m | dark
PASSIVE beam 073, reach 28 m | no dots
```

After a Sweep:

```text
FATHOMETER rock above 3020.5 m, below 3059.5 m | vertical steady | strip 2990-3090 m, crush 3150 m | echoes: ceiling 3020.5 m (1.1 s ago), floor 3059.5 m (1.1 s ago)
SCOPE north up, rim 220 m | nearest, m: bright green N - NE 44 E - SE - S - SW - W - NW - | amber N 42 NE 41 E 42 SE - S - SW - W - NW -
```

A heard sound reads `low breathing throb #12: brg 095 below, 72 dB (snr +12), low, muffled 6 dB, for
2.0 s`. Sounds are described, never named after what makes them (Q195). The text uses the cockpit's
own words (`! CO2 HIGH`, `RECORDER IN REACH`, `AT BUOY: HOLD STILL`). `EVENTS` lists only what
happened since the session's previous answer.

### Images

- **`cpu`**: the scope disc as the CPU backend rasterises it (CRT palette, no CRT effects), 128 px
  scaled up 4 times (`--image-scale`). It is always captured, so `observe {"image":true}` works at
  any time.
- **`gpu`**: the whole CRT screen, 960 × 540 (the real shaders, every effect). It is captured only
  for sessions started with `image: true`, because it costs a GPU readback every tick. A GPU is
  needed.

## Server options

`target/release/pinger-mcp --help`:

| Option | Default | What |
|---|---|---|
| `--game PATH` | `$PINGER_GAME`, else `pinger` next to `pinger-mcp` | the game binary |
| `--out DIR` | `out/mcp-sessions` | session folders |
| `--asset-root DIR` | `$BEVY_ASSET_ROOT`, else the current folder if it has `assets/` | where the games find `assets/` |
| `--tunables DIR` | | every game reads its tunables from `DIR` |
| `--set KEY=VALUE` | | a tunable override for every session (repeatable), as `pinger-playtest --tunables` with one value: `speed=60` |
| `--tuning DIR` | `<asset root>/assets/tuning` | the shipped tunables `--set` starts from |
| `--sector test\|generated` | `test` | `generated`: sector 0 of the session's seed (as `pinger-playtest --sector generated`) |
| `--seed N` | 0 | the seed of a `start_session` without one |
| `--pin-seed` | off | every session gets `--seed`, whatever seed it asks for (the reply says so); for playtest rounds, so dives stay comparable |
| `--wave-threads N` | the game's | CPU wave solver threads per game |
| `--max-sessions N` | 4 | sessions open at once |
| `--text-only` | off | never attach an image: for a model that takes none, whose provider would end the conversation at the first one |
| `--image-scale N` | 4 | the scope image's scale (1–8) |

The P6-11 playtests fix the variant here (`--set`, `--sector`), not in the prompt. The LLM cannot
change tunables or the channel.

## Session folders and replays

Each session has a folder `<out>/<UTC time>-pid<P>-s<K>-seed<N>/` with:

- `game.log`: the game's stderr;
- the game's automatic recording (`pinger --record-dir`, P2-19), written when the game ends, even if
  the session was never ended or the server went away.

`end_session` (`save_replay` true) closes the game cleanly and returns this `.pingrec`. When the MCP
client disconnects, the server ends every open session and keeps the replays. Notes are protocol
notes: they are in the replay at their tick, the replay viewer shows them as subtitles, and the
telemetry summary lists them (`recording.note_log`).

## Tests

- Unit tests (`cargo test -p pinger_playtest`): the text rendering (snapshots), argument validation,
  the session table, crash isolation with fake games, the fair-only guard, and the tool schemas (no
  oracle, no channel).
- `agent_mcp_session_end_to_end` and `agent_mcp_survives_a_dead_game`
  (`crates/pinger_playtest/tests/agent_mcp.rs`, ignored; `PINGER_AGENT_TESTS=1 scripts/check.sh`).
  They start `pinger-mcp` as a child process, speak MCP JSON-RPC to it, play every tool, check that
  the replay re-runs (`replay ok`) and holds the note, and kill a game under the server.
