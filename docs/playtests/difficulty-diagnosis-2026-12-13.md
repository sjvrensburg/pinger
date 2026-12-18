# Difficulty diagnosis: why the Listener kills every bot (2026-12-13)

Branch `p6/difficulty-diagnosis`. This answers "why does the default world's Listener kill every bot" and
which tunables actually matter, with measured evidence. It changes **no shipped tunables and no gameplay
code**: it adds one opt-in telemetry field (`listener_triggers`) that attributes every Listener state change
to its cause, and records this write-up. The lead and the user decide the defaults; the recommended set and
the provisional numbers live in open questions Q220–Q229.

## TL;DR

The Listener hears the sub across the **entire test sector**. Its ears (`fauna.ron`) have a 60 dB threshold
and no range limit, and the sub's **pings** (150/170/190 dB in `noise.ron`) and **hull impacts**
(120 + 10·v dB) are loud enough to be heard at 380 m / 1.2 km / 2.3 km and ~420–970 m respectively — the
sector is only ~400 m across. One faint ping already earns enough interest (0.25) to cross the investigate
threshold (0.2), so the Listener investigates the sub from anywhere; a second sound (or a few seconds of
close hum) pushes it over the hunt threshold (0.6), it closes in, its 30 × 12 m footprint overlaps the hull
(50 % damage, only while engaged), and then it **re-hunts within one tick** because its interest never resets
and it hears its own 160 dB strike thud. Two strikes breach the hull.

Measured (210 runs, 3 agents × 7 variants × 10 seeds): the tunable levers **delay** death — lowering the ping
levels or the interest thresholds, muting the hum (`deaf90`), or softening the strike all roughly **double the
cautious bot's survival** (238 → ~450 s) — but **no variant made any bot meet its goal** (0 % goal met in all
210 runs). The binding constraint is the **post-contact re-hunt loop**, which is two code-level bugs (own
strike thud, interest never reset), not a tuning matter.

## 1. The pipeline (from the code)

One creature hears through the acoustic ledger (`pinger_acoustics::ledger`), perceives each audible sound as
a noisy-origin `Heard`, and feeds the `CreatureBrain` FSM (`pinger_fauna`):

```text
RL = SL − TL,  TL = 20·log10(r) + α(band)·r + thermocline + occlusion + cone
audible when RL > max(threshold, noise(band) + snr_min)
interest += clamp(0.25 + 0.005·(SNR − 6), 0, 0.45)      per sound (×duration for continuous)
state: investigate at interest ≥ 0.2, hunt at ≥ 0.6; decay 0.02/s
patrol → investigate (Noticed) → hunt (Alarmed) → attack (contact) → lose_interest (released/silence) → patrol
```

The **Listener** (`fauna.ron` `listener`, `listener_body.ron`):

* hearing: threshold 60 dB, SNR 6 dB, ambient low/mid/high 60/56/62 → **required 66 / 62 / 68 dB**, no
  `max_range_m`, no `kinds` filter (it ignores only the recorder and buoy beacons).
* interest: investigate 0.2, hunt 0.6, decay 0.02/s, `max_gain_per_heard` 0.45.
* contact: its 30 × 12 m footprint overlapping the hull, **only while investigating or hunting**
  (`listener_body.rs` `listener_contact`), costs **50 %** hull, cooldown 5 s. One strike is one hit; the
  brain's `strike` action is just a notification.
* after a strike: Attack holds `attack_hold_s` = 3 s → `released` → LoseInterest (lingers 6 s), and
  LoseInterest **ignores contact but re-engages on any counted sound**.

## 2. What the numbers say (open-water reach)

Spherical spreading and band absorption, at the Listener's required levels (66/62/68 dB), computed by
bisection:

| Emission | Source dB | Band | Heard to |
|---|---|---|---|
| scrubber | 95 | Low | ~26 m |
| heater | 90 | High | ~11 m |
| thrusters idle | 100 | Low | ~44 m |
| thrusters full | 125 | Low | ~337 m |
| cavitation (full) | 145 | High | ~332 m |
| pump | 120 | Low | ~247 m |
| blow | 115 | High | ~94 m |
| flood | 115 | Mid | ~188 m |
| manipulator arm whine | 105 | Mid | ~92 m |
| **impact, crawl scrape (~0.86 m/s)** | ~129 | Low | **~421 m** |
| **impact, 3 m/s ram** | 150 | Low | **~970 m** |
| creak | 110–130 | Low | ~114–443 m |
| **ping Tick** | 150 | High | **~380 m** |
| **ping Sweep** | 170 | Mid | **~1.17 km** (in cone ±45°) |
| **ping Pulse** | 190 | Low | **~2.27 km** |

The test sector is ~400 m across, so **every ping and every impact from any bot reaches the Listener no
matter where they are**. Each earns 0.25–0.45 interest at once (a sweep at 100 m is SNR ~64 dB → 0.45, the
cap; a tick at 100 m is ~0.39). The `pings.ron` `source_level_db` (70/85/100, "game-side source level for the
hearing ledger") is **not** what the ledger uses: `noise.rs` feeds `noise.ron`'s 150/170/190 dB. The wave
field (what lights the player's scope) reads `pings.ron`, so the two are fully decoupled — the scope can stay
as it is while the creature-hearing level is lowered.

## 3. Why the existing sweeps did not help

* **Quieter thrusters (90 dB, +15/throttle): identical death times.** The thrusters are only a short- and
  mid-range tell (44 m idle, 337 m full); the long-range summons are pings and impacts, and at close range
  the scrubber (26 m), heater (11 m) and arm whine (92 m) still confirm the sub. Quieting thrusters alone
  cannot hide the sub.
* **`deaf90` (threshold 90 dB): death delayed (cautious 238 → 449 s, completionist 394 → 506 s) but still
  lethal.** 90 dB mutes the continuous hum (scrubber/heater/thrusters) but pings (150–190 dB) and impacts
  (120–150 dB) still clear it, so the Listener still investigates and eventually hunts on the impulses.
* **5 decoys: no change.** The Listener ignores the beacons but hears the sub's own pings/impacts/hum, which
  out-loud the decoys and keep refreshing its fused track (Q34).
* **Listener speeds ×0.7: not the lever.** The problem is not how fast it closes, but that it is summoned
  from anywhere and, once it touches the hull, is nearly guaranteed to strike twice.

## 4. The two likely bugs (code, not tunables — flagged, not changed here)

1. **The Listener hears its own strike thud.** `listener_contact` emits the contact's impact thud
   (`noise.impact_level_db(4 m/s)` = 160 dB Low) at the hull point, but does not add it to the creature's
   `own_sounds`, so the Listener perceives it (≤ 20 m away, +0.45 interest) and re-engages itself right
   after recoiling. This is the "lose_interest → hunt within one tick" loop.
2. **Interest is never reset on a state change.** Interest survives into Attack and LoseInterest, and
   LoseInterest re-engages on any counted sound (≥ 0.2). So after a strike the Listener's interest is still
   ≥ 0.6 and the 5 s cooldown is the only pause before it hunts again.

Both are one-line-scale fixes but touch the brain/body code, so they are left to the lead (Q224, Q225); this
branch only records them. The measurement (§8) shows they — not the tunables — are what actually matter.

## 5. The `listener_triggers` instrumentation

A new optional field on the per-dive summary, `dives[].listener_triggers` (pure types in
`pinger_agent_protocol::telemetry::ListenerTrigger`, collected read-only in `crates/pinger/src/telemetry/`,
never touching the sim or `StateHash`). One entry per Listener state change:

```json
{"tick": 6000, "from_state": "patrol", "to_state": "investigate", "cause": "heard",
 "emission_kind": "ping.sweep", "level_db": 88.0, "snr_db": 26.0, "interest": 0.35, "distance_m": 120.0}
```

`cause` is `heard` (a counted sound crossed investigate/hunt), `contact` (footprint touched the hull),
`released` (the strike's attack hold elapsed), `silence` (no counted sound for the state's limit) or
`settled` (the linger ended). For `heard`, the emission kind (the same `signature_id` strings as the
hydrophone cues), received level and SNR, and the true Listener→sub distance are recorded.

## 6. Attribution (measured: normal + deaf90, 10 seeds each, 20 dives per bot)

### What first summons the Listener (the first `heard` of each dive)

| Bot | First trigger | dives |
|---|---|---|
| cautious | `ping.sweep` | 20 / 20 |
| waypoint_pilot | `ping.sweep` (10), `ping.pulse` (10) | 20 / 20 |
| completionist (oracle, no pings) | `latcher.scrape` (19), `impact` (1) | 20 / 20 |

The fair bots are summoned by their **pings**, heard at 44–149 m (median). The oracle `completionist` never
pings, so it is summoned by the **Latcher's scrape** — the Latcher attached to the sub's hull, rasping at
115 dB Mid (heard ~190 m) — which draws the Listener to the sub's position for free. The Latcher is
therefore a liability against the Listener, not an ally.

### Trigger kinds with typical received level / SNR / distance (per bot)

| Bot | emission | n | median level dB | median SNR dB | median dist m |
|---|---|---|---|---|---|
| cautious | `ping.sweep` | 28 | 131 | 75 | 44 |
| cautious | `impact` | 11 | 74 | 14 | 36 |
| cautious | `thrusters` | 10 | 66 | 6 | 35 |
| cautious | `hull_creak` | 8 | 92 | 32 | 6 |
| cautious | `ping.tick` | 2 | 108 | 46 | 50 |
| waypoint_pilot | `ping.sweep` | 20 | 80 | 24 | 149 |
| waypoint_pilot | `ping.tick` | 20 | 127 | 65 | 34 |
| waypoint_pilot | `ping.pulse` | 10 | 109 | 49 | 67 |
| waypoint_pilot | `scrubber` | 3 | 88 | 28 | 2 |
| waypoint_pilot | `thrusters` | 3 | 88 | 28 | 4 |
| waypoint_pilot | `heater` | 4 | 76 | 14 | 5 |
| completionist | `latcher.scrape` | 46 | 91 | 35 | 16 |
| completionist | `thrusters` | 7 | 82 | 22 | 7 |
| completionist | `impact` | 2 | 144 | 84 | 21 |

Contact (`hunt → attack`) happens at a median distance of **~9 m (cautious), ~5 m (waypoint), ~4 m
(completionist)** — the footprint already overlapping the hull. Cause counts over the 60 dives: `heard` 174,
`contact` 116, `released` 58, `settled` 16, `silence` 4. `deaf90` cuts `heard` (99 → 75) but not `contact`
(59 → 57): the Listener is summoned just as often, it only waits longer to hear each confirmation.

### One full cautious dive (seed 1, normal)

```
5628 patrol→investigate  heard  ping.sweep  lvl 73  snr 17  dist 201 m   interest 0.30   ← the summon
10701 investigate→hunt    heard  impact      lvl 73  snr 13  dist 36 m    interest 0.69
10953 hunt→attack         contact                                      dist 18 m    interest 0.60
11134 attack→lose_int     released (3 s hold)                           dist 6 m     interest 0.94
11536 lose_int→patrol     settled (6 s linger)                          dist 5 m     interest 0.81   ← still engaged
13666 patrol→investigate  heard  ping.sweep  lvl 131 snr 75  dist 43 m   interest 0.55
13998 investigate→hunt    heard  thrusters   lvl 66  snr 6   dist 35 m   interest 0.60
14299 hunt→attack         contact                                      dist 16 m    interest 0.81   ← hull 0
```

Note how interest never falls below 0.2 after the first summon (0.30 → 0.94 → 0.81 → 0.55 → 0.60 → 0.81):
the Listener is effectively latched for the rest of the dive.

## 7. Levers (candidates and rationale)

1. **Ping levels as heard by creatures** (`noise.ping_tick/sweep/pulse.level_db`). Free: the scope reads
   `pings.ron`, not these. A ping should be a tell within its wave reach (~30/100/130 m), not a sector-wide
   alarm.
2. **Impact loudness** (`noise.impact.level_db`, `noise.impact_db_per_mps`). ~10 bumps per fair-bot dive are
   the other long-range summon in theory.
3. **Strike damage and cooldown** (`listener_body.contact_damage_pct`, `contact_cooldown_s`). 50 % means two
   strikes are death; with the immediate re-hunt (bug 4.1) the second strike is nearly guaranteed.
4. **Interest thresholds** (`fauna.listener.brain.investigate_interest`, `hunt_interest`). 0.2 is crossed by
   the faintest audible ping.

## 8. Lever measurement (runner, test sector, seeds 1–10, 95 % CI bootstrap)

210 runs, 0 errors, 0 divergences. **Goal met: 0 % in every variant for every bot; 100 % died to the
Listener.** The levers move survival time, not the outcome:

| variant (one lever) | cautious | waypoint_pilot | completionist |
|---|---|---|---|
| normal | 238 s [229–245] | 145 s [134–155] | 394 s [393–396] |
| deaf90 (threshold 90) | 449 s [440–459] | 170 s [168–171] | 506 s [455–581] |
| ping (110/130/150 dB) | 437 s [435–440] | 173 s [168–177] | 394 s [393–396] |
| impact (110 + 6/m/s) | 244 s [239–250] | 145 s [135–156] | 394 s [393–396] |
| strike (33 %, 8 s) | 351 s [342–357] | 180 s [177–184] | 449 s [445–453] |
| interest (0.4/0.8) | 434 s [432–437] | 137 s [137–138] | 395 s [393–397] |
| **combined (all of the above)** | **456 s [453–459]** | **187 s [186–188]** | **452 s [448–455]** |

* **Pings are the dominant fair-bot lever**: lowering them nearly doubles the cautious bot's survival (238 →
  437 s) and helps the waypoint pilot (+19 %). It does nothing for the completionist, which never pings.
* **Impacts are a no-op** (244 / 145 / 394 s ≈ normal): by the time the Listener hears an impact it is
  already engaged, and the pings are still summoning it.
* **Softening the strike** (33 %, 8 s) buys time everywhere (+47 % cautious, +24 % waypoint, +14 %
  completionist) but the bot still cannot escape — the Listener just strikes a third and fourth time.
* **Raising the interest thresholds** doubles cautious survival but does nothing for the other two.
* **`deaf90` and the combined set** are the best single and combined levers respectively, but none of them
  breaks the post-contact re-hunt loop, so **nothing is survivable by tuning alone**.

The one fair-bot metric that does improve is the first threat cue: cautious hears the Listener at 181 s
(normal) but ~420 s (ping / deaf90 / interest / combined), i.e. the Listener is now investigating the sub
before the hydrophone even hears it.

## 9. Recommended default set

The data separates two different problems:

1. **The summon (fixable by tuning).** Adopt the `combined` set — ping levels 110/130/150 dB, impact
   110 + 6/m/s, strike 33 % and 8 s cooldown, investigate/hunt 0.4/0.8 — which roughly doubles a careful
   bot's survival and gives it ~7 minutes before the first contact instead of ~4. (`deaf90` is a comparable
   alternative for muting the hum; the two stack.)
2. **The kill loop (needs the two code fixes).** The Listener hears its own 160 dB strike thud (§4.1) and
   its interest never resets (§4.2), so once it touches the hull it re-hunts within a tick and keeps
   striking until the hull is gone. Until these are fixed, no tunable set makes the sector survivable.

Recommended next step for the lead: apply the two code fixes (Q224, Q225), then re-run this same matrix —
the expectation is that with the loop broken, the `combined` tunables turn the 100 % death rate into a real
survival rate for a careful bot. The provisional tunable numbers and the acceptance bar are in Q220–Q229.

## 10. Open questions

Q220–Q229 (provisional defaults for the recommended changes) in `docs/design/open-questions.md`.

## 11. After the re-engage fix

Branch `p6/listener-reengage-fix` (commit `P6: Listener re-engage fix (Q224, Q225)`). Two code changes, **no
shipped tunable changed**:

1. **Q224** — the Listener's 160 dB contact thud is now added to the striking creature's `own_sounds`, so its own
   ear skips it (`mark_own_sounds`) while the sub and other creatures still hear it. The `own_sounds` clear moved
   earlier in the tick (into `AiSystems::Move`) so the thud is marked on the tick the ear hears it.
2. **Q225** — a strike-mode brain (`ContactMode::Strike`) resets the struck sub's interest to a new tunable
   `fauna.listener.brain.post_strike_interest` (default **0**) when it leaves Attack for LoseInterest, so a struck
   sub gets a real window to go dark before fresh noise re-engages the hunter. Prey catches/feeding are untouched.

Re-measured with the same matrix (§8), test sector, `--agents cautious,waypoint_pilot,completionist --seeds 1..=10
--jobs 6`, four variants: `normal` (shipped, prey on), `noprey` (`creatures.chatterer.swarms=0`), `combined` (the
Q220–Q223 set, prey on) and `combined-noprey`. 120 runs, 0 errors, 0 divergences. 95 % intervals: bootstrap for the
median dive time, Wilson for rates (the report's method).

| variant | goal met (cautious / waypoint / completionist) | died to Listener (cautious / waypoint / completionist) | median dive time, s (cautious / waypoint / completionist) |
|---|---|---|---|
| normal (prey) | 0/10 · 1/10 · 0/10 | 4/10 · 9/10 · 10/10 | 470 [415–470] · 231 [213–240] · 566 [371–784] |
| noprey | 0/10 · 0/10 · 0/10 | 10/10 · 10/10 · 10/10 | 240 [238–249] · 138 [138–166] · 397 [396–399] |
| **combined (prey)** | 0/10 · **7/10** · 0/10 | 6/10 · **3/10** · 10/10 | 513 [470–549] · 516 [386–527] · 722 [448–955] |
| combined-noprey | 0/10 · 0/10 · 0/10 | 10/10 · 10/10 · 10/10 | 474 [466–492] · 191 [190–192] · 458 [455–460] |

Reading:

* **The instant re-hunt loop is gone.** The headless test drives a strike, the sub goes dark, and it is not struck
  again within 30 s; the brain unit test shows interest reset to 0 on Attack → LoseInterest. This was the two-strike
  guarantee in §4, and it is fixed.
* **But in bot play the fix only pays off together with prey — and prey is the shipped default.** With prey off, the
  after numbers are indistinguishable from the before numbers (`noprey` 240 / 138 / 397 s vs §8 normal 238 / 145 / 394 s;
  `combined-noprey` 474 / 191 / 458 s vs §8 combined 456 / 187 / 452 s): **0 % goal met, 100 % dead**. The bots do not
  reliably go dark after a strike, so their own ongoing pings, impacts and hum re-summon the Listener and it kills
  them anyway. The reset only helps a sub that actually goes dark and slips away.
* **With prey, the fix turns survival time into survival.** `normal` roughly doubles the cautious bot's survival
  (240 → 470 s) and leaves 6/10 cautious dives stalled alive (only 4/10 dead); the `combined` set then converts that
  into real goals: **waypoint_pilot meets its goal in 7/10** (was 0/20 before, §8 + P6-12), only 3/10 die to the
  Listener, and the cautious bot survives a median 513 s with 4/10 stalled alive.
* **The oracle stays threatened.** `completionist` dies to the Listener in 10/10 dives in every variant (median 722 s
  under `combined`), so the fix does not trivialise the Listener against a bot that never pings.

Net: Q224/Q225 close the post-contact kill loop the diagnosis flagged; the survival they buy shows up once the
Listener is also distracted by prey (the default). Without prey the sector remains lethal, which is the tuning half
(Q220–Q223) the lead still decides. The two new open questions (Q230, Q231) record the reset's chosen scope.

## 12. On the combined defaults (2026-12-15)

Main `cfc3815` ships the Q220–Q223 "combined" set. Same matrix as §11 (test sector, seeds 1–10, 120 runs, 0 errors,
0 divergences), now with a Q227 arm (`fauna.listener.brain.lose_interest_after_s` 20 → 12). Logs:
`playtest_logs/2026-12-15-combined-defaults`.

| variant | goal met (cautious / waypoint / completionist) | died to Listener (cautious / waypoint / completionist) | median dive time, s (cautious / waypoint / completionist) |
|---|---|---|---|
| normal (prey) | 0/10 · 7/10 · 0/10 | 6/10 · 3/10 · 10/10 | 512 · 516 · 718 |
| noprey | 0/10 · 0/10 · 0/10 | 10/10 · 10/10 · 10/10 | 474 · 187 · 454 |
| q227 (prey) | 0/10 · 6/10 · 0/10 | 7/10 · 4/10 · 10/10 | 498 · 511 · 706 |
| q227-noprey | 0/10 · 0/10 · 0/10 | 10/10 · 10/10 · 10/10 | 474 · 187 · 454 |

* **The shipped defaults reproduce §11's `combined` row** (waypoint_pilot 7/10).
* **Q227 does nothing measurable.** 12 s instead of 20 s changes one waypoint_pilot dive (7 → 6 goals, inside the
  noise) and no dive at all without prey. The bots never stay quiet long enough for either timer to run out.
* **Prey still decides everything**: without swarms, 0/30 goals and 30/30 dead.

### The cautious bot's stalls, and what was behind them

The 4/10 cautious dives that "stalled alive" were three bot faults, fixed in `pinger_bots::cautious` (no game or
tunable change):

1. **It hid from the prey for ever.** `chatterer.click` is an unknown signature, so the bot went dark and waited for
   25 s of silence that a grazing swarm never gives. Now a signature heard for 45 s without growing louder (< 6 dB
   above where it started, below `near_db`) is background and not counted until it is 6 dB louder; nothing is known by
   name. Hiding and alerts also end after 110 s / 60 s when nothing has been judged closing in.
2. **It rested below the depth rating.** After the drop it let the sub sink "quietly" to the floor of C, 3150.4 m,
   0.4 m past the 3150 m rating, where the hull creaks at 110 dB every 8 s (heard to ~95 m). `hull_creak` was the
   first sound that summoned the Listener in 29 of 30 no-prey dives. It now retrims once within 6 m of the rating
   unless the leg's charted depth lies below it.
3. **It suffocated in the dark** once it lived long enough (4/10 CO2 blackouts): scrubber on above 3 % CO2 until 1.5 %.

Cautious after the fixes (`playtest_logs/2026-12-15-cautious-v3`):

| variant | goal met | died to Listener | hull breached | stall / timeout | median dive time, s |
|---|---|---|---|---|---|
| normal (prey) | 1/10 | 5/10 | 2/10 | 1 / 1 | 908 (was 512) |
| noprey | 0/10 | 9/10 | 1/10 | 0 / 0 | 829 (was 474) |

It now lives almost twice as long and gets further round the ring (reaches D in most dives), but **the quiet pilot
still does far worse than the one that just flies** (1/10 against waypoint_pilot's 7/10). What first summons the
Listener to it, over the 10 prey dives: thrusters 27 times (median 40 m away; silent running, crawl cap), scrubber 8
(20 m), pings 4, creak 1. Without prey: thrusters 44 (51 m), creak 10 (41 m; the tunnel C–D and D itself lie below
the rating, Q17). Crawling keeps the sub inside the Listener's hearing for about three times as long as flying
through, and holding dark does not shake a Listener that is already close: it arrives on the last heard position
and strikes on contact. This is a design finding, not a bot fault: see Q234–Q236.

## 13. Silent running lowers the thruster hum by 10 dB (Q234, user decision 2026-12-16)

New tunable `noise.thrusters_silent_db` = −10: with silent running on, the thrusters hum at 90 dB + 25 per unit
throttle instead of 100 dB (idle reach for the Listener about 45 m → 15 m). Same matrix (prey on / off, seeds 1–10,
60 runs, `playtest_logs/2026-12-16-silent-thrusters`). Only the cautious bot uses silent running; the other two
rows are unchanged, as expected.

| variant | cautious: goal / died to Listener / median s | what first summoned the Listener to it (count, median distance) |
|---|---|---|
| normal (prey), before | 1/10 · 5/10 · 908 | thrusters 27 (40 m), scrubber 8 (20 m), pings 4, creak 1 |
| normal (prey), after | 2/10 · 8/10 · 956 | scrubber 17 (24 m), creak 6 (20 m), sweep 4 (39 m), thrusters 4 (14 m) |
| noprey, before | 0/10 · 9/10 · 829 | thrusters 44 (51 m), creak 10 (41 m) |
| noprey, after | 0/10 · 10/10 · 667 | scrubber 21 (21 m), creak 12 (7 m), impact 8 (35 m), thrusters 1 |

* **The lever does what it was meant to**: the crawl's thrusters all but stop summoning the Listener (27 → 4, and
  only from 14 m).
* **It does not make the quiet pilot succeed** (1/10 → 2/10). The next-loudest thing takes over: the scrubber, which
  the bot leaves running while it flies, heard at about 20 m, then the creaks below the rating (Q235). The route
  itself goes through the Listener's patrol (the chimney, C, the C–D tunnel, D), so the sub passes within 20 m of it
  sooner or later, and inside 20 m almost anything is heard.
* **The thermocline does not help on this route.** The one layer is at 3100 m; the Listener patrols from D up to
  3107 m, all below it. The "drop" takes the sub from the shielded side (A, B) into the Listener's side. The layer
  only protects a pilot who is above it.

## 14. The Listener is territorial: a warning after each strike (Q238, user decision 2026-12-16)

New tunables `fauna.listener.brain.post_strike_warning_s` = 25 and `ping_ends_warning` = true: after a strike ends
the Listener is wary of the sub for 25 s (its sounds only update the Listener's idea of where it is; contact does
not strike), then it listens again. A ping it hears during the warning ends the warning at once. Same matrix (prey
on / off, seeds 1–10, 60 runs each), against §13: first the warning alone
(`playtest_logs/2026-12-16-territorial`), then with the ping rule (`…-territorial-ping`, what ships).

| variant | bot | goals: before → warning → warning + ping rule | median dive s |
|---|---|---|---|
| normal (prey) | cautious | 2 → 2 → 2 of 10 (2 now die on the rock, not to the Listener) | 956 → 1020 → 1020 |
| normal (prey) | waypoint_pilot | 7 → 8 → 6 | 516 → 508 → 502 |
| normal (prey) | completionist | 0 → 0 → 0 | 718 → 841 → 841 |
| noprey | cautious | 0 → 1 → 2 | 667 → 739 → 739 |
| noprey | waypoint_pilot | 0 → 3 → 0 | 187 → 329 → 190 |
| noprey | completionist | 0 → 0 → 0 | 454 → 516 → 516 |

Time between two attacks of the Listener, over all 30 dives of a variant (from its `attack` states):

| variant | gaps under 20 s: before → warning → + ping rule | median gap | struck dives that did not end on the Listener | first strike to death, median |
|---|---|---|---|---|
| normal (prey) | 35 of 62 → 0 of 36 → 11 of 46 | 11 → 88 → 73 s | 5 → 8 → 6 of 26 | 170 → 174 → 156 s |
| noprey | 62 of 90 → 0 of 86 → 28 of 87 | 11 → 51 → 37 s | 0 → 4 → 2 of 30 | 60 → 171 → 125 s |

* **The warning alone removes the burst**: no two attacks closer than 20 s; before, more than half were about
  10 s apart (the attack hold plus one heard sound).
* **The warning alone is too generous to a loud pilot.** The P3-12 gate (`agent_threat_bots_gate`: a reckless bot
  that pings its way past a Listener may survive at most 20 % of 50 seeds) went from 0/50 survivals to **50/50**:
  one bite, then 25 s to finish a 90 s route at full speed, pinging. Hence the ping rule: it puts the reckless bot
  back at 0/50 (cautious 50/50 by the drop, as before), and the short gaps that return are all dives of the two
  bots that ping on a timer (waypoint_pilot and completionist; the cautious bot's rows are unchanged from the
  warning alone, and better than before).
* **It is a warning, not mercy.** A bot that stays and stays audible still dies; the oracle bot, which works every
  recorder whatever is near, dies 10 times of 10 in every column.
* **None of the bots uses the warning on purpose** (they do not know a strike buys time, or that a ping forfeits
  it). Whether leaving or going dark inside 25 s ends the encounter for a player needs a player: see the LLM dive
  (llm-acceptance run 4).

**After the body fix** (a wary Listener's body deals no hit; LLM acceptance run 4 found the leak), the same matrix
(`playtest_logs/2026-12-16-territorial-final`): goals unchanged (cautious 2 and 2, waypoint_pilot 6 and 0,
completionist 0 and 0 of 10). With prey, struck dives that did not end on the Listener rise from 6 to 9 of 26, and
the median first strike to death from 156 to 171 s; four cautious dives now end on the rock (hull creaks and
impacts below the rating, Q235) instead of on the Listener. Without prey nothing changes: the hit only happened
when the Listener chased prey past the hull.

## 15. A first look at generated sectors (2026-12-16)

The oracle `completionist` on generated sectors, seeds 1–10, shipped tunables
(`playtest_logs/2026-12-16-generated-oracle`; the fair bots have no briefing there, Q180): **6 of 10 goals**
(3 lost to the Listener, 1 timeout with all recorders aboard), against **0 of 10 on the test sector** in every
matrix above. The generator already keeps recorders 6 m above the rating (Q160) and one recorder chamber off
the Listener's patrol (Q161); the hand-built test sector does neither. So much of what sections 12–14 measure is
the test sector, not the game.

## 16. Map scores: the test sector against 50 generated sectors (Q241, 2026-12-16)

`cargo run --release -p pinger_procgen --bin mapscore -- --seeds 1..=50` (the model is in Q241 and the module
docs; table in `playtest_logs/2026-12-16-mapscores/mapscores.tsv`). 33 of 50 seeds are accepted by the
generator; the scores are of the layout alone, no dive is played.

| | test sector | generated, median (range) of 33 |
|---|---|---|
| fast pilot, expected seconds heard by the Listener | 118 | 90 (0–303) |
| quiet pilot **on the same route** | **158** | 30 (0–178) |
| quiet pilot on its least-heard route | 94 | 19 (0–73) |
| quiet payoff (quiet / fast; below 1 rewards quiet) | **0.80** | **0.19** (0.00–0.59) |
| share of the quiet route no patrol point can hear | 0.76 | 0.93 (0.75–1.00) |
| quiet tour time / fast tour time | 4.6 | 3.4 |
| share of the quiet route below the depth rating | 0.11 | 0.00 (0–0.26) |
| exits not open at the arrival depth | 2 of 3 chambers | 0 (one sector: 1) |
| legs that start within earshot of the next beacon | 0 of 4 | 0 of 4 (four sectors: 1) |

* **The test sector is the worst map measured for quiet play.** It is the only one of 34 where crawling the
  direct route gets the pilot heard for *longer* than flying it (158 s against 118 s; one generated sector does
  the same), and its best quiet route still costs 80 % of the fast pilot's exposure. No generated sector is
  above 0.59, and 19 of 31 are below 0.25. This is section 12's finding ("crawling keeps the sub inside the
  Listener's hearing for about three times as long") as a property of that map: its only route runs along the
  Listener's patrol, below the rating, on the Listener's side of the layer.
* **Generated sectors already reward quiet play on paper**, because the generator keeps a recorder chamber off
  the patrol and the patrol away from the spawn and the buoy (Q161). Nothing in it aims at quiet routes; a
  rule that does (reject payoff above some bound, or choose the patrol to lower it) is now cheap to add.
* **No map has beacons to steer by**: the next objective's beacon is almost never audible from the previous
  one (a 94 dB High-band click carries about 40 m). Wayfinding by ear starts only inside the right chamber.
* **The wayfinding score is not yet trustworthy.** It says the test sector's first exit is open at the spawn
  depth, and every LLM player took minutes to find it. It reads the nav graph's depth bands, which are wider
  than what a ping shows. To do: the readability check's method (ping from the arrival point).
* **Not yet checked against play.** These are predictions. The check is the fast and the quiet bot on the same
  generated sectors (needs a route chart for them, Q180), and whether the payoff predicts who survives.

## 17. The contract from a chart: test sector against generated sectors (Q180, 2026-12-16)

The fair bots now fly the contract from a chart (`pinger_procgen::chart`, Q180): every recorder, then the buoy.
Seeds 1–10, shipped tunables, prey on; `playtest_logs/2026-12-16-generated-charts/` (`test-contract`, `gen2`,
`quiet-test`, `quiet-gen`; the oracle's generated row is `gen`). "Contract" is extraction with 3 of 3 recorders.

| bot | test sector: contract | recorders | generated: contract | recorders |
|---|---|---|---|---|
| `reckless` (full throttle, Pulses) | 2 of 10 | 23 of 30 | **5 of 10** | 21 of 30 |
| `waypoint_pilot` (0.75 throttle, Sweeps) | 1 of 10 | 22 of 30 | **3 of 10** | 19 of 30 |
| `quiet` (silent running at the crawl, Ticks, never hides) | 0 of 10 | 18 of 30 | **1 of 10** | 14 of 30 |
| `completionist` (oracle: hides, waits out the Listener) | 0 of 10 | 11 of 30 | **6 of 10** | 22 of 30 |
| `cautious` | 0 of 10 (stalls) | 0 | 0 of 10 (stalls) | 0 |

Every death but one is the Listener's. Successful tours take about 520–560 s (fast, test sector), 650–680 s
(fast, generated) and 1836 s (the one quiet success).

* **The map matters.** Every bot that can finish does better in generated sectors than in the test sector:
  the fast pilots 8 of 20 against 3 of 20, the oracle 6 of 10 against 0 of 10. Ten seeds a cell: a direction,
  not a rate.
* **Being quiet is not what pays; being quick is, or hiding well.** The `quiet` bot is the map scorer's quiet
  pilot made real, and it does *worse* than the loud pilots on both maps (1 of 20 against 11 of 40). Section
  16 predicted the opposite for generated sectors (payoff 0.19). So the map score's "seconds heard" does not
  predict who survives. Diagnosed from the summaries' `listener_triggers` (20 quiet dives, 40 fast ones):
  * *The quiet sub is hard to hear, as scored.* The sound that starts the Listener's fatal approach is the sub's
    own at 7–44 m for the quiet pilot (trim pump, Tick, scrubber, crawling thrusters; the pump once at 92 m),
    against 11–200 m for the fast ones (thrusters, Sweeps and Pulses).
  * *But the Listener is not on its patrol.* It hunts prey 7–30 times in a quiet dive, all over the sector,
    and in 4 of 18 quiet deaths prey clicks are what bring it to the sub. A dive three times as long gives it
    three times as many passes within 40 m. The scorer puts it on its patrol with equal chance.
  * *Nearly everyone is struck; who survives is who can leave.* 39 of 40 fast dives and 18 of 20 quiet dives
    take a first strike (median 213 s in, against 467 s). Ten fast dives still extract; no quiet dive does.
    The territorial warning (Q238) asks the intruder to go, and a sub capped at the crawl cannot.
  * *Silent running does not quiet the trim pump*, which is the quiet pilot's loudest steady sound (67 dB at
    the Listener from 94 m in one dive); the pilot retrims all the time.
  The oracle's result says the reward is for *reacting* (go dark when it is near, move when it is not), which
  neither `quiet` nor the fast pilots do.
* **`cautious` cannot play the contract yet.** In generated sectors it goes dark for prey clicks near the spawn
  and for each pass of the Listener until the stall limit; in the test sector it stops making progress at the
  first recorder (not diagnosed).
* **Docking by accident (Q242).** Before the bots were told to keep way on, two of twenty fast dives were
  extracted with recorders missing because they slowed within 8 m of the buoy; the `quiet` bot (capped at the
  crawl) still was, once.
* **A replay bug, fixed.** One dive's replay diverged for one checkpoint: a lever at `-0.0` (a bot braking at
  a standstill) is equal to `0.0` for the command log, which merged it away, but not for the vessel's hash.
  `PilotCommand::sanitized` now has one zero.

## 18. Stealthy, not slow: a pilot that reacts (Q243, 2026-12-16)

User decision after §17: the play to reward is "stealthy, but not slow"; crawling the whole dive is turtling.
The `stealthy` bot flies the chart at the cruise throttle with Ticks, goes dark while it hears the Listener's
presence, and on the Listener's warning call leaves (18 s on along the route without a ping, then dark until
the call and the presence are gone). Shipped tunables, creatures on, contract = extraction with 3 of 3.
Outputs: `playtest_logs/2026-12-16-stealthy/`.

| Pilot (seeds 1 to 10) | Generated | Test sector |
|---|---|---|
| `stealthy` | 7 of 10 | 8 of 10 |
| the same, leaving on the warning only | 10 of 10 | 8 of 10 |
| the same, dark for the presence only | 5 of 10 | 5 of 10 |
| the same, no reaction (Ticks at the cruise) | 2 of 10 | 2 of 10 |
| `reckless` / `waypoint_pilot` / `quiet` (§17) | 5 / 3 / 1 | 2 / 1 / 0 |

On generated seeds 1 to 50: `stealthy` 39 of 50 (8 killed by the Listener, 3 pilot stalls in shafts);
leaving on the warning only 41 of 50. Successful tours take about 700 s in generated sectors and 600 s in
the test sector, against 650 to 680 s and 520 to 560 s for the loud bots.

* **The game rewards the reaction, strongly.** The same pilot with and without it: 2 of 10 against 7 to 10
  of 10. Quieter pings alone change nothing (2 of 10, like the Sweep pilot's 3 and 1).
* **The warning call (Q238, Q240) is what a player can act on.** Leaving on it, without a ping, and going
  dark before it runs out, carries nearly all of the gain. A struck dive is no longer a lost dive: of the 36
  struck `stealthy` dives in 50, 25 finished the contract.
* **Going dark before a strike adds little.** `stealthy` is still struck in 36 of 50 dives. At the cruise the
  sub's own noise masks the Listener: before 13 of those 36 first strikes its presence was not heard at all,
  and before the others it was first heard a median 5.6 s ahead. There is not much "before" to react in.
* **Two strikes are survivable, three are not.** A strike costs about a third of the hull. No `stealthy`
  dive with one or two strikes was lost to the Listener (23 of 26 finished; 3 pilot stalls); of the 10 with
  three or four, 8 were. Several successful dives end at 1 % hull.
* **The map decides how often it comes** (the user's map hypothesis, for the intended play). Strikes per
  dive against the sector's `fast.exposure_s` (the map score of §16: seconds a fast pilot is heard from the
  Listener's patrol), 50 generated sectors, Spearman +0.45 (+0.47 for the warning-only variant):

  | Fast exposure | Sectors | Strikes per dive | Never struck | Killed | Contract |
  |---|---|---|---|---|---|
  | up to 67 s | 16 | 0.5 | 10 | 0 | 16 |
  | 70 to 117 s | 16 | 1.75 | 1 | 3 | 12 |
  | 119 s and more | 18 | 1.9 | 3 | 5 | 11 |

  The test sector scores 118 s. Tour length does not predict strikes (+0.12), nor does `quiet_payoff`
  (−0.21). Trying the Listener on the prey swarms' routes as well as its patrol does not improve the score
  (+0.44), so the scorer stays as it is and its headline changes: read the fast exposure.
* **Limits.** One bot, one tuning, 50 sectors, one dive each; the thirds are cut from the same data they
  describe. The bot knows the two sounds by name, as a player will only after the tutorial.


## 19. Hearing it in time, and a threat dial (Q244, Q245, 2026-12-16)

User decisions after §18: make early detection pay, and steer the generator by the fast exposure as a
difficulty dial by sector index. All runs: the `stealthy` bot, generated sectors, contract = extraction with
3 of 3, creatures on. Outputs: `playtest_logs/2026-12-16-hearing/`.

**The dial (Q245).** `procgen.ron` `threat` asks for a fast exposure of 15 to 70 s in sector 0, 60 to 120 s
in sector 1 and 110 to 400 s after. The placement stage is tried up to 12 times and scored each time; a
sector still outside its span is refused and the game makes another. Seeds 1 to 50, sector 0: under 70 s in
17 sectors without the dial, 31 by placement alone, all 50 with refusal (median 52 s, no fallback to the
test sector). Held to one tuning (rule 6 s, isolation 50 dB, the §18 bot), 40 sectors:

| | Struck | Strikes per dive | Killed |
|---|---|---|---|
| Without the dial | 28 | 1.38 | 6 |
| With it | 24 | 1.02 | 3 |

So the dial works in the direction §18 said and by less than its thirds suggested: those were cut from the
data they described.

**Why hearing sooner did nothing at first.** Better hydrophone isolation alone (the Low band at 40, 50 and
60 dB; 50 sectors, no dial): struck in 36, 35 and 34 dives. Two reasons, read from what the bot was doing at
each first strike:

* The Listener was already coming (on the sub's trail in 29 of 34 first strikes), and a sub that went dark
  and still was bitten on contact all the same. Silence did not save a pilot it had already started for.
* A Listener at rest, looking around or feeding is silent. The bot resumed 8 s after the presence faded,
  beside it.

**What was changed.**

* *Silent is rock* (game, `contact_needs_sound_within_s`): a touch strikes only if the Listener heard the
  sub in the last few seconds. A hull that has been silent longer is nosed past.
* *Isolation 50 dB in the Low band* (game, `hearing.ron`): at the cruise a sound must exceed about 75 dB
  instead of 85.
* *Patience* (bot): dark until 30 s after the presence fades; after `listener.kill`, on for 24 s while it
  feeds, then dark for 20 s while it starts listening again.

The patient bot with the dial, 40 sectors:

| Setting | Struck | Strikes per dive | Killed | Contract | Stalls |
|---|---|---|---|---|---|
| No rule, isolation 50 | 20 | 0.82 | 3 | 33 | 4 |
| Rule 6 s, isolation 50 | 18 | 0.70 | 1 | 34 | 4 |
| Rule 3 s, isolation 40 | 20 | 0.68 | 0 | 33 | 6 |
| **Rule 3 s, isolation 50** | **14** | **0.53** | **0** | **36** | **3** |

The §18 bot under the same settings stays at 23 to 25 struck of 40 whatever the rule or isolation: the
changes pay only a pilot who waits.

**Shipped (rule 3 s, isolation 50 dB, the dial), 50 sectors**, after the bot's kill-cue wait was limited to
one in 110 s (it was holding still for a Listener feeding through a shoal):

| | §18 | Now |
|---|---|---|
| Contract | 39 | 42 |
| Never struck | 14 | 31 |
| Strikes per dive | about 1.4 | 0.56 |
| Lost to the Listener | 8 | 0 |
| Successful tour, median | about 700 s | 792 s (145 s of it dark) |

Before 15 of the 19 first strikes the presence had been heard, a median 42 s ahead (§18: 23 of 36, 5.6 s).
The 8 dives that missed the contract are all the pilot's: 3 extracted early by the automatic dock (Q242),
3 stalled dodging its countdown, 2 made no headway (one of them working the arm at a recorder). Test sector, 10 dives: contract 8 as
before, struck in 8 (1.1 strikes a dive), 1 lost. Its exposure is 118 s; by the dial it is a late sector.

* **Going dark in time now pays, and costs time.** That is the trade the user asked for: about 100 s a dive
  spent listening instead of flying, for a dive that is usually not struck at all.
* **What still strikes** (14 first strikes at rule 3 s, isolation 50): dark for less than 6 s when it
  arrived, 6; dark longer, 3 (it had heard the sub within the 3 s); flying, never or long ago dark, 4;
  just resumed, 1. The trim pump (120 dB) is often what draws it, from 36 to 212 m.
* **Side effects.** A silent sub beside the Listener is now safe, so the clatter decoy is for a sub that
  must keep moving; with the scrubber running the Listener comes back from the charge and strikes (seen
  while reworking the decoy test, true before this change too). The isolation change is audible: more of
  the world is heard at speed.
* **Levers for a harder Listener later (Q246).** One change at a time from the shipped settings, sectors 1
  to 24:

  | Setting | Struck | Strikes per dive | Killed | Contract |
  |---|---|---|---|---|
  | Shipped | 9 | 0.58 | 0 | 21 |
  | Investigate and hunt speeds × 1.3 | 8 | 0.50 | 0 | 21 |
  | No silent-is-rock rule | 12 | 0.88 | 1 | 20 |
  | Warning 12 s instead of 25 s | 9 | 1.12 | 5 | 18 |

  Its speed changes nothing. The rule decides how often a careful pilot is struck. The warning time decides
  whether a strike is survivable: at 12 s the five dives that were killed took four strikes each. The bot
  is part of that: it leaves for 18 s before going dark, longer than a 12 s warning; a pilot who knew would
  go dark sooner. The map lever was not played here (the runner's variants cannot set a list); the test
  sector, at 118 s a late-span map, stands in for it: struck in 8 of 10 dives against 19 of 50.
* **Limits.** One bot that knows three sounds by name; one dive per sector; sector 0 only. The later spans
  of the dial have not been played.

## 20. The Listener by sector (Q246, 2026-12-17)

User decision after §19: tiers by sector index. `fauna.ron` `listener_later_sectors` replaces two of the
Listener's values in later sectors: the silent-is-rock window and the warning after a strike. With the map
dial (Q245) that makes three steps. The `stealthy` bot (its leave time now 15 s, under the shortest
warning), sectors 0, 1 and 2 of campaigns 1 to 24 (`pinger-playtest --sector generated:N`). Outputs:
`playtest_logs/2026-12-17-tiers/`.

| Sector | Fast exposure wanted (got) | Rock window, warning | Struck | Strikes per dive | Lost | Contract |
|---|---|---|---|---|---|---|
| 0 | 15 to 70 s | 3 s, 25 s | 9 | 0.58 | 0 | 20 |
| 1 | 60 to 120 s (60 to 119) | 2 s, 21 s | 8 | 0.54 | 0 | 21 |
| 2 and later | 110 to 400 s (111 to 303) | 1 s, 18 s | 19 | 1.42 | 3 | 16 |

* **The second step bites; the first does not.** Sector 1 plays like sector 0 for this pilot. In sector 2
  the Listener comes for four dives in five, three dives are lost (each to four strikes), and tours are
  about 80 s longer (978 s, 278 s of it dark).
* **Which lever did it is not separated here.** §19 says the rock window sets how often and the warning
  how deadly; in sector 2 the map changes with them. Every seed was accepted at both later indices.
* **Limits.** 24 dives a sector, one bot. Nothing in the game advances the sector index yet, so a player
  only meets sectors 1 and 2 through `--sector generated:N`.

## 21. Flying on Moss's calls: the `navigator` bot (Q260, 2026-12-18)

Every fair bot so far has flown a briefing, a route chart worked out from the generator. A player gets no
chart: since Q255/Q259 the way is Moss's calls (a compass point, a distance to the nearest 10 m and the
leg's charted depth, all from the sub's last fix), the scope, the fathometer, the compass and depth gauge,
the cargo panel and the hydrophone. The `navigator` bot (`pinger_bots::navigator`) flies the contract with
that and nothing else — no briefing, no oracle data — so it is the first honest measure of how hard the
game is for a player who has to *find* the way, and of what each ping costs (a ping is both a look and a
fix, and it tells creatures where the sub is). How it reads a call and when it pings are open questions
Q260 and Q261; the `stealthy` bot's Listener reactions run over its helm (the same code, `stealthy::Reactions`).

**Setup.** Both bots, same seeds, same binary and shipped tunables, creatures on, contract = extraction
with every recorder: generated sectors 0, 1 and 2 of campaigns 1 to 24 (as in §20) and 10 seeds of the
test sector (`stealthy` flies its contract chart there with `--contract`; the navigator needs no chart
anywhere). Outputs: `playtest_logs/2026-12-18-navigator/`. Metrics as open question Q264: an *approach* is
the Listener turning to the sub from anything else; a *strike* an impact taking at least 20 % of the hull;
the *warning* before a strike is `listener.presence` heard in its run-up, chained back with gaps of at most
30 s.

| Cell (24 dives, 10 in the test sector) | Contract | Struck ≥ once | Strikes per dive | Lost: Listener / stall / docked short | Dive time, s (median) | Pings (Tick / Sweep) | Fixes |
|---|---|---|---|---|---|---|---|
| `navigator`, sector 0 | 22 | 8 | 0.42 | 1 / 1 / 0 | 709 | 26 / 35 | 64 |
| `navigator`, sector 1 | 22 | 7 | 0.38 | 0 / 2 / 0 | 759 | 25 / 35 | 63 |
| `navigator`, sector 2 | 19 | 14 | 1.00 | 4 / 1 / 0 | 902 | 24 / 38 | 65 |
| `navigator`, test sector | **2 of 10** | 10 | 2.6 | 8 / 0 / 0 | 703 | 20 / 21 | 45 |
| `stealthy`, sector 0 | 21 | 13 | 0.83 | 0 / 3 / 0 | 860 | 131 / 0 | 135 |
| `stealthy`, sector 1 | 20 | 7 | 0.46 | 0 / 3† / 0 | 842 | 136 / 0 | 140 |
| `stealthy`, sector 2 | 18 | 19 | 1.46 | 4 / 2 / 0 | 905 | 137 / 0 | 140 |
| `stealthy`, test sector | 7 of 10 | 6 | 1.1 | 2 / 1 / 0 | 634 | 95 / 0 | 99 |

† besides the three stalls, one `stealthy` sector-1 miss was the pilot not finding the buoy at its charted point.

No dive of either bot was lost to collision/hull alone, to air or power, or to the time limit, and the
`navigator`'s own "lost its way" verdict never fired; every miss is a Listener kill, a runner stall (no
headway for 3 minutes), or (once) the pilot not finding the buoy. These numbers are from the build with
Q242 (a partial haul docks only when the arm hooks the buoy's line). A first run on the build before Q242
had three dives "docked short" (the automatic dock extracting a dark sub at the buoy with a partial haul:
`navigator` sector 2 seed 19, `stealthy` sector 0 seed 4 and sector 1 seed 22); with Q242 none is, and all
three go on to fulfil the contract (open question Q262). One more `stealthy` dive (sector 2, seed 9), lost
to the Listener before, now fulfils it too. The
earlier run is kept in `final/`, this one in `final-main/`; everything else is the same to within a dive.

* **Navigation on Moss's calls works.** The navigator clears 22, 22 and 19 of 24 generated sectors at
  indices 0, 1 and 2 with no chart, as good as `stealthy` on the same seeds (21, 20, 18). Q259's calls are
  not too little information: a call is a wedge (±22.5°, ±5 m) from where the plot was at its fix, two
  fixes from different places pin the leg's end to a few metres, the recorder and buoy beacons narrow the
  last stretch (a bearing to 5°), and the scope + fathometer find the way round rock. The Q259 pilot that
  read only Moss and the gauges got lost in a generated sector; reading the scope is what makes this work.
* **The test sector is the honest "late game", and it is hard.** There the navigator clears 2 of 10 (against
  7 of 10 for `stealthy`, which has the chart) and dies to the Listener in the other 8 — five of them with
  the full 3 of 3 contract already aboard. The navigation still works there; the Listener does not. Its
  exposure (118 s) puts it in the late span of the Q245 dial, and the navigator is struck 2.6 times a dive
  against 1.1 for `stealthy`: it pings with aimed Sweeps (130 dB, the Mid band) rather than Ticks (110 dB,
  High), and it spends more time near recorder sites working the arm and waiting on Moss. For a
  "player's-eye" difficulty number, the test sector is the map to use, not generated sector 0.
* **What a fix costs.** How often a Listener approach follows one of the bot's pings within 20 s: 51 of
  1 468 navigator pings in sector 0, 49 of 1 432 in sector 1, 94 of 1 492 in sector 2, and 50 of 413 in the
  test sector (3.5 %, 3.4 %, 6.3 %, 12.1 %); for `stealthy`'s Ticks, 6.7 %, 5.6 %, 9.0 % and 4.9 %. The
  game's own trigger attribution says the Listener is rarely drawn by a ping as such: at each approach it
  mostly heard the sub's continuous noise (thrusters, the trim pump) or prey clicks. So a ping's cost is
  real and grows with the sector, but it is not the main thing that brings the Listener; running quiet
  (and choosing *when* to be loud) matters more than the ping count.
* **There is warning, but often not much at cruise.** Before a strike the presence was heard a median
  3.2 s ahead in sector 0, 2.4 s in sector 1, 17.9 s in sector 2 and 11.7 s in the test sector for the
  navigator (unheard before only 1 of 25 strikes in the test sector); `stealthy`'s medians are 4.1, 10.6,
  5.9 and 26.1 s. Q244 made detection near-certain — the presence almost always precedes a strike — but
  not necessarily in time to act at cruise in the early sectors, where a few seconds is all there is.
  Reacting on the first presence is the only reliable play, and it costs time.
* **Both bots still stall a few metres from a site.** The waypoint pilot (the navigator flies on a helm of
  it) steers at the point and throttles by the map's clearest heading; when rock lies between it and the
  site it sits at zero throttle a few metres off (navigator, generated seeds 12, 8, 16 and 14). The helm
  now comes in on the clearest heading until 6 m out, which fixed several of these in the measure-and-fix
  rounds, but not all. The briefed bots are left as they are so §17–§20 stay comparable (Q263).

**What the bot cannot do.** It cannot survive the test sector's Listener (2 of 10): it navigates there, is
struck, and its reactions are not enough once the Listener is already coming — the same wall §19 hit. It
stalls off a few recorder sites with a corner between it and the site. It does not attempt a shaft it has
no chart for (none appear between its fixes in these sectors; the Q255/Q259 calls never ask it to go
through one). And it cannot tell a strike from a hard hit on rock until the warning call is heard, so it
holds its pings 8 s after any hit that hurts (a ping the Listener hears ends its warning, Q240).

**Limits.** One bot each, one dive per seed; 24 seeds per generated sector index (10 in the test sector),
one tuning. Both bots know the Listener's three sounds by name, as a player will only after the tutorial.
The `stealthy` baseline here differs slightly from §20's table (which ran before Q256–Q259): same code,
same seeds, but a strike is counted at 20 % of the hull here, and Q258 dropped the Pulse.
