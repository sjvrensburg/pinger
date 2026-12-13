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

Per dive (`dives[]`):

| Field | What |
|---|---|
| `start_tick`, `end_tick`, `outcome`, `death_cause`, `debrief` | When it ran; `lost` / `extracted` / `abandoned` / `quit` / `unfinished`; the cause; the debrief's numbers |
| `sector`, `chambers` | The test sector, or the generated one (campaign, index, seed, content hash, `procgen.ron`), and its chamber shapes |
| `samples` | The true track every `sample_every_s` (0.5 s): tick, `[x, y]`, depth, chamber (depth over time) |
| `pings`, `dry_clicks`, `impacts` | Pings by kind and position (and the chamber they were fired in), refused pings, hull hits |
| `recorders`, `extracted_tick` | Where each recorder lay and when it was recovered; when the sub docked |
| `visits`, `chamber_time`, `passage_ticks` | Chamber visits (enter/exit tick), time per chamber, time in passages |
| `creatures` | Per creature: every state it entered (tick, position), ticks per state, closest approach to the sub |
| `progress`, `lost_rooms` | Progress events and the lost-rooms verdict (below) |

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
