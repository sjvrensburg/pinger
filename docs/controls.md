# Controls

Default keyboard and mouse bindings (P2-08; gamepad support was removed in Q330) and the touch controls (Q332). Every control only produces
commands (`PilotCommand` / `UiCommand`, ADR 0008 R1), so an agent can do
everything listed here through the protocol; the "Command" column says how.
The bindings live in `crates/pinger/src/input.rs` (`bevy_enhanced_input`
0.27). The dive's keyboard keys can be rebound on the CONTROLS menu (P6-04,
below).

## Menu screens (title, briefing, extraction, debrief, and the menus)

Every menu screen is a list of items with stable ids (P6-01; the screen
model is `Observation.ui`). The keys move a highlight over the items and
select the highlighted one; agents select by id.

| Action | Keyboard | Command |
|---|---|---|
| Highlight the previous / next item | `↑` / `↓` (or `W` / `S`) | none (the highlight is presentation) |
| Select the highlighted item | `Enter` (or `Space`) | `UiCommand::Select { id }` of that item |
| Settings and controls menus: change the highlighted setting | `←` / `→` (or `A` / `D`); `Enter` flips a toggle | `UiCommand::SetSetting { key, value }` |
| Back | `Esc` (or `Backspace`) | `UiCommand::Back` |
| Select an item with the mouse or a finger (Q332) | click or tap its row | as `Enter` |
| Step a number with the mouse or a finger | the row's left half: down; its right half: up | `UiCommand::SetSetting { key, value }` |
| Full screen on or off (Q338, any screen) | `F11` | `UiCommand::SetSetting { key: "video.fullscreen" }`, flipped |
| Wave/phosphor sandbox (developer scene, title only, not in the menu) | `F5` | `UiCommand::Select { id: "sandbox" }` (also `--sandbox`) |

`UiCommand::Advance` selects a screen's first item. The items:

| Screen | Items (first = `Advance`) | `Back` |
|---|---|---|
| Title | `continue_campaign` (with a campaign in progress), `new_campaign`, `settings`, `credits`, `exit_to_desktop` (closes the game) | nothing |
| Briefing | `start_dive` (begin the descent), `back`; LEFT/RIGHT (held) turn the map of the sector (Q324) | the title |
| Dive | none; once the dive ends, a few seconds of death sequence, then the debrief | nothing |
| Extraction | `continue` (skip to the debrief; it also moves on by itself) | nothing |
| Debrief | `title`, `new_dive` (a fresh briefing; there are no saves) | the title |
| Paused (`Esc` in a dive) | `resume`, `settings`, `abandon_dive` (to the debrief), `quit_to_title`; LEFT/RIGHT (held) turn the briefing's map, which shows here too (Q357) | resume |
| Settings | `back`, `controls`, `credits`, `reset_settings` (every setting to its default); then the settings | back |
| Controls | `back`, `reset_controls` (every key to its default); then the dive's key bindings | back |
| Credits | `back` (the credits and third-party notices, `assets/text/credits.ron`) | back |

## Pause and the menus (P6-04)

`Esc` in a dive opens the pause menu (`UiCommand::Select {
id: "pause" }`). While the pause, settings, controls or credits menu is open
**the game is frozen**: no tick runs, so nothing moves, nothing is heard
coming and no timer runs (open question Q150). Sounds already playing go on.
The menus' own commands take no time and are not recorded; what they change
is recorded on the first tick after they close (settings, and `abandon_dive`
/ `quit_to_title`), so a replay of a dive with pauses is the dive without
them. The dive cannot be paused once it has ended.

The pause screen shows the briefing's map (Q357), as it was drawn before the descent: it does not say where the sub is,
which recorders are aboard or where the clefts are. It is put away when the dive goes on.

### Settings

Every setting is `UiCommand::SetSetting { key, value }`, on any screen;
on the menus they apply at once. The windowed game saves them in
`settings.ron` in the platform config directory (Linux
`~/.config/pinger/`, macOS `~/Library/Application Support/pinger/`, Windows
`%APPDATA%\pinger\`); `--settings FILE` uses another file. Headless runs and
agents always start from the defaults.

### Campaign

NEW CAMPAIGN on the title starts a run of 3 generated sectors. A sector is
cleared by extracting with all its recorders; until then every dive is the
same sector again. CONTINUE CAMPAIGN goes on where you stopped. The windowed
game keeps the progress between sessions in `campaign.ron` in the platform
data directory (Linux `~/.local/share/pinger/`, macOS
`~/Library/Application Support/pinger/`, Windows `%APPDATA%\pinger\`);
`--campaign-save FILE` uses another file. A dive in progress is never saved.
The campaign is the whole game (Q339). For development there are dives outside it, in the test sector unless
`--sector` says otherwise: `--dive`, or `UiCommand::Select` `new_dive` (with the briefing) or `dive` (without).
`--demo` (what the browser page starts, Q338) has only the first sector, which can be dived again after a loss.

| Key | Values | Default | What |
|---|---|---|---|
| `access.bearing_ring` | on / off | off | the accessibility bearing ring (also `H` in a dive) |
| `audio.master`, `audio.hull`, `audio.hydrophone`, `audio.music` | −60 … +6 dB, steps of 3 | 0 dB | bus volumes (−60 = mute); the music plays on the title and the briefing only |
| `video.fullscreen` | on / off | off | the game fills the screen (also `F11`, anywhere; not in a browser, whose page has its own) |
| `video.crt_effects` | 0 … 1 | 1 | the CRT's curvature, scanlines, vignette, glow and noise, down from the shipped look |
| `video.flicker` | 0 … 1 | 1 | the CRT's brightness flicker (at most 3 %), down to none |
| `video.static` | 0 … 1 | 1 | the static of thermocline crossings and of the death sequence |

**Photosensitivity:** the video settings only ever reduce effects; no
setting can make the screen flicker or flash more than the shipped look.

### Rebinding keys

On CONTROLS, select an action and press its new key (`Esc` cancels): it
becomes the action's first key, its other keys stay. A key that is already
bound to another action is refused (the reason shows on the menu): rebind
that action first. `Esc` is reserved for the pause menu. Agents set a
binding with `SetSetting { key: "bind.<action>", value: "KeyI ArrowUp" }`:
one or more key names (Bevy `KeyCode` names: `KeyA`…`KeyZ`, `Digit0`…`Digit9`,
`ArrowUp`, `Space`, `Enter`, `Tab`, `ShiftLeft`, `F1`…`F12`, `Numpad0`…,
punctuation such as `Comma`, `Period`, `Slash`). Actions: `throttle_ahead`,
`throttle_astern`, `yaw_port`, `yaw_starboard`, `ping_tick`, `ping_sweep`,
`trim_up`, `trim_down`, `retrim`, `blow`, `flood`,
`silent_running`, `scrubber`, `thrusters`, `manipulator`, `decoy`,
`scope_range`, `bearing_ring`, `focus_cycle`, `focus_sonar`, `focus_btr`,
`focus_fathometer`, `focus_comms`, `focus_systems`, `focus_console`. Bindings never change what a command does: agents fly with
`PilotCommand`s whatever the keys are.

## Dive

| Action | Keyboard | Command |
|---|---|---|
| Throttle ahead / astern | `W` / `S` (or `↑` / `↓`) | `throttle` lever |
| Turn to starboard / port | `D` / `A` (or `→` / `←`) | `yaw` lever (positive = clockwise) |
| Tick ping | `1` | `PilotAction::Ping { kind: tick }` |
| Sweep ping (forward cone) | `2` | `PilotAction::Ping { kind: sweep }` (`aim_deg` only from agents for now) |
| Trim up (toward positive: rise) | `R` | `trim` lever, one notch |
| Trim down (toward negative: sink) | `F` | `trim` lever, one notch |
| Hold this depth (trim to neutral, re-trim here) | `T` | `trim` lever to neutral + `PilotAction::Retrim` |
| Blow ballast (rise fast, loud) | `B` | `PilotAction::Blow` |
| Flood ballast (sink fast, loud) | `V` | `PilotAction::Flood` |
| Silent running on/off | `Q` | `silent_running` lever |
| CO2 scrubber on/off | `Z` | `scrubber` lever |
| Thrusters on/off | `C` | `thrusters` lever |
| Manipulator arm (recover a recorder) | `E` | `PilotAction::Manipulator` (within 6 m of a recorder; hold still 3 s) |
| Call for air: the one bottle, by drone (Q326) | `O` | `PilotAction::CallAir` (once per campaign, oxygen below 75 %, with a link) |
| Throw a clatter charge (decoy) | `G` | `PilotAction::Decoy` (3 per dive; thrown along the heading, it sinks, lands and clicks for ~10 s) |
| Scope range: long / close | `Tab` | `PilotAction::ScopeRange` |
| Bearing ring on/off (accessibility) | `H` | `UiCommand::SetSetting { key: "access.bearing_ring", value: true / false }` (off by default) |
| Next console view (console, sonar, BTR, fathometer, comms, life support) | `3` | `PilotAction::Focus { view }` (Q270) |
| Sonar / BTR / fathometer / comms / life support large (again: the console) | `4` / `5` / `6` / `7` / `8` | `PilotAction::Focus { view }` |
| The whole console | `0` | `PilotAction::Focus { view: console }` |
| Focus an instrument (console); switch to a tile, or back from the title plate or the CONSOLE tile (focus view) | left click | `PilotAction::Focus { view }` |
| Back to the console (in a focus view); pause menu (on the console) | `Esc` (not rebindable) | `PilotAction::Focus { view: console }`; `UiCommand::Select { id: "pause" }` |

The keys above are the defaults; the CONTROLS menu rebinds them.

### Touch (Q332)

A stick and buttons for fingers. They come with the first touch and go with the next key press; `--touch`
starts with them, and the browser version does that on a phone or tablet. They send the commands of the keys
above, so nothing about them is recorded or hashed. Several fingers work at once. While they are shown the
mouse is one more finger, so `cargo dev -- --touch` tries them on a desktop.

| Control | Key it stands for |
|---|---|
| Stick: point where to go | `W` `A` `D`: the sub turns there and drives, faster the further it is pushed |
| PING, SWEEP | `1`, `2` |
| RISE, HOLD, SINK | `R`, `T`, `F` |
| RANGE, QUIET, ARM | `Tab`, `Q`, `E` |
| AIR, DECOY, FLOOD, BLOW, SCRUB, THRUST, RING | `O`, `G`, `V`, `B`, `Z`, `C`, `H` |
| MENU | `Esc` |
| An instrument: tap for large, tap again to go back | `4` … `8`, `0` |
| Briefing, pause screen: draw a finger across the map | `←` / `→` |

**The stick points on the scope** (the lead, 2026-12-24): up is north, whichever way the sub heads. It was a lever
for ahead, astern and turning, and felt backwards whenever the bow pointed south. The sub takes the short way round
and drives once the bow is within 70° of the way to go. A small push only turns, which aims a sweep; the rim is
full speed, loud. There is no going astern by touch: every passage is wide enough to turn in.

The screen's size picks one of three arrangements (`touch::layout`):

* **Tablet**, at least 940 × 640 and wider than high: the desktop's whole console, every control under it.
* **Phone on its side**: controls left and right of the instruments.
* **Phone upright**, also a tablet held upright: controls under the instruments.

A phone shows the scope, Moss's words, the depth strip and the gauges while flying, and one instrument large
with the scope beside it after a tap or the view buttons. Its rarer controls are on a second page behind MORE.
The page turns back by itself when the arm is asked for. Prompts name the button: `RECORDER IN REACH - TAP ARM`.
Keys can still be rebound on CONTROLS only with a keyboard; with touch the page explains the buttons instead.

Notes:

* **Throttle and yaw are spring-loaded** for humans: the lever follows the key
  and returns to 0 when released. Agents hold any lever value for as
  long as they like.
* **Trim** has three notches: positive, neutral, negative. Moving the lever
  re-calibrates "neutral" at the current depth; the `Retrim` action does that without
  moving it (open question Q15). The `T` key sends both: the lever back to neutral and `Retrim`, so it
  holds the depth you are at whatever the lever was (2026-12-19). **Neutral is "stop here"** (Q293): with the
  lever at neutral the trim computer brakes any vertical motion with the pumps, so from a full climb or descent
  the sub stops in about 2 m and 3 s and stays there (it used to coast 5 m and creep on). The braking is pump
  work and is heard like any other; at rest the pumps are quiet. Blow and flood shift the calibration with
  them and switch the brake off, so a flooded sub keeps sinking quietly until you re-trim.
* **Silent running** caps the throttle at a crawl (`crawl_fraction` in
  `assets/tuning/motion.ron`), so the propeller never cavitates.
* Toggles act on press; holding a button does not repeat it. A held ping key
  fires one ping.
* **The manipulator arm** (P6-02, Q123) works on the nearest recorder within
  6 m for 3 s. When one comes into reach the cabin sounds two rising notes,
  Moss says so ("You're on it. Use the arm."), and the
  prompt lights up on the annunciator and under the sub on the scope with
  the arm's key: `RECORDER IN REACH - PRESS E` (Q290). Keep off the throttle and
  the turn keys and press nothing else meanwhile, or it cancels; trim and the
  switches are fine. Find recorders by their beacon clicks (bearing on the
  ring and the sweep smear). **Dock** by holding still within 8 m of the
  extraction buoy (its slower, louder ping) for 5 s. **There is no buoy
  until the last recorder is aboard** (Q326): the way out is in the *Tern*'s
  log, split across the recorders. Then Moss drops it, it begins to ping,
  and his waypoints lead there. Follow the one mark on the scope's rim: a square
  for each waypoint, and for the buoy itself a ring, labelled `BUOY NE 170 M / 45 DOWN`,
  which shows which way the buoy hangs from your last fix (Q358).
* **The bottle of air** (Q326): one for the whole campaign. Once the oxygen
  is below 75 % the prompt reads `CALL FOR AIR - PRESS O`; from anywhere with a
  link, that sends a drone from where the dive started. It is slow and
  loud, and you are not the only one who hears it. The prompt counts it
  down (`AIR COMING 70 S`); it stops near where you called, and Moss's waypoints
  lead to it. Take the bottle with the arm, like a recorder: about ten more
  minutes. It fills the cabin over a minute (`AIR FILLING  42 S`, Q355).
  Tunables in `assets/tuning/recorders.ron` (`drone`).
* **One life** (Q326): a lost sub ends the campaign, and a new one has other
  maps. So does giving up from the pause menu.
* **Bearing ring** (P5-06): an accessibility aid that shows where heard
  contacts are as faint arcs just inside the scope's rim, one per 30° sector,
  brighter for louder sounds, fading over 3 s. It shows only what the
  hydrophone hears (never the sub's own sounds, nothing masked by its noise),
  so it gives no more than listening does. Tunables in
  `assets/tuning/bearing_ring.ron`. Saved with the other settings.
* **The scope's range and marks** (Q256): the scope has two ranges, 220 m
  to the rim (rings every 50 m) and a close view of 80 m (rings every
  20 m), flipped with the range switch; every dive starts on the close view (`crt.ron` `start_close`, Q288).
  `RNG 220 M` at the scope's top-left corner says which is on, and each
  ring carries its range beside the north line. Round the rim there is a
  tick every 10° and a number every 30° (true bearings: north is up). The
  sub is drawn at the centre to scale, its hull's outline with a line ahead
  of the bow; on the close view it is big enough to judge a gap by. The
  switch is only an instrument: it makes no sound and does not stop the
  arm. Tunables in `assets/tuning/crt.ron`.
* **Something alive on the scope** (Q253, Q303): a ping outlines a creature
  in the sub's slice in **yellow** (the contact colour), never in the walls'
  colour: the Listener as a long eel, a Latcher as a small ring, a shoal as
  a cloud of specks. The Listener goes on swimming while the ping rings on
  its skin (about 2.5 s, Q334): the glints slide along it where it is square
  to the ping, and it leaves a dim trail. The others stay drawn where the
  ping met them. Without a ping nothing shows.
  A Listener just above or below the slice (to 40 m) is an outline of amber
  dashes, like the rock above and below. Tunables in
  `assets/tuning/listener_body.ron` (`silhouette`, `glints`, `ghost_min_m`),
  `phosphor.ron` (`body_echo_gain`, `body_trail`) and `crt.ron`
  (`contact_gain`).
* **The fathometer's readouts and look-ahead** (Q257): the depth strip on
  the right reads left to right as past, now, ahead. Left, the trace of
  the last minute (rock above and below, hatched). In the middle, the
  caret at the sub's depth; beside it two numbers, the metres of water
  above and below the hull, each amber while its warning is on. The scale
  carries a depth label every 10 m. A bright bar across the caret column,
  dashed on to the right edge and marked `WAYPT`, is the depth of Moss's
  next waypoint (a chevron on the top or bottom edge when it is off the
  scale; gone while the link is down). Right, the look-ahead: every own
  ping also draws the ceiling and floor ahead, along the bow (a sweep:
  along its aim) at the sub's depth, filling in outward as the returns
  come back. A tick sees 30 m, a sweep 90 m; the area is
  90 m wide. `AHEAD 045` is the bearing it looked along, a bright
  vertical line with `WALL 24 M` is rock closing the way at that depth.
  The picture slides left as the sub advances, dims with age and goes
  after 12 s; the next ping replaces it. It is a slice along one bearing
  at one depth, as old as the ping. Tunables in
  `assets/tuning/fathometer.ron`.
* **Moss's directions** (Q255, Q259): the surface calls the dive one waypoint
  at a time. Moss knows the chart but not where the sub is, only where it
  was last **fixed**: at the start of the dive, at each of your own pings
  and when a recorder comes aboard. The call ("NEXT WAYPOINT. NORTH-EAST, ABOUT
  220 METRES. DEPTH 3070.") is in the left margin above the trim readout:
  one of eight compass points and a rough distance, both from that fix,
  and the charted depth of the waypoint. To a recorder he calls the height
  instead (Q291): "THE RECORDER IS NEXT. NORTH, ABOUT 15 METRES. ABOUT 20
  METRES BELOW YOU.", and over it "RECORDER RIGHT UNDER YOU, ABOUT 20
  METRES DOWN." (to the nearest 5 m, from the fix: ping again when you
  have moved). Under it, `FIX 12 S OLD`. The
  call does not follow the sub: fly silent and it stays as it was, going
  stale; ping and Moss works it again from where you are. The hollow
  square on the scope's rim marks the called compass point, with `NE 220 M`
  under it; it shows which way, not where, and dims once the fix is more
  than 30 s old. The waypoints lead to the nearest recorder still on the floor (or
  to the bottle of air while it waits), then to the buoy. Crossing a thermocline drops the link for a couple of
  seconds: the row reads `-- NO LINK --`, the square is gone and a ping is
  not heard. Tunables in `assets/tuning/guidance.ron`, the lines in
  `assets/text/comms.ron`.
* **Passive sonar** (Q254): the bearing-time record beside the scope, right
  of it between the life-support and systems readouts. Every sound the
  hydrophone hears from outside the sub writes a trace at its bearing
  (south, west, north in the middle, east, south); time runs down, now at
  the top, a minute ago at the bottom, a line every 10 s. The colour is the
  sound's strength over the noise (SNR): dim green when it is barely heard,
  then bright green, amber, and red for the strongest. The triangle above it is the sub's own heading. It gives a
  bearing and never a range: a steady trace that climbs towards red is closing, a
  trace that drifts across is passing or circling, and your own noise hides
  quiet sounds from it as it does from your ears. Tunables in
  `assets/tuning/waterfall.ron`.
* **System knocks** (Q286): a hard hull impact (1.5 m/s or more into the
  wall) knocks out one system for a while, depending on where the hull
  hit: the sonar in the bow (no pings fire), the thrusters in the stern
  (no movement or turn), the scrubber amidships (CO₂ rises). A second
  knock on the same system extends it. The knocked-out time scales with
  the crash speed: about 15 s just past the threshold, up to 45 s for the
  worst hits. The annunciator shows `SONAR FAULT`, `THRUSTER FAULT` or
  `SCRUBBER FAULT` with the seconds left. Tunables in `assets/tuning/resources.ron`
  (`knock_min_mps`, `knock_base_s`, `knock_per_mps_s`, `knock_max_s`).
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
  to red deep), pings (`o` Tick, `-` Sweep along its aim), hull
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
* the Listener's true footprint: a crimson-pink ellipse, labelled with its depth
  offset from the active slice (`-27 m` is 27 m above, `+` below).

It reads the true world state. It is a debug view for developers: agents
never see it, and it is not in the game without the `dev` feature.
