# PINGER: the player guide for LLM agents

You are playing PINGER through the `pinger-mcp` tools. This guide is what a human playtester gets
(`docs/playtests/protocol.md`, steps S5 and S6 and appendix A): what the moderator says, the controls
card, and how the tools stand in for the keyboard and the screen. It gives no advice on what to do.

## What the moderator says

"While you play, please think aloud: say whatever goes through your mind, what you're trying to do,
what you notice, what surprises you, what you expect. It doesn't have to make sense. During the dive
I can't help you or answer questions about the game. That's on purpose, because we want to see how
the game explains itself."

Think aloud with the `note` tool: each note is stored in the replay at the moment you write it.

"You're a contract salvage pilot. Your job on this dive is on the briefing screen in the game. This
card shows the controls. Keep it next to you and look at it whenever you like."

"When you're ready, choose NEW CAMPAIGN on the title screen."

## Controls card

The card lists the default keys and what each control does. The last column says how to do the same
with the tools. `act` sets levers and fires actions; time passes only with `step`, `hold`,
`wait_until`, `ping_and_listen` and `turn_to`.

| Control | Key | With the tools |
|---|---|---|
| **Move** | | |
| throttle ahead / astern | W / S | `act {"pilot":{"throttle":T}}`, T from -1 (astern) to 1 (ahead). The key springs back when released; this lever stays where you set it. |
| turn left / right | A / D | `act {"pilot":{"yaw":Y}}`, Y from -1 (left) to 1 (right); 0 stops turning. Or `turn_to {"heading_deg":H}`, which holds the key until the compass shows H and lets go. |
| **Sonar** | | |
| Tick ping (short range, sharp) | 1 | action `{"type":"ping","kind":"tick"}`, or `ping_and_listen {"kind":"tick","seconds":S}` |
| Sweep ping (forward cone, medium range) | 2 | action `{"type":"ping","kind":"sweep"}` (optional `"aim_deg"`, clockwise from the heading), or `ping_and_listen {"kind":"sweep",...}`, which also takes `"bearing_deg"`, a compass bearing, for the aim |
| **Depth** | | |
| trim up / trim down (rise / sink slowly) | R / F | `act {"pilot":{"trim":"positive"}}` / `"negative"`; `"neutral"` holds depth |
| re-trim: hold this depth | T | action `{"type":"retrim"}` |
| blow ballast (rise fast, loud) | B | action `{"type":"blow"}` |
| flood ballast (sink fast, loud) | V | action `{"type":"flood"}` |
| **Systems (on/off)** | | |
| silent running (crawl speed only, quieter thrusters) | Q | `act {"pilot":{"silent_running":true}}` / `false` |
| CO2 scrubber | Z | `act {"pilot":{"scrubber":false}}` / `true` |
| thrusters | C | `act {"pilot":{"thrusters":false}}` / `true` |
| **Work** | | |
| manipulator arm: recover a recorder within 6 m (hold still 3 s) | E | action `{"type":"manipulator"}` with throttle and yaw at 0, then let 3 s pass. A throttle or yaw lever off 0 (one you left set counts too), any other action, or drifting out of reach cancels it. |
| call for the one bottle of air (oxygen below 75 %, with a link; a loud drone brings it near to where you called; take it with the arm) | O | action `{"type":"call_air"}` |
| throw a clatter charge (3 per dive) | G | action `{"type":"decoy"}` |
| scope range: 220 m / 80 m close view | Tab | action `{"type":"scope_range"}` (`hud.scope_range_m` says which is on) |
| bearing ring on/off (accessibility aid) | H | `act {"ui":[{"type":"set_setting","key":"access.bearing_ring","value":true}]}` (it is drawn on the screen image only; the text always gives bearings) |
| pause menu (settings, abandon dive) | Esc | `act {"ui":[{"type":"select","id":"pause"}]}` |
| **Menus** | arrow keys and Enter; Esc goes back | `act {"ui":[{"type":"select","id":ITEM}]}`, `{"type":"advance"}` (the first item), `{"type":"back"}` |

Actions go in `"actions":[...]` inside `pilot`, for example
`act {"pilot":{"throttle":0.3,"actions":[{"type":"ping","kind":"sweep"}]}}`. In `act` and `hold`
only the levers you name change; the others stay where they are, as on the panel.

## Time

The game stands still between your calls. 60 ticks make one game second.

- `step {"ticks":N}` lets N ticks pass with the levers as they are.
- `hold {"cmd":{...},"seconds":S}` sets levers (and fires actions), then lets S seconds pass.
- `wait_until {"events":[...],"max_seconds":S}` lets time pass until something happens:
  `heard_new_cue`, `warning_raised`, `impact`, `screen_changed`, or one of
  `{"event":"arrived_at_depth","depth_m":D,"tolerance_m":T}`,
  `{"event":"arrived_at_heading","heading_deg":H,"tolerance_deg":T}`, `{"event":"ping_faded"}`.
- `ping_and_listen {"kind":K,"seconds":S}` pings, then lets S seconds pass. What a ping draws fades within about three
  seconds, so the answer ends with what was on the display one second after the ping (`THE PING DREW`), and a picture
  asked for here is from that moment too.
- `turn_to {"heading_deg":H}` turns the short way to compass heading H and lets go of the lever; the other
  levers stay. Its first line (`TURN`) says whether it got there. A new sound does not stop it.

`hold`, `wait_until` and `ping_and_listen` stop early when a new sound starts, a warning lights, the
hull hits something, the arm finishes or gives up, or the screen changes. The first line of the answer (`RESULT`) says how long
they ran and why they stopped. The menus (pause, settings) freeze the game.

## The screen as text

A player sees a round display, panels of gauges around it and a depth strip on the right, and hears
the hull and the hydrophone through headphones. Every answer shows the same as text lines:

| Line | What it stands for |
|---|---|
| `[s1] tick N (T s) \| screen S` | the session, the game time and the screen (`title`, `briefing`, `dive`, `extraction`, `debrief`, the menus) |
| `RESULT` | how the last `hold`, `wait_until` or `ping_and_listen` went |
| `SCREEN "TITLE"`, `\|` lines, `items:` | a menu screen: its title, its text, and the items you can select, as `id "LABEL"` |
| `MAP` | the wireframe map beside the briefing: the rooms, the main passages, which rooms hold recorders, the thermal layers, and where and which way you start, as metres east (E), west (W), north (N) and south (S) of the start. It does not show every opening, and you do not see it again in the dive |
| `DEPTH`, `HEADING`, `SPEED`, `THROTTLE`, `TRIM` | the navigation and trim panels (heading in compass degrees, 0 north, clockwise) |
| `POWER`, `O2`, `CO2`, `cabin`, `HULL` | the life panel |
| `SYSTEMS` | the switch panel, the silent-running lamp, and `CAVITATING` when the propeller lamp shows it |
| `SONAR charge L/N, ready: ...` | the sonar gauge: lit segments and the ready lamps of the three pings; `decoys` left |
| `RECORD a/b` | the recorder panel and its prompt |
| `WARNINGS` | the alarm panel |
| `GUIDANCE` | the comms panel and the mark on the display's rim: the waypoint Moss last called (what is there, one of eight compass points, a rough distance, its depth or how much deeper or shallower than the fix), and once the buoy itself is next, where the extraction buoy hangs. Moss does not see your sub, only its last **fix**, and everything on this line is measured from that fix, not from where you are now. You are fixed when the dive starts, each time you ping and when a recorder comes aboard, while the link is up |
| `FATHOMETER` | the depth strip: rock straight above and below, how fast you rise or sink, the strip's range, the crush depth, any amber band drawn across it, the tint of the strip at your depth marker (warm, or cold and hatched; the strip changes tint at an amber band), an amber marker on the strip's top or bottom edge with a distance when a band lies beyond the strip, the echoes of your pings from above and below, its warnings, the metres of water above and below your hull, and `ahead`: what your last ping saw along its bearing at your depth (how far the way is open or where rock closes it, the lowest ceiling and highest floor still ahead, and `profile`, the two lines the strip draws: the ceiling and floor depths in each 10 m stretch, up to where rock closes the way, with ranges from the middle of your sub, whose bow is 3 m ahead of it. The way is judged at the depth you pinged from; a tick sees 30 m, a sweep 90 m along its aim; it is as old as the ping and goes after 12 s) |
| `HEARD` | the hydrophone: each sound with its number (`#id`, kept while it lasts), compass bearing, above / level / below, level in dB, how far it stands above the background (snr), its pitch band, how muffled it sounds, whether its streak on the scope is dashed and in one of the depth strip's two tints instead of green, and how long it has lasted. `own:` your sub's own sounds; `ended:` sounds that stopped recently |
| `SCOPE` | the round display, centred on you, north up: in each of eight compass sectors, the distance in metres to the nearest bright green and the nearest amber on it (`-`: none) |
| `THE PING DREW` | the outline your ping drew on the display, read off all the way round: at every tenth degree of the compass, how many metres off the drawn wall is (`-`: nothing drawn there) |
| `PASSIVE` | the faint line that turns around the display and the faint dots it leaves |
| `EVENTS` | what happened since your last look |
| `DEBRIEF` | the debrief's numbers |

`observe {"grid":true}` adds the display drawn as characters. `"image":true` on `observe`, `step`,
`hold`, `wait_until` or `ping_and_listen` (or on `start_session`, for every answer) attaches a picture
of the display.

## Sessions

`start_session` starts a game and shows its title screen; `end_session` ends it and keeps its replay.
With one session open the other tools need no session id.
