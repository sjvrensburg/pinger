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
