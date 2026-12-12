# Controls

Default keyboard and gamepad bindings (P2-08). Every control only produces
commands (`PilotCommand` / `UiCommand`, ADR 0008 R1), so an agent can do
everything listed here through the protocol; the "Command" column says how.
The bindings live in `crates/pinger/src/input.rs` (`bevy_enhanced_input`
0.27); a remapping screen comes later.

Gamepad names follow Bevy: South/East/West/North are the face buttons
(A/B/X/Y on an Xbox pad, ✕/○/□/△ on a PlayStation pad), the bumpers are
LB/RB (L1/R1).

## Title screen

| Action | Keyboard | Gamepad | Command |
|---|---|---|---|
| Start a dive | `Enter` | Start | `UiCommand::Select { id: "dive" }` (also `--dive`) |
| Wave/phosphor sandbox (developer scene) | `F5` | none | `UiCommand::Select { id: "sandbox" }` (also `--sandbox`) |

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
| Manipulator arm | `E` | South (A) | `PilotAction::Manipulator` |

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
