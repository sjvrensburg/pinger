# P6-09 acceptance: Claude Code plays a dive through `pinger-mcp` (2026-12-15)

Two headless Claude Code sessions (`claude -p`, only the `pinger` MCP tools allowed), main `f52c6e1`, shipped
tunables, test sector, fair channel. The prompt is the one in `docs/agent/mcp.md`; run 2 added "do not abandon the
dive". Both went from the title screen to the debrief, wrote think-aloud notes, and their replays re-run without
divergence (`pinger --headless cpu --replay FILE`: `replay=ok`). The replays are in `out/mcp-sessions/` (not in git).

| run | model | tool calls | game time | recorders | end |
|---|---|---|---|---|---|
| 1 | Sonnet 5.5 | 56 | 142 s | 0/3 | abandoned by the player from the pause menu, hull 94 % |
| 2 | Opus 5.5 | 187 | 409 s | 1/3 | dive lost: four Listener strikes in 35 s |

**Verdict on the acceptance.** The server, the guide and the replay path work end to end: an LLM that knows only
the player guide starts a dive, navigates, leaves chamber A, homes on a beacon, recovers a recorder and reaches the
debrief. Neither run fulfilled the contract. The windowed playback of these replays is still for a human to look at.

## What the players could not read (for P6-11 triage)

Scope and navigation
- **The way out of A is below the starting depth** and the scope shows only the current depth. Both runs took the
  chamber for sealed; run 2 lost three minutes before sinking to 3054 m by chance. Run 1 never found it.
- **Ping front against echo.** Run 1 used only the text grid and read the expanding front (a closed ring at 40 m,
  1.3 s after a Pulse) as walls. Run 2 used the image and chased an amber blob (the echo arriving now) for a
  minute, and took the passive sweep's rotating line for a tunnel.
- **The glow is gone before a `ping_and_listen` of 3–4 s returns.** Both had to learn to look within about 2 s.
- **Passive dots warn too late**: three "damaging" wall hits at 1–1.8 m/s in run 1.
- **Nothing says where the recorders or the buoy are** until a beacon is audible. "RECORDER IN REACH" was the cue
  that worked.
- **Depth holding overshoots**: neutral trim plus re-trim drifts 2–3 m and raises floor/ceiling warnings.

The Listener (run 2, from the replay's telemetry)
- It finished feeding on a swarm 17 m from the sub, heard the idling thrusters at that range, and struck 2 s later
  while the sub sat still. The player had heard "a loud unfamiliar sound" and a "low breathing throb" but had
  nothing to act on.
- **Once it is that close there was no way out.** After each strike its interest is reset (Q225), but the fleeing
  sub's thrusters re-triggered it 0.4 s later: strikes at 0, 12, 33 and 35 s, hull 100 → 67 → 34 → 1 → 0 %.
  Two clatter charges and going fully dark did not draw it off. Same finding as Q234 from the bots.

Tools
- `step` does not stop on events (a strike arrived unseen inside an 8 s step); `hold` and `wait_until` are cut
  short by every decoy click; `grid` works on `observe` but not on `step`; the manipulator says nothing when
  nothing is in reach.
