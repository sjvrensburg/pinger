# Agent protocol

How AI agents and scripted bots play PINGER headlessly (ADR 0008). The Rust
types are the source of truth: `crates/pinger_agent_protocol`
(`session.rs` for requests, responses and observations). The game serves them
through `crates/pinger/src/agent/transport.rs`.

## Connecting

```bash
echo '{"id":1,"type":"hello","protocol_version":1}' | pinger --agent stdio --headless cpu
# {"id":1,"type":"hello","protocol_version":1,"build":"0.1.0","capabilities":["fair","oracle","cpu"]}
```

(From a checkout: `cargo run -- --agent stdio --headless cpu`.)

- **stdio:** `pinger --agent stdio --headless cpu|gpu`. One request per line on
  stdin, one response per line on stdout. **stdout carries only responses**;
  logs go to stderr (`RUST_LOG` filters them). End of input or `close` ends the
  process with exit code 0.
- **TCP:** `pinger --agent tcp:PORT --headless cpu|gpu`. Each connection is its
  own session with its own game, on its own thread, so one process can serve
  many agents at once. It listens on `127.0.0.1` only, unless
  `--agent-bind ADDR` names another address (`0.0.0.0` exposes the game, and
  `save_replay` writes files on the game's machine: only do this on a trusted
  network). Once bound it prints `listening=ADDR:PORT` on stdout; `tcp:0` picks
  a free port. `close` or end of input ends that connection only. The server
  runs until it is killed.
- `--agent` needs `--headless cpu|gpu`. The launch options are **defaults for
  every `reset`**:

  | Option | In an agent session |
  |---|---|
  | `--headless cpu\|gpu` | The backend of a `reset` without `backend`. A `cpu` server runs CPU games only (`backend: gpu` is answered `unsupported`); a `gpu` server runs both and lists `gpu` in its capabilities. |
  | `--seed N` | The seed of a `reset` without `seed` (default 0). |
  | `--tunables DIR` | Every game loads its tunables from `DIR`; `reset.tunables` overrides files on top. |
  | `--wave-threads N` | CPU wave solver threads per game (use 1 when running many sessions). |
  | `--screen-size WxH` | Screenshot size of GPU games. |
  | `--record-dir DIR` | Where every game writes its `.pingrec` when it ends (default `out/agent-sessions`). |
  | `--no-record` | Games are not recorded automatically (`save_replay` still works). |
  | `--perf-log FILE` | Every game appends its performance rows to `FILE` (frame and GPU times, entity and asset counts, memory; `docs/perf.md`, P6-07). |
  | `--pace-hz HZ` | Every game runs at most `HZ` updates per wall-clock second (perf measurements; the simulation is unchanged). |

  `--ticks`, `--record`, `--replay`, `--dive`, `--sandbox` and `--wave-backend`
  are refused with `--agent`: use `step`, `save_replay`, the `ui` command
  `select` and `reset.backend` instead.

## Messages

- **JSON lines.** One compact JSON object per line. Each message is an
  envelope: the message's fields with its `type`, plus an optional `id`.
- **Ids.** `id` is the client's: a non-negative integer, echoed unchanged in
  the response to that request. Requests are answered one at a time, in order.
  A response has no `id` if the request had none, or if the line was not JSON
  (or its `id` was not a non-negative integer).
- **Handshake.** The first request is `hello` with `protocol_version` (this
  build: 1). A mismatch is answered `version_mismatch`; send `hello` again with
  the right version.
- **Time** is paused between requests. Only `reset`, `step` and `macro`
  advance it, 60 fixed ticks per game second.
- **Forward compatibility.** Unknown fields are ignored and missing optional
  fields take defaults. Agents should skip event types they do not know.

| Request | Answer | What it does |
|---|---|---|
| `hello` | `hello` | Version handshake: `protocol_version`, game `build`, `capabilities`. |
| `reset` | `observation` at tick 0 | Starts a new game: `seed`, `backend`, `channel`, `obs` (what observations include), `salient` (events that stop macros), `tunables`. Again later: a fresh game (notes cleared). If it fails, the old game is kept. |
| `observe` | `observation` | The current observation. Never changes the game. |
| `act` | `ok` with the tick | `pilot`: new lever positions, held until the next `pilot`, and one-shot `actions` (pings, blow, flood, ...) for the next tick. `ui`: menu commands for the next tick. |
| `step` | `observation` | Runs `ticks` fixed ticks with the current commands. |
| `macro` | `observation` with `macro_result` | Runs a multi-tick action (below). |
| `note` | `ok` | A think-aloud note, stored in the replay at the current tick. |
| `save_replay` | `ok` | Writes the run's `.pingrec` to `path` on the game's machine (relative to its working directory). |
| `close` | `closed` | Ends the session (stdio: the process exits). |

## Errors

Errors never end the session. They are answered with
`{"id":…,"type":"error","code":…,"message":…}`:

| `code` | When |
|---|---|
| `bad_request` | The line is not JSON, not UTF-8, or not a request (unknown `type`, missing or mistyped field), or an argument is invalid (negative seconds, bad tunables RON). |
| `not_ready` | Valid, but not now: anything but `hello` or `close` before `hello`; anything that needs a game before `reset`. |
| `version_mismatch` | `hello` with another `protocol_version`. |
| `unsupported` | Not available in this process, e.g. `backend: gpu` on a `--headless cpu` server. |
| `internal` | The game failed: a replay could not be written, or the game panicked. After a panic the game is gone: send `reset`. |

## Fair vs oracle

Observations are player-fair unless `reset` asked for `"channel":"oracle"`:
they carry what a human could perceive (screen, cockpit gauges, fathometer,
felt impacts, the scope, events) at gauge precision. The oracle channel adds
the true state under `oracle`. The channel is stamped into every observation,
replay and bot report, so oracle runs never pass as fair ones.

`oracle` holds (P3-11), during a dive:

- `vessel`: the sub's true position, velocity, heading and yaw rate,
  effective throttle, cavitation, trim lever, ballast fill and neutral trim,
  pump flow, rock contact, exact `resources` (battery, O2, CO2,
  hull, power draw), and its `switches` as commanded and as `powered`;
- `sector`: bounds, thermoclines, rock density and the unlimited-range rock
  column at the sub;
- `sonar`: the capacitor's exact charge and cycle factor;
- `creatures`, by id: `kind` (`latcher`, `listener`), position, velocity,
  heading, brain `state` (`idle`, `patrol`, `investigate`, `hunt`, `attack`,
  `lose_interest`, `attached`, `feed` (P6-12, a Listener eating a swarm);
  `body` for a scripted Listener body) and seconds in it, `quarry` (`sub`
  or `prey`: what the attended track is of, P6-12), `target`, `interest`,
  the `last_heard` origin estimate and the fused `track` (each with
  `sigma_m`), `attached`, `home`, and a Listener's `footprint` (ellipse and
  depth span);
- `prey` (P6-12), by id: the Chatterer swarms, `kind` (`chatterer`),
  position, `state` (`graze`, `flee`, `hide`; `gone` while an eaten swarm
  waits to respawn), `members` left, times `caught`, and `home`. Absent
  with no swarms;
- `nav`: the creatures' navigation graph, `nodes` (id, name, kind,
  position, depth band, layer) and `edges` (`a`, `b`, kind, length,
  thermocline crossings). The same all dive; it is in every observation so
  each stands alone. `"obs":{"oracle_nav":false}` leaves it out.
- `sub_nav` (P4-11): the sub's navigation graph, with `nav`: the same
  nodes and **every** link of the sector. In a generated sector `nav` is the
  Listener's, which leaves out the tunnels across a thermocline (Q86); the
  sub may take them, so a bot routing the sub reads `sub_nav`. In the test
  sector the two are equal.

- `recorders` (P6-02): every recorder of the dive in placement order,
  `index`, position, `recovered` and `being_recovered` (the arm is on it);
- `buoy`: the extraction buoy's position.

The fair channel never says where a recorder or the buoy is: only their
beacons (heard cues) and the cockpit's cargo panel, see
[Recorders and extraction](#recorders-and-extraction). Kinds and states are
strings: skip values you do not know.

In Rust, the fair `Observation` type has no oracle data at all: it travels
beside it in `ObservationMsg`, and a `pinger_bots::Policy` is handed only
`&Observation`, so a fair bot that reads the truth does not compile. An
oracle bot implements `pinger_bots::OraclePolicy` instead (handed the whole
`ObservationMsg`) and runs with `run_oracle`, which resets on the oracle
channel.

## Macros

`{"type":"macro","action":{"kind":…}}` runs tick by tick and answers one
observation whose `macro_result` says how many ticks ran and why it stopped:

- `hold`: hold `pilot` for `seconds` (its actions fire on the first tick; the
  levers stay set afterwards);
- `wait_until`: keep the current commands until `until` happens
  (`arrived_at_depth`, `arrived_at_heading`, `ping_faded`, `warning_raised`,
  `screen_changed`, `impact`, `heard_new_cue`, ...) or `max_seconds` pass;
- `ping_and_listen`: fire `ping` (aimed `aim_deg` for the sweep), then listen
  for `seconds`.

`stop` is `elapsed`, `until_met`, `salient` (an event of the session's
`salient` set fired first, default: all kinds; `trigger` is the event) or
`exited`.

## Generated sectors

A dive is in the hand-built test sector unless `dive.ron` says otherwise
(P4-10, open questions Q101–Q105). To dive in a **generated sector**, pass a
`dive` override in `reset`:

```json
{"type":"reset","seed":7,"tunables":{"dive":"(sector: Generated())"}}
```

`Generated(campaign: Some(N), index: I, retries: R)`, every field optional:
the campaign seed (default: derived from the reset's `seed`, so the seed picks
the sector), the sector index (default 0) and how many rejected seeds are
retried before the dive falls back to the test sector (default 16). The
generator reads `procgen.ron`, which a `procgen` override changes too. The
sector is generated synchronously when the dive is entered (`ui` `select`
`dive`), between ticks, so it never costs game time. Both tunables are in the
replay, which re-generates the same sector. A generated sector has no route
briefing for the fair bots yet (the oracle `completionist` routes on
`sub_nav`, P4-11); its recorders and extraction buoy are the
generator's placements (P6-02). `--sector` is for humans and plain headless
runs (`pinger --headless cpu --dive --sector generated:2 --ticks N`); the
agent server refuses it.

## Replays

`save_replay` writes the run so far (seed, backend, tunables in force,
channel, the command stream, checksums and notes) as a `.pingrec`.
`pinger --headless cpu --replay FILE` re-runs it and exits 1 at the first
divergent checksum.

**Every game is recorded automatically** (P2-19): when it ends (`close`, a
`reset` replacing it, end of input on stdio, the TCP client going away, and if
at all possible after a panic), the server writes its `.pingrec` to
`out/agent-sessions/` under the game's working directory, or `--record-dir
DIR`, as `<UTC time>-seed<N>-pid<P>-s<K>.pingrec`, and prints
`pinger: session recorded to PATH` on stderr (never stdout). A game that never
ran a tick is not written. `--no-record` turns this off. The wall-clock time is
only in the file name, never in the game.

**Telemetry** (P6-05): `pinger --headless cpu --replay FILE --summary OUT.json`
derives a per-dive JSON summary from any recording, agent or human (pings,
depth over time, chamber visits, creatures, death cause, the lost-rooms
metric), and `cargo trenchgen --heatmap OUT.json` draws it over the sector;
see [`docs/playtests/telemetry.md`](../playtests/telemetry.md). It is
computed offline from world truth and never reaches an observation.

**Watching a replay** (humans): `pinger --replay FILE` (no `--headless`) opens
the replay viewer: the scope, HUD and fathometer exactly as the agent's sub saw
them, beside a spectator map (`M`) of the sector at the sub's depth with its
true track, its pings by kind, hull impacts and dry clicks. The notes show as
subtitles at their tick; checksums are verified as it plays (a `DIVERGED at
tick N` marker, playback goes on). Keys: [`docs/controls.md`](../controls.md),
"Replay viewer". The map is oracle presentation for humans only: it is never in
an observation, and the replay's channel stays what the agent played on.

**A video** (for a phone): `scripts/replay-video.sh FILE OUT.mp4 [SPEED]`
exports the viewer offscreen (`pinger --headless gpu --replay FILE
--export-frames DIR`, a GPU is needed) and encodes it with the system ffmpeg.
`SPEED` `sound` gives a real-time video with the game's sound (Q252:
`--export-audio OUT.wav` renders the game's audio graph offline over the same
ticks, the shipped mix, no audio device needed).
`scripts/watch-bot.sh [SEED] [--video OUT.mp4]` flies `waypoint_pilot` around
the test sector and opens (or renders) its replay.

## Clients

Rust: `pinger_agent_protocol::client` (no engine, std only).
`ProcessClient::spawn(cmd)` starts `pinger --agent stdio ...` as a child
process, `TcpClient::connect(addr)` connects to a TCP server. Both number
their requests and check the ids: `request(&Request) -> Response`, plus
`hello`, `request_observation` and `request_ok`, which turn error responses
into `Err`.

Other languages: write one JSON object per line, read one per line. The JSON
Schema below describes every message.

LLMs (Claude Code or any MCP client): `pinger-mcp` (P6-09) serves the game as
MCP tools, one `pinger --agent stdio` child per session, fair channel only,
with observations as compact text: [`mcp.md`](mcp.md) (setup, tools) and
[`llm-player-guide.md`](llm-player-guide.md) (what the LLM is told).

## Bots

Scripted bots live in the engine-free crate `crates/pinger_bots` (P2-16):

- `Policy`: `act(&Observation) -> Vec<Request>`, plus `status()` (running,
  done, failed) and `progress()` (grows while the bot gets somewhere).
- `run(transport, policy, config)`: says `hello`, `reset`s (seed, `obs`,
  `salient` from `RunConfig`), feeds the policy every new observation, and
  ends the run on completion, a crash (transport error, game error, policy
  panic), a stall (no progress for `stall_s` game seconds), too much hull
  damage or a timeout. Every run then gets a `note` with the verdict and a
  `save_replay` to `RunConfig.replay_path`; the `RunReport` names the replay
  and the speed-up (game seconds per wall second).
- Transports: the protocol `Client`/`ProcessClient` (stdio, TCP), or
  `FnTransport` around any closure, e.g. the game crate's
  `agent::transport::Server::handle` for an in-process run.
- `Briefing`: a route on paper (start, then per leg a kind, compass bearing,
  distance and depth from the previous waypoint), never coordinates.
- `waypoint_pilot`: flies a briefing from the fair channel only. It keeps a
  dead-reckoned plot (speed log along compass heading) and an occupancy map
  of scope returns per 5 m depth band (green byte ≥ 60 rock, lit below that
  water), sweeps ahead when the way is unknown or its last look is stale and
  the Sweep lamp is lit, holds the briefed depth clamped 4 m off the
  fathometer's ceiling and floor with the trim lever (flood/blow for big
  changes, retrim on drift), and finds a shaft by pulsing at its charted
  position and fitting a circle to the amber rim contour below, which also
  fixes the plot.

The phase-2 gate test, `crates/pinger/tests/agent_waypoint_pilot.rs`
(`agent_waypoint_pilot`, gated: `PINGER_AGENT_TESTS=1 scripts/check.sh`), flies
the test sector A → B → chimney → C → D → ramp → A over stdio, then checks the
replay with an oracle session (chambers in order, the thermocline crossed both
ways) and `pinger --replay`. The same briefing is committed as
`crates/pinger_bots/examples/test_sector_briefing.json` (a test keeps it equal
to the generated one). To fly a briefing by hand:

```bash
cargo build --release -p pinger
cargo run --release -p pinger_bots --example fly -- --game target/release/pinger \
    --briefing crates/pinger_bots/examples/test_sector_briefing.json --seed 16 \
    --replay out/run.pingrec --verbose
target/release/pinger --replay out/run.pingrec    # watch it
```

or simply `scripts/watch-bot.sh 16`.

### Threat bots

Two bots for the phase-3 gate (P3-12), both on the fair channel only, both
flying a briefing through an inner `WaypointPilot`, both ending on `dive_end`:

- `Cautious` (`pinger_bots::cautious`, `CautiousConfig`): silent running and
  neutral trim all the way; no pings on a transit leg, Ticks with an
  occasional Sweep in passages. `ThreatEars` follow the
  loudest non-self `HeardCue` (any of them is a threat). On one it runs dark
  (everything off, throttle 0) and listens; if the cue **closes in** (rose
  ≥ 3 dB in 6 s, ≥ 82 dB, or a steady bearing for 4 s) and a thermocline
  shaft is within 40 m, it makes for the mouth and drops. Thermocline shafts
  are always crossed by the **drop**: flood, everything off, sink, blow 32 m
  below the thermocline, wait dark ≥ 75 s (and 25 s after the last threat
  cue), fly on without a retrim. Every decision is a replay `note`
  (`cautious: ...`). `stats()` counts alerts, drops and closings.
- `Reckless` (`reckless_config()`): the same pilot at full throttle with a
  Sweep look-ahead every ~4 s; cues ignored.

Both report `RunConfig`s with `threat_limits()` (600 game s; `cautious` also
asks for `heard` events as salient). The Listener is audible while it moves
(`listener.presence`, Low band, louder the faster it goes, silent at rest;
Q60). Doctrine and numbers: open question Q63.

The encounter (`crates/pinger/tests/support/threat_encounter.rs`, Q62): the
sub starts at rest in chamber B near the B–C chimney, one Listener rests
elsewhere in B, and the briefing goes down the chimney across the thermocline
and across C to the C–D tunnel. The starts vary per seed and are set only
through `reset` `tunables` (`dive` for the sub's start, `dive.ron`, Q61;
`creatures` for the Listener), so every run's `.pingrec` replays. Survival is
"the dive did not end and the bot reached the C–D tunnel mouth".

The gate, `crates/pinger/tests/agent_threat_bots.rs` (`agent_threat_bots_gate`,
ignored; `PINGER_AGENT_TESTS=1 scripts/check.sh` or
`cargo test --release -p pinger --test agent_threat_bots -- --ignored`): 50
seeds per bot in parallel (`THREAT_SEEDS`, `THREAT_JOBS`), a table per run
(verdict, hits, drops, closings, game time, first threat), an oracle account of what the
Listener did (each replay re-run in an oracle session by the harness only;
`THREAT_TRACE=cautious-06` prints one run's Listener every 10 s), and
`pinger --replay` of one run per bot. Replays land in
`target/tmp/agent-threat-bots/`. `threat_bots_smoke` (always on) plays one
seed of each.

### The completionist (playability, P4-11)

`Completionist` (`pinger_bots::completionist`, `CompletionistConfig`) is an
**oracle** bot (`OraclePolicy`): it plans over `oracle.sub_nav` the shortest
order through the waiting recorders to the buoy (every order up to seven
recorders, by path length; again after each recovery), flies it on the true
pose (yaw, throttle, trim lever), settles over each recorder, works the arm,
docks at the buoy and reads the debrief. It never pings and cruises at most
2 m/s. Its stealth is an open-water estimate of what each Listener would hear
(the source levels of `noise.ron`, spreading, absorption and thermoclines,
less a margin): it caps the throttle, waits dark when nothing is allowed,
changes depth or works the arm only when unheard, takes some margin off after
long waits (the estimate knows no rock), hides when a Listener has just heard
something and slips away from a point a Listener is coming to; a Latcher on
the hull: everything off until it lets go.
`stats()` reports recorders recovered, the debrief, game time, battery and O2
(end and lowest), hull, the closest creature, impacts, re-plans, the failure
cause and a log; every decision is also a replay `note`.

`pinger_bots::playability::play` dives one generated sector with it through a
game binary (`--agent stdio --headless cpu --no-record --wave-threads 1`;
sector via the `dive` override `Generated(campaign: Some(seed), retries: 0)`).
The batch is `trenchgen`:

```bash
cargo build --release -p pinger
cargo trenchgen --seed 0 --batch 100 --playability [--jobs N] [--out DIR]
```

It prints a row per seed, the completion rate against the phase-4 gate
(≥ 95 % of accepted seeds) and the failing seeds with their causes (and
replays, with `--out`). `--no-creatures` dives without creatures (the
generator's half: routes, reach, resources); `--trace S` logs every creature
each S game seconds into the rows. The ignored tests `agent_completionist_*`
(`crates/pinger/tests/agent_completionist.rs`) dive a few seeds and check
determinism. Defaults: open questions Q133 and Q134.

## Screens

Every screen is data (P6-01, ADR 0008 R3): `ui` in every observation is what
the player sees, `{"id","title","body":[lines],"items":[{"id","label"}],
"settings":[{"key","label","value","range"}],"back"}`, with `ui.id` equal to
`screen`. Drive it with `act` `ui` commands: `{"type":"select","id":…}` an
item, `{"type":"advance"}` the first item, `{"type":"back"}` where `back` is
true, `{"type":"set_setting",…}` any listed setting. Unknown ids do nothing.
Screen changes raise `screen_changed` events.

| Screen | Items | Next |
|---|---|---|
| `title` | `continue_campaign` (only with a campaign in progress), `new_campaign`, `settings`, `credits`, `exit_to_desktop` (ends the game and with it the session). Not listed, but `select` takes them (Q338, Q339): `new_dive` (one dive outside the campaign), `dive` (the same without the briefing, what the bots send), `sandbox` | `briefing`, `dive`, the menus, `sandbox` |
| `briefing` | `start_dive`, `back` | `dive`, `title` |
| `dive` | none | once the dive ends: the death sequence (10 s, `flow.ron`; Q351), then `debrief` |
| `extraction` | `continue` | `debrief` (also by itself after 3 s; reached by docking at the buoy, P6-02) |
| `debrief` | `title`, `new_dive` | `title`, `briefing` |
| `debrief` in a campaign | `new_dive` (labelled `NEXT SECTOR`), `title`; once the campaign is lost `new_campaign` and `title` (Q326); once the campaign is complete `play_recorder` (also `Advance`, Q321) and `title` | `briefing`, `title`, `recorder` |
| `paused` (menu) | `resume`, `settings`, `abandon_dive`, `quit_to_title` (in a campaign dive `abandon_dive` is labelled `GIVE UP (ENDS THE CAMPAIGN)` and there is no `quit_to_title`, Q326) | `dive`, `settings`, `debrief`, `title` |
| `settings` (menu) | `back`, `controls`, `credits`, `reset_settings` | where it was opened, `controls`, `credits` |
| `controls` (menu) | `back`, `reset_controls` | `settings` |
| `credits` (menu) | `back` | where it was opened |
| `recorder` (menu, Q321) | `back` | `debrief`; the body is the transcript of the *Tern*'s last recorder, which plays while it is open |

**Menus hold the clock** (P6-04, Q150). `{"type":"select","id":"pause"}` in a
dive that has not ended opens `paused`; `settings` and `credits` on the title
open those menus. While a menu is open no tick runs: `step` and the macros
return at once with no ticks (`macro_result.ticks` 0) and the observation's
`tick` stands still, so send the next `ui` commands with a `step` of 1 (one
update handles them). Menu commands take no time, raise no events and are
not recorded; settings changed in a menu apply at once and are recorded on
the first tick after the last menu closes, and `abandon_dive` /
`quit_to_title` become tick commands there (the debrief's `outcome` is then
`abandoned`). `resume`, `back` or `advance` on `paused` closes it. Settings:
`settings` lists every setting with its range (volumes in dB, video dials
0–1 that only reduce effects, toggles); `controls` lists the dive's key
bindings (`bind.<action>`, range `{"kind":"key"}`, value key names such as
`"KeyW ArrowUp"`); a refused `set_setting` (unknown key, a key bound to
another action) changes nothing and `ui.body` says why. Bindings only matter
to a human at a keyboard. Headless sessions always start from the default
settings.

`reset` still starts a fresh game on `boot`, then `title`, as before (Q107):
`[{"type":"select","id":"new_dive"}]`, a `step`, `[{"type":"select","id":"start_dive"}]`
and a `step` reach the dive through the briefing; `[{"type":"select","id":"dive"}]`
goes straight there. A dive is never saved: after the debrief, `new_dive` starts a
fresh dive (or `reset`).

**The campaign** (Q248). `new_campaign` on the title opens the briefing of sector 1
of a run of generated sectors (`flow.ron` `campaign_sectors`, 3). A campaign dive is
always in `generate(campaign seed, sectors cleared, procgen.ron)`, whatever `dive.ron`
`sector` says. Only a fulfilled contract (`debrief.success`: extracted with every
recorder) clears a sector, and the next dive is one sector on, where the map's threat
dial and the Listener's tiers are harder. **One life** (Q326, `flow.ron`
`loss_ends_campaign`): a lost sub or a dive given up ends the campaign (`campaign.over`),
and the next one has other maps. **One bottle of air** for the whole campaign
(`campaign.bottle_used`, see [Recorders and extraction](#recorders-and-extraction)).
`title` from the debrief of a cleared sector keeps the campaign, and `continue_campaign`
goes on with it; a campaign that is over cannot be continued.
`advance` takes the first item as everywhere: on the title that is now
`continue_campaign` or `new_campaign` (send `select` `new_dive` for a single dive in
the test sector), and on a campaign debrief it is the next briefing.
Every observation carries `campaign` while one exists:
`{"active","sector","sectors","dives","lost","recorders","complete","bottle_used","over"}` (`sector` counts
from 0 and is the number of sectors cleared; `active` says the screen belongs to the
campaign). The campaign seed is hidden.
`{"type":"load_campaign","save":{"begun":1,"run":{"seed":5,"sector":1,"dives":4,"lost":2,"recorders":5}}}`
as a `ui` command on the title restores a campaign at any point (the windowed game
queues its save file this way on the first tick, so recordings hold it; `--campaign-save
FILE` does the same for a headless run). It is refused off the title.

**The dive ends** (`dive_end.cause`, Q108, Q109) when a resource's failure
alarm fires (`resources.ron`): `hull_breached` (hull 0 %: rock, depth, a
Latcher), `listener` (the hull breached within 3 s of a Listener's ram),
`o2_exhausted` (O2 0 %; not while the dock is counting, `cargo.docking_pct`: a dock that has begun
brings the sub up, but breaking it with the air out ends the dive), `co2_blackout` (CO2 5 %: keep the scrubber on),
`battery_dead` (battery 0 %). During the death sequence `ui.title` is
`DIVE OVER` and `ui.body` the cause's headline. On the `extraction` and
`debrief` screens `debrief` carries the numbers:
`{"outcome":"lost"|"extracted"|"abandoned","cause","duration_s","hull_pct","recorders_recovered","recorders_total","success"}`
(`success`: extracted with every recorder; a partial haul is `extracted` but not a success, with its
own debrief title), and the debrief's `ui.body` starts with the cause line (`assets/text/debrief.ron`).

## Recorders and extraction

The contract (P6-02, open questions Q122–Q127): recover the 3 recorders with the manipulator arm,
then dock at the extraction buoy. **The recorders hold the way out** (Q326): the ship drops the sub and leaves,
and nobody knows where it can be lifted until the *Tern*'s log, split across the three recorders, is aboard. Until
the last recorder is aboard there is no buoy: no beacon, no `guidance.buoy_mark`, no `briefing_map.buoy`, no leg to
it, and no `turn_back`. With the last one Moss says so (`moss.line` `exit_found`), the beacon starts and the legs lead there
(`guidance.buoy_mark` comes with the last of them, Q358).

- **Finding them:** each waiting recorder's locator beacon is a non-self `recorder.beacon` cue (High
  band, a click every 1.5 s, heard from about 40 m), the buoy's a `buoy.beacon` cue (every 2.5 s, about
  100 m; from the moment the last recorder is aboard, Q326). A beacon is one ongoing cue while its clicks keep coming (`hearing.ron` `periodic_hold_s`), so
  it raises one `heard` event, not one per click. Both carry a bearing. Creatures ignore them.
- **The arm:** `PilotAction::Manipulator` starts on the nearest waiting recorder within 6 m. Hold
  still for 3 s: throttle and yaw within 0.05 of 0 and no other action (trim and the switches are
  fine), or the arm cancels. It whines while it works (`manipulator.whine`, a self cue; creatures hear
  it). A recovered recorder stops beaconing.
- **Docking:** within 8 m of the buoy, at most 0.3 m/s, with the dock ready and the arm
  idle, for 5 s: the dive ends by extraction (`extraction`, then `debrief`). There is no buoy before the
  whole contract is aboard, so there is no leaving with less (Q326; before it, Q242 and Q302).
- **The bottle of air** (Q326; `recorders.ron` `drone`): once per campaign (or single dive), with the oxygen below
  75 % and a link to the surface, `{"type":"call_air"}` sends for it from wherever the sub is. A drone launches after
  15 s from the place the dive started, swims the passages at 3 m/s (faster on a long way: it is there within 150 s) and stops about 25 m short of where the sub was
  when it called. It is **loud** (`drone.motor`, a non-self cue, Low band, all the way) and the Listener hears it as
  well as you do; waiting, it idles more quietly (High band). While it waits, Moss's legs lead to it (`guidance.goal`
  `air`). Take the bottle with `manipulator` within 6 m, held still for 3 s as for a recorder: 50 % of oxygen, about ten
  minutes. The sub goes on breathing its own air until then, so call early: the wait can cost 12.5 % of oxygen, and at 10 % there may be no time left. The
  oxygen does not run out while the arm is on the bottle. Once aboard it feeds the cabin over a minute, 50 % a minute
  (`resources.ron` `o2_refill_pct_per_min`, Q355).
- **`hud.cargo`** (fair, during a dive): `recorders_aboard`, `recorders_total`, `in_reach` (the arm
  would start), `arm` (`idle`, `working`, `recovered`, `air_aboard`, `cancelled`, `nothing_in_reach`; the last four
  for 2 s after the event), `arm_pct`, `at_buoy`, `dock_ready` (holding still would dock), `docking_pct` (while docking),
  `air` (the bottle: `none`, `ready`, `coming`, `waiting`, `spent`), `air_callable` (`call_air` would be answered
  now), `air_eta_s` (while it comes), `air_in_reach` (the arm would take it), `air_flow_s` (aboard,
  the seconds it still feeds the cabin).

## Files

| File | What |
|---|---|
| [`protocol.schema.json`](protocol.schema.json) | JSON Schema of request and response lines and `.pingrec`. Regenerate with `cargo run -p pinger_agent_protocol --bin schema > docs/agent/protocol.schema.json` (a test fails when it is stale). |
| [`examples/transcript.jsonl`](examples/transcript.jsonl) | a session as it went over stdio: request, response, request, ... |
| [`examples/requests.jsonl`](examples/requests.jsonl) | one example of every request |
| [`examples/responses.jsonl`](examples/responses.jsonl) | example responses |

Observations grow phase by phase (`scope` in P1-13: the PPI disc as two base64 byte planes, layout and quantisation in `pinger_agent_protocol::scope`; `screenshot` in P1-14: the whole CRT screen with every effect as a base64 PNG, `headless-gpu` only, default 960×540 (`--screen-size`), about 0.9 MB of JSON with the noise floor on, and `screenshot.tick` is the tick it shows, 2 ticks behind the observation; HUD, fathometer and impacts in phase 2; `passive` in P2-18: the ambient sweep's beam bearing, range and faint dots relative to the sub, also drawn into the scope's PNG raster, dots optional with `obs.passive_dots`;
`heard` in P3-10: what the hydrophone hears, `active` and `recent` cues with a signature, band, whole-dB level and SNR, a bearing jittered and rounded to 5°, `above`/`level`/`below`, onset tick and duration; a world sound appears only after its travel time and only if it beats the ambient plus the sub's own noise, so running dark hears more; the sub's own systems, pings and impacts are `is_self` cues with no bearing; a new cue that is not the sub's own also raises a `heard` event (salient by default; `wait_until` `heard_new_cue`); never an origin or a range;
`listener.presence` in P3-12: a moving Listener's wash, a non-self Low cue that rises as it comes; `hud.decoys` in P3-07: clatter charges left (3 per dive), thrown along the heading by `PilotAction::Decoy` (a no-op with none left), heard as the self cue `clatter.launch` and, once the charge lands, as 3–6 non-self `clatter.click` cues over ~10 s (they never light the scope; where a charge lies is oracle-only, `oracle.decoys`, Q68–Q70); `dive_end` in P3-06: present once the dive is over (`tick`, `cause`), with a one-time `dive_ended` event; from then on the sub ignores levers and actions (everything off, throttle 0); since P6-01 it stays through the debrief;
`ui` and `debrief` in P6-01, see [Screens](#screens); `hud.cargo` and the beacon cues in P6-02, see
[Recorders and extraction](#recorders-and-extraction); in P6-12 the prey: `chatterer.click`, a non-self
Mid cue of a grazing or panicking Chatterer swarm (bursts every ~1.5 s, held as one ongoing cue), and
`listener.kill`, a loud one-off Mid cue where a Listener caught a swarm; where swarms are is oracle-only,
`oracle.prey`, Q210–Q214); `listener.warning` (Q238, Q240): a non-self Low cue, held as one ongoing cue, for the
25 s a Listener stays wary of the sub after a strike; a ping it hears ends the warning and the cue. Every new field is optional.

Settings (`ui` `set_setting`, applied on the tick that latches them, recorded in replays):
`access.bearing_ring` (P5-06, bool, off by default) turns on the accessibility bearing ring, faint arcs at
the scope's rim in the 30° sectors of the contacts the hydrophone hears. It is drawn from the same `heard`
cues an agent already gets, so it adds nothing to the observation; it shows in `screenshot` frames. Unknown
keys are ignored. The heard-bearing smear on the passive sweep (always on) also shows in the `scope` PNG.
Two pings (Q258): `tick` (all round, about 30 m) and `sweep` (a forward cone, about 100 m, `aim_deg` clockwise from the
heading). The third ping of earlier versions, `pulse`, is gone: a command or a recording that names it is refused as
unknown, and `hud.sonar.ready` has no `pulse` lamp.
**Silt is soft** (Q356): the sounding, echo and look-ahead sample of a silt floor carry `floor_soft` / `soft` = `true`
(absent over rock), because silt swallows most of an echo and smears the rest: the strip draws it as a faint grainy
band where rock is a hard line over hatching. On the scope silt is the dimmer wall. `siltback.rush` is a non-self Low
cue, continuous while it lasts: something broad coming up out of the silt close by.

The fathometer's clearances and look-ahead (Q257): `fathometer.clearance_up_m` / `clearance_down_m` are the metres
of water between the hull and the ceiling / floor of the newest sounding (absent with no rock in the sounder's range).
`fathometer.ahead` is what the last own ping saw ahead (absent before the first ping and 12 s after the last):
`bearing_deg` (the bow's, or a sweep's aim), `reach_m` (tick 30, sweep 90), `samples` nearest first, each
`{range_m, ceiling_m, floor_m}` for the column at that range from where the ping was sent, at the ping's depth
(`ceiling_m` / `floor_m` absent: open within the sounder's range), `blocked_m` when rock closes the way at that depth,
and `advanced_m`, how far the sub has come along the bearing since. Samples appear in order of range as their returns
come back (`2·range / c`), so a fresh look-ahead is short. It is a slice along one bearing at one depth, and it does
not update until the next ping. The strip draws exactly this.
The scope's range switch (Q256): the pilot action `{"type":"scope_range"}` flips the scope between the long range
(220 m to the edge) and the close view (80 m); `hud.scope_range_m` is the radius in force, and every dive starts on
the close view (Q288). The scripted pilots fly on it and look out on the long range for a few seconds after a sweep
in open water (Q298, `pinger_bots::look`). The `scope` observation covers the range in force at the same `size`, so `metres_per_px` changes
with it (the close view is the same water, 2.75 times finer). On the screen the scope also carries bearing ticks
and numbers, ring ranges and the sub's hull to scale; none of that is in the `scope` planes, which stay the bare
phosphor, north-up and centred on the sub. The switch makes no sound and does not interrupt the manipulator arm.

The cockpit console's view (Q270, Q272): `{"type":"focus","view":"sonar"}` (`console`, `sonar`, `btr`,
`fathometer`, `comms`, `systems`) brings one instrument up large on the human's screen, or the whole console back.
`hud.view` says which is up; every dive starts on `console`. It is presentation the player chooses, recorded like any
command so a replay shows what the pilot was looking at: it changes nothing in the water or the sub, makes no sound,
does not interrupt the arm, and every other observation is the same in every view. It is in the checksum only while
off the console, so runs that never use it keep their checksums.

The briefing's map (Q324): on the `briefing` screen, and in a dive on the `paused` screen (Q357), `briefing_map` is the surface's chart of the
sector the dive will be in: `rooms` (`id`, the middle `at`, `radius_m`, `top_m`, `bottom_m`, and `recorders`, how
many lie somewhere in that room), the main `passages` between them (`from`, `to`, `radius_m`, `path`), `start_room`,
`start_depth_m`, `start_heading_deg`, the `buoy` (absent since Q326: nobody knows the way out yet) and the depths of the thermal layers (`layers_m`). Every place is
`{east_m, north_m, depth_m}` **from the dive's start**, to the nearest 10 m over the ground and 5 m in depth. It does
not chart the blind side passages, and says nothing of what lives there. A human sees the same as a turning wireframe.
On the pause screen it is the same chart, unchanged: nothing on it says where the sub is now or which recorders are
aboard. While the clock runs it is not there. Headless the map is there on the briefing's first tick; the
windowed game makes the sector while the briefing is read. The quick dive (`dive` on the title) skips it.

Moss's directions (Q255, Q259): in a dive `guidance` carries the leg the surface has called, `{leg, goal,
bearing_deg, distance_m, depth_m, down_m, fix_tick, link, call, call_tick, buoy_mark, turn_back}`. Moss knows the chart, not where the sub is:
only where it last **fixed** the sub (`fix_tick`), which happens when the dive starts, on each of the sub's own
pings and when a recorder comes aboard. `bearing_deg` is the compass point from that fix to the leg's end (one of
eight: 0, 45, 90, ...), `distance_m` the ground range from that fix to the nearest 10 m (never below 10), `depth_m`
the charted depth of the end. On a `recorder` leg (Q291) the call is relative: `down_m` is how far the recorder
lies below the fix (negative: above it; to the nearest 5 m; absent on other legs), and inside 20 m `distance_m` is
to the nearest 5 m, where 0 means the fix was right over it ("RECORDER RIGHT UNDER YOU, ABOUT 15 METRES DOWN.").
Then `goal` what is there (`waypoint`, `recorder`, `buoy` or `air`, the waiting bottle), `call` the text of the last
call and `call_tick` its tick. **Nothing follows the sub between fixes**: without a ping the frame stays as it
was, however far the sub has moved, so steer by it only as far as the fix is fresh, and ping to have the leg
worked again from where you are. `leg` counts the legs from 1; the same leg read again from a new fix keeps its
number and gets a new `call`. While `link` is false (a thermocline crossing's comms dropout) the values are held
and a ping gives no fix. Legs lead to the nearest waiting recorder by the sector's passages, then to the buoy,
each one a straight line from the fix that a sub could fly. Moss keeps to the recorder first picked until another is
far nearer by the way (`switch_ratio`, `switch_gain_m` in `guidance.ron`), and then says so once, before the call
("ANOTHER RECORDER IS MUCH NEARER NOW.", Q324). It is fair: the same call is on the screen (the mark
on the scope's rim and the comms readout). It never gives a position.
`buoy_mark` (Q301) is a ring on the scope's rim: `{bearing_deg, distance_m, down_m, fix_tick}`, which
way the extraction buoy hangs **straight from the last fix** (the compass point, the ground range to the nearest
10 m, and how far below the fix to the nearest 5 m; negative: above). It is there only on the
leg that ends at the buoy (`goal` `buoy`, Q358), where it takes the place of the leg's mark: the scope shows one mark at a
time. Before that leg follow the legs; they are the way. It changes only with a fix.
The buoy's beacon (`buoy.beacon`) sounds from the moment the last recorder is aboard (Q326).
A generated sector hangs the buoy in a chamber other than the one the dive starts in.
`turn_back` (Q300) belongs to dives whose exit is known from the start (`recorders.ron` `exit_in_recorders: false`:
recordings from before Q326); otherwise it stays false, because there is nowhere to turn back to. In those it turns true,
for oxygen for good: at a fix Moss measured the way to the buoy by the passages and
the oxygen left only just covered it (`guidance.ron`: the way at `turn_back_speed_mps`, times `turn_back_margin`,
plus `turn_back_reserve_s`), or the oxygen alarm went critical. From then on every leg leads to the buoy,
whatever recorders still wait, and Moss says so once (`moss.line` `turn_back`: "YOU'VE AIR TO REACH THE BUOY AND NO
MORE. GO NOW. I'LL CALL THE LEGS."). The buoy takes up a sub with nothing aboard (Q302), so turning back empty-handed
ends the dive alive. It is also true while the CO2 or battery alarm is critical (Q306): the legs lead to the buoy then
too, and go back to the recorders once that alarm clears (CO2: a while with the scrubber on).
A creature on the scope (Q303, Q334): where a ping's front passes a creature's body in the sub's slice (the
Listener, a Latcher, the fish of a shoal), the scope draws it in its own colour (yellow), not the walls'.
`scope.contact` is that plane: the same layout as `green`, left out while no creature glows; `green` still
holds those pixels, so a pixel is a creature's where `contact` is at least `green`. A Latcher and a shoal are an
outline that stays where the ping met it. The Listener is a long eel swimming inside its 30 m by 12 m footprint: its
skin answers a ping where it is square to it and the ping can reach it, so the glints slide along the body as it
swims, move with it, and fade over about 2.5 s, leaving a dim trail. From just out of the slice to 40 m above or
below it shows as amber dashes (`amber`) instead, with no depth in between at which it draws nothing. Nothing shows
without a ping.
Otherwise amber is the dashed outline of the rock 15 m above (long dashes) and below (dots) the sub. The briefing says
so, and Moss once a dive when a ping lights some near the sub (`moss.line` `amber_lines`, Q314; in a campaign only in
the first sector of the first and every other campaign, Q327).
The passive sonar's bearing-time record (Q254, always on in a dive) is another drawing of the same `heard` cues:
it shows in `screenshot` frames only and adds nothing to the observation.
`video.static` (P5-04, number 0–1, default 1) scales the CRT static burst of a thermocline crossing (0 = none;
it shows only in `screenshot` frames).

Moss's voice (2026-12-18): besides the leg calls, Moss says short voiced lines when something the pilot perceives
happens, and each one raises a `moss_said` event `{line, text}` on the tick it starts: the same words the comms
panel shows as the subtitle. Lines (`assets/text/moss_lines.ron`): `dive_start` (a few seconds in), `recorder_aboard`,
`link_back` (the link returns after a layer), `listener_warning` (its warning call heard; from above only when it is loud, so near),
`strike` (a hit that hurt soon after a heard warning), `latcher` (a Latcher's scrape heard), `bottle_none` (`call_air`
with the only bottle already called, Q327) and more. The teaching lines (`teach_*`, `amber_lines`) are said in the
first and every other campaign only. He speaks only while
the link is up; nothing in them is beyond what the observation already holds.

The arm's result (Q311): an `arm` event `{outcome}` (`recovered`, `cancelled`, `nothing_in_reach`) fires on the tick an
attempt of the manipulator arm ends. The arm's lamp (`hud.cargo.arm`) shows the same for two seconds only, so a pilot
who looks seldom would miss it. It is salient by default (`salient` kind `arm`): a macro stops on it.

Thermocline crossings (P5-04): when the sub passes through a thermocline (a little past the layer,
`thermocline_fx.ron` `hysteresis_m`), a `thermocline_crossed` event fires with `direction` (`down` / `up`) and
the layer's `depth_m` (the depth `fathometer.thermoclines_m` shows). It is what a pilot feels: for about half
a second the hydrophone goes dull and the scope takes static, and the comms link drops out for 2 s. The
lasting change, sounds across the layer arriving duller and quieter, is already in each cue's `muffle_db` and
`level_db`.

## Examples

<!-- BEGIN GENERATED EXAMPLES -->
<!-- Generated from docs/agent/examples by the test crates/pinger_agent_protocol/tests/examples.rs; do not edit by hand. Rewrite: PINGER_BLESS=1 cargo test -p pinger_agent_protocol --test examples -->

### A session (`examples/transcript.jsonl`)

`→` is a line the agent sent, `←` the game's answer.

```text
→ {"id":1,"type":"hello","protocol_version":1,"client":"example-bot"}
← {"id":1,"type":"hello","protocol_version":1,"build":"0.1.0","capabilities":["fair","oracle","cpu"]}
→ {"id":2,"type":"step","ticks":60}
← {"id":2,"type":"error","code":"not_ready","message":"step before reset"}
→ {"id":3,"type":"reset","seed":42,"obs":{"scope":false,"fathometer_trace":false}}
← {"id":3,"type":"observation","tick":0,"time_s":0.0,"channel":"fair","screen":"boot"}
→ {"id":4,"type":"act","ui":[{"type":"select","id":"dive"}]}
← {"id":4,"type":"ok","tick":0}
→ {"id":5,"type":"step","ticks":3}
← {"id":5,"type":"observation","tick":3,"time_s":0.05,"channel":"fair","screen":"dive","events":[{"tick":1,"type":"screen_changed","screen":"title"},{"tick":2,"type":"screen_changed","screen":"dive"}],"hud":{"depth_m":3040.0,"depth_rating_m":3150.0,"heading_deg":0,"speed_mps":0.0,"throttle_pct":0,"cavitating":false,"silent_running":false,"trim":"neutral","pumps":"idle","battery_pct":100.0,"power_w":680,"o2_pct":100.0,"co2_pct":0.5,"hull_pct":100.0,"systems":{"scrubber":"on","thrusters":"on"},"sonar":{"segments":5,"lit":5,"ready":{"tick":true,"sweep":true}}},"fathometer":{"now_s":0.05,"sample_period_s":0.1,"history_s":60.0,"depth_m":3040.0,"v_z_mps":0.0,"range_top_m":2990.0,"range_bottom_m":3090.0,"crush_depth_m":3150.0,"ceiling_warning":false,"floor_warning":false},"impact":{"count":0},"sonar":{"refused_count":0},"passive":{"bearing_deg":1,"range_m":30.0},"heard":{"active":[{"id":1,"signature_id":"scrubber","band":"low","level_db":55,"snr_db":-9,"elevation":"level","onset_tick":2,"duration_ticks":2,"is_self":true},{"id":3,"signature_id":"thrusters","band":"low","level_db":60,"snr_db":-3,"elevation":"level","onset_tick":2,"duration_ticks":2,"is_self":true}]}}
→ {"id":6,"type":"act","pilot":{"throttle":0.5,"trim":"negative"}}
← {"id":6,"type":"ok","tick":3}
→ {"id":7,"type":"macro","action":{"kind":"ping_and_listen","ping":"sweep","aim_deg":30.0,"seconds":2.0}}
← {"id":7,"type":"observation","tick":123,"time_s":2.05,"channel":"fair","screen":"dive","events":[{"tick":1,"type":"screen_changed","screen":"title"},{"tick":2,"type":"screen_changed","screen":"dive"}],"macro_result":{"ticks":120,"stop":"elapsed"},"hud":{"depth_m":3040.4001,"depth_rating_m":3150.0,"heading_deg":0,"speed_mps":0.90000004,"throttle_pct":50,"cavitating":false,"silent_running":false,"trim":"negative","pumps":"idle","battery_pct":100.0,"power_w":1280,"o2_pct":100.0,"co2_pct":0.5,"hull_pct":100.0,"systems":{"scrubber":"on","thrusters":"on"},"sonar":{"segments":5,"lit":3,"ready":{"tick":true,"sweep":true}}},"fathometer":{"now_s":2.05,"sample_period_s":0.1,"history_s":60.0,"depth_m":3040.3784,"v_z_mps":0.48016527,"range_top_m":2990.0,"range_bottom_m":3090.0,"crush_depth_m":3150.0,"blips":[{"surface":"ceiling","depth_m":3020.542,"ping_t_s":0.05,"heard_t_s":0.48240013123334696},{"surface":"floor","depth_m":3059.458,"ping_t_s":0.05,"heard_t_s":0.48240013123334696}],"ceiling_warning":false,"floor_warning":false},"impact":{"count":0},"sonar":{"refused_count":0},"passive":{"bearing_deg":73,"range_m":20.0},"heard":{"active":[{"id":1,"signature_id":"scrubber","band":"low","level_db":55,"snr_db":-18,"elevation":"level","onset_tick":2,"duration_ticks":122,"is_self":true},{"id":3,"signature_id":"thrusters","band":"low","level_db":73,"snr_db":10,"elevation":"level","onset_tick":2,"duration_ticks":122,"is_self":true}],"recent":[{"id":5,"signature_id":"ping.sweep","band":"mid","level_db":130,"snr_db":74,"elevation":"level","onset_tick":4,"duration_ticks":5,"is_self":true},{"id":4,"signature_id":"pump","band":"low","level_db":80,"snr_db":7,"elevation":"level","onset_tick":4,"duration_ticks":75,"is_self":true}]}}
→ {"id":8,"type":"note","text":"Wall to the north-east."}
← {"id":8,"type":"ok","tick":123}
→ {"id":9,"type":"teleport"}
← {"id":9,"type":"error","code":"bad_request","message":"bad message: unknown variant `teleport`, expected one of `hello`, `reset`, `observe`, `act`, `step`, `macro`, `note`, `save_replay`, `close`"}
→ {"id":10,"type":"save_replay","path":"out/run-42.pingrec"}
← {"id":10,"type":"ok","tick":123}
→ {"id":11,"type":"close"}
← {"id":11,"type":"closed"}
```

### Every request (`examples/requests.jsonl`)

Shown without ids; on the wire each may carry one.

```json
{"type":"hello","protocol_version":1,"client":"example-bot"}
{"type":"reset","seed":42}
{"type":"reset","seed":7,"backend":"gpu","channel":"oracle","tunables":{"wave":"(sound_speed_mps: 120.0, courant: 0.5)"}}
{"type":"observe"}
{"type":"act","pilot":{"throttle":0.5,"yaw":-0.25,"trim":"negative"}}
{"type":"act","pilot":{"throttle":0.5,"actions":[{"type":"ping","kind":"sweep","aim_deg":30.0}]}}
{"type":"act","pilot":{"scrubber":false,"thrusters":false,"actions":[{"type":"blow"}]}}
{"type":"act","ui":[{"type":"select","id":"start_dive"}]}
{"type":"act","ui":[{"type":"set_setting","key":"wave.sound_speed_mps","value":90.0},{"type":"back"},{"type":"advance"}]}
{"type":"step","ticks":60}
{"type":"macro","action":{"kind":"hold","pilot":{"throttle":1.0},"seconds":5.0}}
{"type":"macro","action":{"kind":"wait_until","until":{"event":"arrived_at_depth","depth_m":120.0,"tolerance_m":2.0},"max_seconds":30.0}}
{"type":"macro","action":{"kind":"wait_until","until":{"event":"heard_new_cue"},"max_seconds":10.0}}
{"type":"macro","action":{"kind":"ping_and_listen","ping":"sweep","seconds":4.0}}
{"type":"note","text":"Something big passed to the east. Going dark."}
{"type":"save_replay","path":"playtest_logs/run-42.pingrec"}
{"type":"close"}
{"type":"act","ui":[{"type":"select","id":"sandbox"},{"type":"sandbox","action":{"type":"pan","dx_m":32.0,"dy_m":-8.0}},{"type":"sandbox","action":{"type":"set_paused","paused":true}},{"type":"sandbox","action":{"type":"step","substeps":4}},{"type":"sandbox","action":{"type":"ping_at","kind":"sweep","x_m":300.5,"y_m":220.5}}]}
{"type":"act","pilot":{"throttle":0.3,"silent_running":true,"actions":[{"type":"retrim"}]},"ui":[{"type":"select","id":"dive"}]}
{"type":"reset","seed":9,"channel":"fair","obs":{"scope_png":true,"fathometer_trace":false,"recent_events_s":30.0},"salient":["impact","warning"]}
{"type":"macro","action":{"kind":"wait_until","until":{"event":"arrived_at_heading","heading_deg":90.0,"tolerance_deg":2.0},"max_seconds":20.0}}
{"type":"macro","action":{"kind":"wait_until","until":{"event":"ping_faded"},"max_seconds":10.0}}
{"type":"macro","action":{"kind":"wait_until","until":{"event":"impact"},"max_seconds":60.0}}
{"type":"act","pilot":{"throttle":0.0,"actions":[{"type":"call_air"}]}}
```

### Responses (`examples/responses.jsonl`)

```json
{"type":"hello","protocol_version":1,"build":"0.1.0","capabilities":["fair","oracle","cpu"]}
{"type":"observation","tick":0,"time_s":0.0,"channel":"fair","screen":"title"}
{"type":"observation","tick":60,"time_s":1.0,"channel":"fair","screen":"dive","events":[{"tick":31,"type":"screen_changed","screen":"dive"},{"tick":58,"type":"warning","id":"hull_stress","text":"HULL STRESS"}]}
{"type":"observation","tick":60,"time_s":1.0,"channel":"oracle","screen":"dive","oracle":{}}
{"type":"observation","tick":120,"time_s":2.0,"channel":"fair","screen":"sandbox","scope":{"size":4,"orientation":"north_up","up_deg":0.0,"metres_per_px":110.0,"saturation":1.0,"gamma":1.0,"green":"AAAAAAAoyAAA/1oAAAAAAA==","amber":"AAAAAAAAAAAAAAAAAAAAAA=="}}
{"type":"observation","tick":122,"time_s":2.033333333333333,"channel":"fair","screen":"sandbox","screenshot":{"tick":120,"width":2,"height":1,"png":"iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAAD0lEQVR42mNgYGAw/p8GAAMEAZkVUatGAAAAAElFTkSuQmCC"}}
{"type":"ok","tick":60}
{"type":"error","code":"not_ready","message":"step before reset"}
{"type":"error","code":"version_mismatch","message":"protocol version 2, this build speaks 1"}
{"type":"closed"}
{"type":"observation","tick":1834,"time_s":30.566666666666666,"channel":"fair","screen":"dive","events":[{"tick":1777,"type":"warning","id":"co2_warning","text":"CO2 HIGH","severity":"warning"},{"tick":1834,"type":"impact","speed_mps":2.9,"severity":"damaging","side":"bow"}],"macro_result":{"ticks":412,"stop":"salient","trigger":{"tick":1834,"type":"impact","speed_mps":2.9,"severity":"damaging","side":"bow"}},"hud":{"depth_m":3040.1,"depth_rating_m":3150.0,"heading_deg":0,"speed_mps":-0.4,"throttle_pct":100,"cavitating":true,"silent_running":false,"trim":"neutral","pumps":"idle","battery_pct":97.0,"power_w":2680,"o2_pct":99.0,"co2_pct":2.0,"hull_pct":85.0,"systems":{"scrubber":"off","thrusters":"on"},"warnings":[{"kind":"co2","severity":"warning"}],"impact":{"side":"bow","severity":"damaging"},"cargo":{"recorders_aboard":1,"recorders_total":3,"in_reach":true,"arm":"working","arm_pct":40,"at_buoy":false}},"fathometer":{"now_s":30.566666666666666,"sample_period_s":0.1,"history_s":60.0,"trace":[{"t_s":30.5,"depth_m":3040.1,"ceiling_m":3021.2,"floor_m":3059.4}],"depth_m":3040.1,"v_z_mps":0.0,"range_top_m":2990.0,"range_bottom_m":3090.0,"crush_depth_m":3150.0,"blips":[{"surface":"floor","depth_m":3059.4,"ping_t_s":29.0,"heard_t_s":29.43}],"ceiling_warning":false,"floor_warning":false},"impact":{"last":{"tick":1834,"speed_mps":2.9,"severity":"damaging","side":"bow"},"count":1}}
{"type":"observation","tick":1834,"time_s":30.566666666666666,"channel":"oracle","screen":"dive","oracle":{"vessel":{"x_m":110.0,"y_m":299.1,"z_m":3040.1,"vx_mps":0.0,"vy_mps":-0.4,"vz_mps":0.0,"heading_rad":0.0,"ballast":0.5,"neutral_trim":0.5},"sector":{"width_m":512.0,"height_m":512.0,"top_m":3000.0,"bottom_m":3195.0,"thermoclines_m":[3100.0],"density_at_sub":0.0,"ceiling_m":3020.0,"floor_m":3060.0}}}
{"type":"observation","tick":2405,"time_s":40.083333333333336,"channel":"fair","screen":"dive","events":[{"tick":2405,"type":"heard","cue_id":41,"signature_id":"impact","bearing_deg":95,"elevation":"below"}],"macro_result":{"ticks":212,"stop":"until_met","trigger":{"tick":2405,"type":"heard","cue_id":41,"signature_id":"impact","bearing_deg":95,"elevation":"below"}},"heard":{"active":[{"id":3,"signature_id":"thrusters","band":"low","level_db":60,"snr_db":-2,"elevation":"level","onset_tick":3,"duration_ticks":2403,"is_self":true},{"id":41,"signature_id":"impact","band":"low","level_db":77,"snr_db":12,"bearing_deg":95,"elevation":"below","onset_tick":2405,"duration_ticks":18,"is_self":false}],"recent":[{"id":39,"signature_id":"ping.tick","band":"high","level_db":110,"snr_db":60,"elevation":"level","onset_tick":2193,"duration_ticks":3,"is_self":true}]}}
{"type":"observation","tick":3120,"time_s":52.0,"channel":"oracle","screen":"dive","oracle":{"vessel":{"x_m":110.2,"y_m":256.4,"z_m":3040.3,"vx_mps":0.0,"vy_mps":0.1,"vz_mps":0.0,"heading_rad":0.0,"ballast":0.5,"neutral_trim":0.5,"yaw_rate_rps":0.0,"throttle":0.0,"cavitating":false,"trim":"neutral","pump_flow":0.0,"in_contact":false,"resources":{"battery_wh":1489.5,"battery_pct":99.3,"o2_pct":99.6,"co2_pct":0.45,"hull_pct":100.0,"power_w":610.0},"switches":{"scrubber":true,"thrusters":true},"powered":{"scrubber":true,"thrusters":true}},"sonar":{"charge":1.0,"cycle_factor":1.04},"creatures":[{"id":1,"kind":"latcher","x_m":110.9,"y_m":257.8,"z_m":3041.1,"vx_mps":0.0,"vy_mps":0.1,"vz_mps":0.0,"heading_rad":3.1,"state":"attached","state_s":14.5,"interest":1.0,"since_heard_s":0.0,"last_heard":{"x_m":108.5,"y_m":259.0,"z_m":3039.0,"sigma_m":2.0,"t_s":51.98},"track":{"x_m":109.7,"y_m":258.1,"z_m":3040.2,"sigma_m":1.4,"t_s":51.98},"attached":true,"home":{"x_m":110.0,"y_m":268.0,"z_m":3055.0}},{"id":2,"kind":"listener","x_m":201.3,"y_m":310.0,"z_m":3058.5,"vx_mps":-1.2,"vy_mps":-0.6,"vz_mps":0.0,"heading_rad":4.2,"state":"investigate","state_s":3.5,"target":{"x_m":118.0,"y_m":262.0,"z_m":3044.0},"interest":0.42,"since_heard_s":0.5,"last_heard":{"x_m":121.0,"y_m":263.5,"z_m":3046.0,"sigma_m":9.5,"t_s":51.5},"attached":false,"home":{"x_m":205.0,"y_m":312.5,"z_m":3058.5},"footprint":{"x_m":201.3,"y_m":310.0,"heading_rad":4.2,"semi_major_m":15.0,"semi_minor_m":6.0,"top_m":3055.5,"bottom_m":3061.5}}],"nav":{"nodes":[{"id":0,"name":"A","kind":"chamber","x_m":110.0,"y_m":256.0,"z_m":3040.0,"top_m":3020.0,"bottom_m":3060.0,"layer":0},{"id":1,"name":"A-B.a","kind":"passage","x_m":147.0,"y_m":282.0,"z_m":3045.0,"top_m":3039.0,"bottom_m":3051.0,"layer":0},{"id":2,"name":"A-B.mid","kind":"passage","x_m":205.0,"y_m":312.5,"z_m":3058.5,"top_m":3052.5,"bottom_m":3064.5,"layer":0}],"edges":[{"a":0,"b":1,"kind":"chamber","length_m":45.4,"thermocline_crossings":0},{"a":1,"b":2,"kind":"tunnel","length_m":66.9,"thermocline_crossings":0}]}}}
{"type":"observation","tick":5,"time_s":0.08333333333333333,"channel":"fair","screen":"briefing","ui":{"id":"briefing","title":"BRIEFING","body":["CONTRACT: TEST SECTOR","","RECOVER THE 3 RECORDERS.","EXTRACT AT THE BUOY.","","EVERY PING YOU SEND CAN BE HEARD."],"items":[{"id":"start_dive","label":"BEGIN DESCENT"},{"id":"back","label":"BACK"}],"settings":[{"key":"access.bearing_ring","label":"BEARING RING","value":false,"range":{"kind":"toggle"}}],"back":true},"events":[{"tick":1,"type":"screen_changed","screen":"title"},{"tick":4,"type":"screen_changed","screen":"briefing"}]}
{"type":"observation","tick":1210,"time_s":20.166666666666668,"channel":"fair","screen":"debrief","ui":{"id":"debrief","title":"DIVE LOST","body":["THE CO2 BUILT UP UNTIL THE PILOT BLACKED OUT.","","TIME       00:15","HULL       100 %","RECORDERS  0 / 3"],"items":[{"id":"title","label":"RETURN TO TITLE"},{"id":"new_dive","label":"NEW DIVE"}],"settings":[{"key":"access.bearing_ring","label":"BEARING RING","value":false,"range":{"kind":"toggle"}}],"back":true},"debrief":{"outcome":"lost","cause":"co2_blackout","duration_s":15,"hull_pct":100.0,"recorders_recovered":0,"recorders_total":3,"success":false},"events":[{"tick":962,"type":"dive_ended","cause":"co2_blackout"},{"tick":1203,"type":"screen_changed","screen":"debrief"}],"dive_end":{"tick":962,"cause":"co2_blackout"}}
{"type":"observation","tick":4180,"time_s":69.66666666666667,"channel":"fair","screen":"dive","events":[{"tick":4180,"type":"arm","outcome":"cancelled"}],"macro_result":{"ticks":60,"stop":"salient","trigger":{"tick":4180,"type":"arm","outcome":"cancelled"}}}
{"type":"observation","tick":130,"time_s":2.1666666666666665,"channel":"fair","screen":"briefing","briefing_map":{"start_room":0,"start_depth_m":3040,"start_heading_deg":45,"buoy":{"east_m":-10,"north_m":0,"depth_m":3030},"layers_m":[3100],"rooms":[{"id":0,"at":{"east_m":0,"north_m":0,"depth_m":3040},"radius_m":45,"top_m":3020,"bottom_m":3060},{"id":1,"at":{"east_m":180,"north_m":90,"depth_m":3070},"radius_m":55,"top_m":3040,"bottom_m":3095,"recorders":1}],"passages":[{"from":0,"to":1,"radius_m":10,"path":[{"east_m":30,"north_m":20,"depth_m":3045},{"east_m":180,"north_m":100,"depth_m":3070}]}]}}
{"type":"observation","tick":36000,"time_s":600.0,"channel":"fair","screen":"dive","hud":{"depth_m":3040.1,"depth_rating_m":3150.0,"heading_deg":0,"speed_mps":-0.4,"throttle_pct":100,"cavitating":true,"silent_running":false,"trim":"neutral","pumps":"idle","battery_pct":97.0,"power_w":2680,"o2_pct":41.0,"co2_pct":2.0,"hull_pct":85.0,"systems":{"scrubber":"off","thrusters":"on"},"warnings":[],"cargo":{"recorders_aboard":1,"recorders_total":3,"in_reach":false,"arm":"idle","arm_pct":0,"at_buoy":false,"air":"coming","air_callable":false,"air_in_reach":false,"air_eta_s":70}},"campaign":{"active":true,"sector":1,"sectors":3,"dives":2,"lost":0,"recorders":3,"complete":false,"bottle_used":true,"over":false}}
{"type":"observation","tick":36000,"time_s":600.0,"channel":"fair","screen":"dive","hud":{"depth_m":3040.1,"depth_rating_m":3150.0,"heading_deg":0,"speed_mps":-0.4,"throttle_pct":100,"cavitating":true,"silent_running":false,"trim":"neutral","pumps":"idle","battery_pct":97.0,"power_w":2680,"o2_pct":41.0,"co2_pct":2.0,"hull_pct":85.0,"systems":{"scrubber":"off","thrusters":"on"},"warnings":[],"cargo":{"recorders_aboard":1,"recorders_total":3,"in_reach":false,"arm":"idle","arm_pct":0,"at_buoy":false,"air":"spent","air_callable":false,"air_in_reach":false,"air_flow_s":42}},"campaign":{"active":true,"sector":1,"sectors":3,"dives":2,"lost":0,"recorders":3,"complete":false,"bottle_used":true,"over":false}}
```
<!-- END GENERATED EXAMPLES -->
