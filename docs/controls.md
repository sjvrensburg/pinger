# Controls

Default keyboard and gamepad bindings (P2-08). Every control only produces
commands (`PilotCommand` / `UiCommand`, ADR 0008 R1), so an agent can do
everything listed here through the protocol; the "Command" column says how.
The bindings live in `crates/pinger/src/input.rs` (`bevy_enhanced_input`
0.27); a remapping screen comes later.

Gamepad names follow Bevy: South/East/West/North are the face buttons
(A/B/X/Y on an Xbox pad, ✕/○/□/△ on a PlayStation pad), the bumpers are
LB/RB (L1/R1).

## Menu screens (title, briefing, extraction, debrief)

Every menu screen is a list of items with stable ids (P6-01; the screen
model is `Observation.ui`). The keys move a highlight over the items and
select the highlighted one; agents select by id.

| Action | Keyboard | Gamepad | Command |
|---|---|---|---|
| Highlight the previous / next item | `↑` / `↓` (or `W` / `S`) | D-pad up / down | none (the highlight is presentation) |
| Select the highlighted item | `Enter` (or `Space`) | Start, South (A) | `UiCommand::Select { id }` of that item |
| Back | `Esc` (or `Backspace`) | East (B) | `UiCommand::Back` |
| Wave/phosphor sandbox (developer scene, title only) | `F5` | none | `UiCommand::Select { id: "sandbox" }` (also `--sandbox`) |

`UiCommand::Advance` selects a screen's first item. The items:

| Screen | Items (first = `Advance`) | `Back` |
|---|---|---|
| Title | `new_dive` (the briefing), `dive` (quick dive: straight into the dive, no briefing; also `--dive`), `sandbox` | nothing |
| Briefing | `start_dive` (begin the descent), `back` | the title |
| Dive | none; once the dive ends, a few seconds of death sequence, then the debrief | nothing |
| Extraction | `continue` (skip to the debrief; it also moves on by itself) | nothing |
| Debrief | `title`, `new_dive` (a fresh briefing; there are no saves) | the title |

## Dive

| Action | Keyboard | Gamepad | Command |
|---|---|---|---|
| Throttle ahead / astern | `W` / `S` (or `↑` / `↓`) | left stick up / down | `throttle` lever |
| Turn to starboard / port | `D` / `A` (or `→` / `←`) | left stick right / left | `yaw` lever (positive = clockwise) |
| Tick ping | `1` | West (X) | `PilotAction::Ping { kind: tick }` |
| Sweep ping (forward cone) | `2` | North (Y) | `PilotAction::Ping { kind: sweep }` (`aim_deg` only from agents for now) |
| Pulse ping | `3` | East (B) | `PilotAction::Ping { kind: pulse }` |
| Trim up (toward positive: rise) | `R` | D-pad up | `trim` lever, one notch |
| Trim down (toward negative: sink) | `F` | D-pad down | `trim` lever, one notch |
| Re-trim at this depth | `T` | right stick click | `PilotAction::Retrim` |
| Blow ballast (rise fast, loud) | `B` | left bumper | `PilotAction::Blow` |
| Flood ballast (sink fast, loud) | `V` | right bumper | `PilotAction::Flood` |
| Silent running on/off | `Q` | left stick click | `silent_running` lever |
| CO2 scrubber on/off | `Z` | D-pad left | `scrubber` lever |
| Heater on/off | `X` | D-pad right | `heater` lever |
| Thrusters on/off | `C` | Select | `thrusters` lever |
| Manipulator arm (recover a recorder) | `E` | South (A) | `PilotAction::Manipulator` (within 6 m of a recorder; hold still 3 s) |
| Throw a clatter charge (decoy) | `G` | right trigger | `PilotAction::Decoy` (3 per dive; thrown along the heading, it sinks, lands and clicks for ~10 s) |
| Bearing ring on/off (accessibility) | `H` | none | `UiCommand::SetSetting { key: "access.bearing_ring", value: true / false }` (off by default) |

Notes:

* **Throttle and yaw are spring-loaded** for humans: the lever follows the key
  or stick and returns to 0 when released. Agents hold any lever value for as
  long as they like.
* **Trim** has three notches: positive, neutral, negative. Moving the lever
  re-calibrates "neutral" at the current depth; `Retrim` does that without
  moving it (open question Q15). Blow and flood shift the calibration with
  them, so a flooded sub keeps sinking quietly until you re-trim.
* **Silent running** caps the throttle at a crawl (`crawl_fraction` in
  `assets/tuning/motion.ron`), so the propeller never cavitates.
* Toggles act on press; holding a button does not repeat it. A held ping key
  fires one ping.
* **The manipulator arm** (P6-02, Q123) works on the nearest recorder within
  6 m (`RECORDER IN REACH` on the HUD) for 3 s. Keep off the throttle and
  the turn keys and press nothing else meanwhile, or it cancels; trim and the
  switches are fine. Find recorders by their beacon clicks (bearing on the
  ring and the sweep smear). **Dock** by holding still within 8 m of the
  extraction buoy (its slower, louder ping) for 5 s with at least one
  recorder aboard.
* **Bearing ring** (P5-06): an accessibility aid that shows where heard
  contacts are as faint arcs just inside the scope's rim, one per 30° sector,
  brighter for louder sounds, fading over 3 s. It shows only what the
  hydrophone hears (never the sub's own sounds, nothing masked by its noise),
  so it gives no more than listening does. Tunables in
  `assets/tuning/bearing_ring.ron`. The setting is not saved between runs yet.
* **Rumble** (P5-07): a gamepad rumbles on hull impacts (a ram low and
  heavy, a scrape light and high), on a ballast blow, and with a slow low
  pulse while the Listener's presence is heard, stronger and quicker the
  louder it is heard (its heard level, never its true distance). Settings:
  `haptics.enabled` (on by default) and `haptics.intensity` (0–1, default
  1), through `UiCommand::SetSetting`; no key binding yet (the P6-04 settings
  screen). Tunables in `assets/tuning/haptics.ron`. Only in the windowed
  game, and only with a pad connected.
* **Thermocline crossings** (P5-04): passing through a thermocline dulls the
  hydrophone for about half a second and puts a short burst of static on the
  scope. The setting `video.static` (0–1, default 1, `UiCommand::SetSetting`)
  scales the static down to nothing (photosensitivity). The static is speckle,
  never flicker. Tunables in `assets/tuning/thermocline_fx.ron`.

## Replay viewer

`pinger --replay FILE` (P2-19) plays a `.pingrec` in a window. These keys
control **playback only**: none of them is a command, nothing is recorded,
and the game sees only the replayed commands.

| Action | Key |
|---|---|
| Pause / resume | `Space` |
| Step one tick (pauses) | `.` |
| Faster / slower (0.25x, 0.5x, 1x, 2x, 4x, 8x, 16x, max) | `+` (`=`) / `-` |
| Real time (1x) | `1` |
| As fast as possible (max) | `0` |
| Jump forward 10 s / 60 s | `→` / `Shift`+`→` |
| Jump back 10 s / 60 s | `←` / `Shift`+`←` |
| Restart from the beginning | `R` (or `Home`) |
| Spectator map: overview → follow the sub → off | `M` |
| Show / hide the key line | `H` |
| Quit | `Esc` |

Notes:

* **Jumping forward** runs the simulation at full speed to the target (a
  `SEEKING` readout shows the progress). **Jumping back and restarting** start
  the viewer again in a new window at the target tick and fast-forward there:
  re-running from tick 0 is the only deterministic way back.
* Command-line equivalents: `--start-s S`, `--speed X`, `--map off|overview|follow`,
  `--paused`.
* The spectator map shows the **true** track (coloured by depth: cyan shallow
  to red deep), pings (`o` Tick, `-` Sweep along its aim, `@` Pulse), hull
  impacts (`x`), refused pings (grey `o`) and the sub (white arrow); a gauge on
  its right edge shows the sub's depth and the thermocline (amber). It is
  for humans watching a finished run: agents never see it.

## Developer keys (`cargo dev`, windowed)

Dev builds only (`--features dev`, P0-06). Like the replay viewer's keys,
none of these is a command: nothing is recorded and the game never sees them
(the F4 tuning panel edits tunables, which a recording carries in its header).

| Action | Key |
|---|---|
| World inspector | `F1` |
| Frame rate, frame time, wave GPU timings | `F2` |
| Cycle the debug overlays: none → `ai` → none | `F3` |
| Playtest tuning panel (sound speed, Courant number, materials, save to RON) | `F4` |

The **`ai` overlay** (P3-08) draws, over the scope and lined up with it:

* each creature: an orange diamond and `SPECIES state interest`
  (`LATCHER hunt 0.62`), its depth offset from the active slice under it, and
  a thin line to where it is heading;
* its last heard origin estimate: a yellow cross with a circle of radius σ,
  and how long ago it heard it;
* one dashed ring per species round the sub (Latcher cyan, Listener magenta):
  how far that species would hear the sub's loudest running source now, in
  **open water** (spreading and absorption only; rock and thermoclines are
  ignored, so the real range is never larger), cut to the species' hearing
  range. Both use the same ears by default, so the rings often coincide;
* the Listener's true footprint: a red ellipse, labelled with its depth
  offset from the active slice (`-27 m` is 27 m above, `+` below).

It reads the true world state. It is a debug view for developers: agents
never see it, and it is not in the game without the `dev` feature.
