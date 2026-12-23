# P6-09 acceptance: Claude Code plays a dive through `pinger-mcp` (2026-12-15)

Two headless Claude Code sessions (`claude -p`, only the `pinger` MCP tools allowed), main `4c03cbe`, shipped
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

## Run 3 (2026-12-16): after the colour-coded fathometer (Q237) and the quieter silent running (Q234)

Opus 5.5, same prompt as run 2, seed 0, branch `p6/thermocline-readability`. 159 tool calls, 443 s of game time,
1/3 recorders, dive lost to the Listener (three strikes in 16 s). The replay re-runs cleanly.

| | run 2 | run 3 |
|---|---|---|
| noticed the thermocline before reaching it | no (never mentioned) | yes, in its first note: "an amber LAYER 60 m marker on the bottom edge ... maybe a thermocline 60 m below?" |
| read amber on the scope | chased "an amber blob" | guessed "amber means crossed a layer / something at another depth", but could not confirm it |
| used the layer | no | no: it died at 3088 m, 12 m above it, without crossing |
| time to find the exit of A | about 3 min | about 3.5 min |

What it says about the new cues:
- **The edge marker is seen and half understood.** The player connected `LAYER 60 m` with a thermocline at once,
  but in the debrief still asked "is it a hazard, a goal, or just a temperature change?". The cue says where the
  layer is, not that sound does not cross it. Nothing in the game says that yet (Moss's job, P6-03).
- **Amber is overloaded on the scope.** Ghost contours of other depths were already amber; a sound from across a
  layer is now amber and dashed too. The player merged the two into "amber = another depth", which is close but
  not the lesson. A different mark for cross-layer sounds (not just dashes) would separate them.
- **The tint was never tested**: the sub stayed in the warm layer for the whole dive.

What killed it, from the replay's telemetry (the same pattern as run 2, same place):
- The Listener hunted a prey swarm up to the top of the chimney, **above the layer** (3097 m), and finished
  feeding 30 m from the sub, which was holding at 3088 m to work the arm on the first recorder.
- It heard the re-trim pump (87 dB at 30 m), struck, then heard the heater and scrubber at 5 m and struck again.
  The clatter charge landed 8 m from the sub; the Listener investigated it and hit the sub on the way.
- So the first recorder sits where the prey lead the Listener, on the sub's side of the layer. The correction to
  diagnosis §13: the Listener's *patrol* stays below the layer, but its prey hunts take it above.

## Run 4 (2026-12-16): after the territorial Listener (Q238), the tinted cross-layer mark and the briefing line (Q239)

Opus 5.5, same prompt as runs 2 and 3, seed 0, branch `p6/listener-territorial` at 5825223. 276 tool calls, 945 s
of game time (twice run 3), 1/3 recorders, dive lost to the Listener. The replay re-runs cleanly (`replay=ok`).
Cost 7.13 USD.

| | run 3 | run 4 |
|---|---|---|
| understood what the layer does | no ("a hazard, a goal, or just a temperature change?") | **yes**, from the briefing line, and reasoned with it: "82 dB even through 15 dB of muffling, so it's under the thermal layer and big"; "the creature has come up through the shaft onto my side of the layer" |
| crossed the layer | no | yes, three times, on purpose (down the chimney to look for recorders, back up to shake a sound, down again) |
| first recorder | lost the dive working it | **recovered it with the Listener 20 m away**, by going dark ("stop, silent running, listen") and crawling off |
| the dashed, tinted mark for cross-layer sounds | (amber then) merged with ghost contours | not mentioned once; only 4 of its observations carried one. Ghost-contour amber still puzzles it ("the same ring of rock showed up amber and green at once") |
| how it died | 3 strikes in 16 s | 3 hits in 20 s, but for two new reasons (below) |

What killed it, from the replay's telemetry:
- At 714 s, below the layer, **the Latcher attached** (its first appearance in an LLM dive). Its 111 dB scrape
  rode on the hull for the last 230 s. The player worked out "something is stuck to my starboard hull" from the
  bearing turning with the sub, and that silent running was pointless, but "the game doesn't say what it is or how
  to get rid of it". It never tried to shake it off.
- The Listener, done feeding 91 m away, heard the scrape and hunted it: strike 1 at 925.5 s (hull 96 → 63 %).
- **A bug in the warning** (fixed in the next commit): 8 s later the wary Listener went for a prey click 6 m from
  the sub, and its body hit the hull on the way (63 → 30 %). The brain was wary, the body was not: the body hits
  whenever the brain is engaged, whatever it is chasing. Now a wary Listener's body deals no hit.
- At 945 s, fleeing, the player sent a Tick. **The ping ended the warning** (`ping_ends_warning`) with the Listener
  15 m away: strike, hull breached. By the rules; but the player had no way to know there was a warning, or that
  the ping forfeited it. Its debrief: "the strikes came without warning".

Findings:
- **The briefing line taught the layer** where the tint and marker alone had not. One sentence was enough.
- **The warning is invisible.** Nothing tells the player that the Listener has backed off, for how long, or what
  ends it. The intended lesson ("it wants me gone; leave or go quiet") cannot be learned from one silent grace
  period. It needs a cue: a sound of the Listener's own, or Moss.
- **The Latcher needs a way off that the player can find.** Its scrape makes every quiet tactic useless and it is
  what brought the Listener. (Brushing the hull on rock was the player's own idea; it did not try it.)
- Smaller: recorders do not show on the scope (found by ear only, as designed, but it reads as a gap); re-trim
  overshoots by 3–5 m beside the crush depth; the second recorder lies 1 m above the crush depth (Q235).
