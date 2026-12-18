# Playtest telemetry (P6-05)

One event log for humans and agents: the `.pingrec` replay (ADR 0008 R7). Everything else is
**derived** from it afterwards, so a recording is the single source of truth.

**Local only.** PINGER has no upload or network telemetry. Recordings and summaries are files on
the machine that made them, and they go nowhere unless someone copies them.

## Recording

| Who | Recorded? | Where |
|---|---|---|
| A human (windowed game) | **No, unless you opt in** with `--record-dir DIR` | `DIR/<UTC time>-seed<N>-pid<P>-human.pingrec` |
| An agent session (`--agent`) | Yes (as since P2-19; `--no-record` turns it off) | `out/agent-sessions/` or `--record-dir DIR` |
| A headless run | Only with `--record FILE` | `FILE` |

```bash
cargo run --release -- --record-dir out/playtests            # a playtest session, recorded
cargo run --release -- --dive --sector generated:0 --record-dir out/playtests
```

A human session is one file covering every dive since start-up. It is rewritten after each dive
(when the debrief's report is taken) and once more when the game closes. A session that never
started a dive writes nothing. Do not hot-reload tunables during a recorded session: the recording
would diverge from that point on.

## Summary

```bash
cargo run --release -- --headless cpu --replay out/playtests/FILE.pingrec --summary out/FILE.json
```

This re-runs the recording headlessly and writes a versioned JSON (`"format": "pinger-telemetry"`,
`"version": 1`; types in `pinger_agent_protocol::telemetry`). The same recording always gives the
same bytes. stdout gets one line: `summary=… dives=N ticks=T lost_rooms=L/V replay=ok`. The exit
code is 1 if the replay diverged (the summary is still written).

**Checksums and the wave backend.** The windowed game and `--headless gpu` record on the GPU wave
backend. A summary made on `--headless cpu` therefore cannot compare their checksums, and it says
`replay.comparable: false`. The dives are still the same, because the rules never read the wave
field (Q30). Use `--headless gpu` to have them compared.

`recording` names the run (seed, build, backend, channel, ticks) and counts its think-aloud `notes`;
`recording.note_log` lists them, `{tick, text}` in tick order (P6-09: an LLM's notes through
`pinger-mcp`, for the P6-11 analysis).

Per dive (`dives[]`):

| Field | What |
|---|---|
| `start_tick`, `end_tick`, `outcome`, `death_cause`, `debrief` | When it ran; `lost` / `extracted` / `abandoned` / `quit` / `unfinished`; the cause; the debrief's numbers |
| `sector`, `chambers` | The test sector, or the generated one (campaign, index, seed, content hash, `procgen.ron`), and its chamber shapes |
| `samples` | The true track every `sample_every_s` (0.5 s): tick, `[x, y]`, depth, chamber (depth over time) |
| `pings`, `dry_clicks`, `impacts` | Pings by kind and position (and the chamber they were fired in), refused pings, hull hits |
| `recorders`, `extracted_tick` | Where each recorder lay and when it was recovered; when the sub docked |
| `visits`, `chamber_time`, `passage_ticks` | Chamber visits (enter/exit tick), time per chamber, time in passages |
| `creatures` | Per creature: every state it entered (tick, position, and while it investigates or hunts its `quarry`, `sub` or `prey`, P6-12; a switch of quarry is a new entry), ticks per state, closest approach to the sub |
| `progress`, `lost_rooms` | Progress events and the lost-rooms verdict (below) |
| `thermoclines_m` | The sector's thermocline depths (P6-10) |
| `cues` | Every world sound the hydrophone heard (never the sub's own), once at its onset: tick, `signature_id`, level, SNR, bearing; what the pilot could hear (P6-10) |
| `resources` | The consumables' extremes and end levels: lowest battery, O2 and hull, highest CO2 (P6-10) |

The summary holds world truth (the true track and creature states). It is oracle data for
analysis, and it never reaches an observation: only `--summary` runs collect it.

## Lost rooms

The plan's acceptance metric: is a player "lost in more than 20 % of rooms"? A visited chamber is
**lost** when:

* the sub re-entered it 3 times in a row without **progress** since the entry before, or
* the sub spent more than 3 times the median time per visited chamber in it.

Progress means entering a new chamber, recovering a recorder, or docking. A dive is flagged
(`lost_rooms.over_share`) when more than 20 % of its visited chambers are lost. A visit ends only
4 m outside the chamber's shape, so hovering at a mouth does not count as several re-entries.
The thresholds are in `assets/tuning/telemetry.ron`. That file holds analysis settings, not a game
tunable: changing it changes no recording. The summary also keeps `visits` and `progress`, so
`pinger_agent_protocol::telemetry::lost_rooms` can recompute the verdict with other thresholds.
For the definitions, see open questions Q171 and Q172.

## Heatmaps

```bash
cargo trenchgen --heatmap out/FILE.json [--out DIR]   # default DIR: out/FILE_heatmap/
```

For each dive, this rebuilds the sector from the summary. A generated sector is checked against its
recorded content hash. Then it writes these images:

* `diveNN_overview.png`: a plan of the sector with the dwell heat (time per 8 m square, yellow to
  red), the chambers (red rings for lost ones), the true track coloured by depth (cyan shallow to
  violet deep), the pings (Tick white, Sweep yellow, Pulse orange ring), the impacts (red), the
  recorders (filled when recovered), the start (green) and the end (red if lost).
* `diveNN_slice_SS.png`: each slice the track passes through. The track at that depth is drawn
  bright, and the rest of the track dim.

## Automated playtests (P6-10)

`pinger-playtest` (crate `pinger_playtest`, engine-free) plays a matrix of bot runs against the game
binary, summarises each run's replay as above, and writes a Markdown report with the GDD section 12
proxies per agent and tunable variant, with 95 % confidence intervals.

```bash
cargo build --release -p pinger --bin pinger -p pinger_playtest
target/release/pinger-playtest --agents cautious,reckless,waypoint_pilot --seeds 1..=50 \
    --tunables speed=60,90,120 --jobs 8 --out playtest_logs/2026-12-13
target/release/pinger-playtest --report-only --out playtest_logs/2026-12-13   # re-render
target/release/pinger-playtest --from-recordings out/playtests --out playtest_logs/humans
```

* **Matrix:** `--agents` (the bots listed below),
  `--seeds` (`1..=50`, `1..51`, `7`, or a comma list), and the tunable variants. Each run gets the
  shipped files with the chosen values replaced (comments and every other field kept) as session
  tunables overrides, so its `.pingrec` records them and replays them; the game validates them when
  the session starts.
  * `--tunables KEY=V1,V2` (repeatable; the variants are the product of the axes). `KEY` is a field
    path in `assets/tuning/<stem>.ron`: `stem.field`, nested structs and `Some((..))` options
    walked by name (`fauna.listener.hearing.threshold_db`, `fauna.listener.brain.hunt_speed_mps`,
    `clatter.charges`), or an alias: `speed` is `wave.sound_speed_mps` (ADR 0004), `courant` is
    `wave.courant`. One `{a,b}` group in the key sets several fields to the same value. A value is
    RON text, or `*K` to scale the shipped number (an integer field is rounded).
  * `--variant NAME=KEY=V;KEY=V;...` (repeatable): a named variant setting several fields together;
    a bare `NAME` is the shipped tunables. The `--tunables` axes multiply each named variant.

  ```bash
  # The Listener's three speeds scaled together, its hearing threshold, the decoy rack:
  pinger-playtest --agents cautious,reckless,waypoint_pilot,completionist --seeds 1..=20 \
      --tunables 'fauna.listener.brain.{patrol,investigate,hunt}_speed_mps=*0.7,*1.0' \
      --tunables fauna.listener.hearing.threshold_db=60,65 --tunables clatter.charges=3,5
  # Named variants:
  pinger-playtest --variant normal \
      --variant 'easy=fauna.listener.brain.hunt_speed_mps=*0.7;fauna.listener.hearing.threshold_db=65;clatter.charges=5'
  ```
* **Agents:** `cautious`, `reckless`, `waypoint_pilot`, `quiet` (silent at the crawl, never listens: Q241),
  `stealthy` (at speed, dark while it hears the Listener, leaves on its warning call: the intended play,
  Q243), `navigator` (no briefing: Moss's calls, the scope and the fathometer, as a player must since
  Q259, with the `stealthy` reactions: Q260), `navigator_sparing` (the same, pinging for fixes only)
  and the oracle `completionist`. The navigators need no chart in any sector: Moss leads them to the
  contract, and their goal is extraction with every recorder.
* **Sector:** `--sector test` (default) or `generated` (sector 0 of campaign SEED, with the game's
  usual retries). In the test sector the fair bots fly the ring route briefing; with `--contract`
  they fly the contract there (the ring with a stop at each recorder, ending at the buoy). In a
  generated sector they fly a chart of the contract made from the layout
  (`pinger_procgen::chart`, open question Q180): their goal is extraction with every recorder.
* **Per run:** `replays/<id>.pingrec`, `summaries/<id>.json`, and `runs/<id>.json` (what the bot did
  and the metrics; deterministic, no wall-clock time). Runs whose record exists are kept, so an
  interrupted matrix resumes (`--fresh` plays everything again). `timing.tsv` has the wall-clock
  times, `report.md` the report.
* **Human recordings:** `--from-recordings DIR` summarises every `.pingrec` in `DIR` (P6-06 sessions
  recorded with `--record-dir`) into records of agent `human`, one per dive, with the same metrics; the
  variant is the recorded sound speed.
* **The fair bots** play with the creatures on and no harness hull limit (the game decides death);
  a run stops after 30 game minutes or 3 minutes without progress. The goal is the route flown
  alive (fair bots) or every recorder recovered and extracted (completionist).

The metrics follow the human protocol (`protocol.md`, section 5.5), so bots and people compare:

| Proxy | Definition |
|---|---|
| % of rooms lost (C1) | `lost_rooms` above |
| first threat cue → systems-off (C2) | The first cue `latcher.scrape` or `listener.presence`; systems-off is the first tick from then on whose command has the thrusters idle (off or throttle 0) and the scrubber off. **C2 met**: within 5 s no ping and a quieting change (thrusters off, throttle to 0, scrubber off, silent running on), within 15 s systems-off; already quiet: stays quiet with no ping for 10 s. Partly: some quieting within 15 s. Misses: none (Q181) |
| thermocline-drop success rate (C3) | A drop is a downward thermocline crossing with a flood or negative trim in the 30 s before it, made while a Listener investigates or hunts the sub, not prey (or within 30 s of a `listener.presence` cue). It shook the Listener when, within 60 s, the Listener gave up or turned to prey, with no attack, and the dive went on (Q182) |
| the Listener's quarry (P6-12) | Listener time investigating or hunting, the share of it on prey, hunts on prey (pooled), prey caught (`feed` entries), and the dive length (the survival time of the dives that died) |
| completion, causes of death, ping use, resource margins | the summary's `outcome`, `death_cause`, `pings`, `dry_clicks`, `resources` |

Intervals: Wilson for rates, a percentile bootstrap (2000 resamples, seeded per measure, so the
report is reproducible) for means and medians (Q183). The report lists the 5 worst replays per agent
with the `scripts/replay-video.sh` command that renders each.
