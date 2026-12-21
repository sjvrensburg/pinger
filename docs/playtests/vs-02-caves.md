# Second LLM playtest round: the Q315 caves (2026-12-22)

Four models from the Qwen token plan flew the new caves of Q315 (`b00b0ec`) with shipped tunables, text only
(`--text-only`), following `llm-protocol.md`. Each model flew three generated sectors, one of each kind of cave the
generator picked for these seeds:

- campaign 9, sector 0 (warren);
- campaign 8, sector 1 (halls);
- campaign 10, sector 2 (shelves).

A fresh pilot flew each dive. After the dive the same conversation was asked six questions: excitement, tension,
difficulty and frustration on a scale of 1 to 10, the dull stretches, and whether they would dive again. The dives,
the replays and the answers are in `out/playtests/vs-02-caves/` (not in git). **Every replay re-runs without
divergence** (`--replay … --summary`). All numbers below come from those replays, not from what the pilots said.

| dive | end | recorders | game time | O2, lowest | hull at the end | impacts (damaging) | pings | tool calls |
|---|---|---|---|---|---|---|---|---|
| glm-5.4 s0 | extracted, contract short | 2/3 | 17:34 | 12 % | 93 % | 15 (4) | 109 | 425 |
| qwen4-max s0 | extracted, contract short | 2/3 | 18:25 | 8 % | 97 % | 15 (3) | 69 | 270 |
| qwen3.8-max s0 | extracted, contract short | 2/3 | 16:56 | 15 % | 92 % | 22 (8) | 48 | 286 |
| deepseek-v4-pro s0 | pilot quit | 1/3 | 13:04 | 35 % | 94 % | 17 (5) | 39 | 239 |
| glm-5.4 s1 | extracted, contract short | 2/3 | 16:08 | 19 % | 56 % | 21 (6) | 61 | 337 |
| qwen4-max s1 | lost, Listener | 1/3 | 14:22 | 28 % | 0 % | 14 (4) | 34 | 185 |
| qwen3.8-max s1 | lost, Listener | 2/3 | 12:19 | 38 % | 0 % | 21 (7) | 20 | 225 |
| deepseek-v4-pro s1 † | pilot quit | 1/3 | 15:04 | 25 % | 86 % | 14 (7) | 56 | 254 |
| glm-5.4 s2 | lost, Listener | 2/3 | 12:22 | 38 % | 0 % | 7 (5) | 22 | 126 |
| qwen4-max s2 | lost, Listener | 2/3 | 13:39 | 32 % | 0 % | 11 (4) | 16 | 198 |
| qwen3.8-max s2 | lost, Listener | 2/3 | 9:41 | 52 % | 0 % | 9 (5) | 8 | 132 |
| deepseek-v4-pro s2 | lost, Listener | 0/3 | 4:00 | 80 % | 0 % | 11 (6) | 8 | 113 |

† The pilot called `start_session` with `seed: 42`, which overrode the operator's `--seed 8`. It flew campaign 42,
sector 1, so this dive is not comparable with the other three of its row (harness gap 1).

Counted: four of twelve came home, all with two recorders; no dive met the contract. Six were lost, all to the
Listener. Two ended because the pilot stopped calling the game (deepseek, both times with air left).

## What the pilots said

| dive | excitement | tension | difficulty | frustration | again? |
|---|---|---|---|---|---|
| glm-5.4 s0 / s1 / s2 | 6 / 7 / 7 | 7 / 8 / 7 | 7 / 7 / 6 | 6 / 7 / 6 | yes, yes, yes |
| qwen4-max s0 / s1 / s2 | 7 / 7 / 8 | 8 / 8 / 9 | 7 / 8 / 8 | 7 / 7 / 7 | yes, yes, yes |
| qwen3.8-max s0 / s1 / s2 | 7 / 8 / 7 | 7 / 7 / 8 | 8 / 7 / 7 | 7 / 6 / 6 | yes, yes ("immediately"), yes |
| deepseek-v4-pro s0 / s1 / s2 | 7 / 6 / 4 | 8 / 7 / 7→3 | 9 / 8 / 8 | 8 / 8 / 8 | reluctantly, yes, reluctantly |

These are a model's account of a dive, not a human's feelings. They are useful for *what* each pilot named as the
moment that lifted or flattened the dive; the numbers barely spread and are not compared here.

The moment named most often as the most exciting, in nine of twelve: **working the arm on a recorder while something
circles**. That is the arm's 3 s hold, close to crush depth, with clicks or breathing rising (all four s0 dives, glm
s1, glm s2, qwen3.8 s2, qwen4 s1, qwen4 s2). Next came the first bite ("THAT WASN'T ROCK. SOMETHING HIT YOU.") and,
for two, using the thermal layer as a shield (qwen3.8 s1 blew ballast up through it with a decoy and escaped;
qwen4 s2: "sitting below it, listening to muffled breathing above, was the best feeling in the dive").

## Judgement

**Exciting and tense: yes, in spikes.** The core loop works for these pilots. All twelve pilots said they would dive
again, two of them reluctantly (deepseek s0, s2), and most named "reading the profile and threading the cave"
as the thing they want to get better at. The spikes are the arm under threat, the first contact, the bite, and the
last 100 m home on low oxygen.

**Difficulty: a cliff between sector 0 and sectors 1–2, not a slope.**
- *Sector 0 has no predator.* In all four s0 dives the Listener never once investigated or hunted the sub. All 9 of
  its hunts in each dive were for chatterers 250–375 m away. The only pressure in s0 was the cave and the air: three
  of four came home with 8–15 % oxygen. The pilots noticed. qwen4-max: "the threat felt loud but toothless, and after
  the third identical circling pattern I stopped fearing them". glm-5.4: "Easy in that nothing alive ever came for
  me."
- *Sectors 1 and 2 kill.* Of the seven comparable dives there, six ended with the hull at 0. Every death was three or
  four Listener bites of 33 % each. Sector 2 killed all four, one of them (deepseek) at 4:00 with no recorder.

**Frustrating: the cave more than the creature in s0, the creature more than the cave later.** The pilots' lists,
grouped, with the number of reports that named each:

| complaint | reports | class |
|---|---|---|
| The bite chain gives no way out once it starts (below) | 6 of the 6 lost | game |
| The legs say "next point on the way" for minutes; nothing says which one is a recorder, or how to find one | 6 (deepseek s1, s2; qwen4 s0, s1, s2; qwen3.8 s0) | game |
| Scrapes from momentum and trim lag; the profile ahead is judged only at the depth of the ping | most | game, part learnable |
| What the scope's bright green means | 4 (glm s0, qwen3.8 s0, s1, qwen4 s0) | game (Q314 explained amber only) |
| Comms die at the layer; decoys sink below it; neither is said beforehand | 5 | game |
| The buoy's beacon taken for a creature, then a let-down when it was not | 3 (glm s0, s1; qwen4 s1) | game |
| "ARM CANCELLED: the recorder is not aboard" does not say why (the sub drifted out of reach) | 3 (deepseek s0 "lied three times", qwen3.8 s1, glm s1 at the buoy) | game |
| `hold` / `wait_until` stop on every recurring cue, so a 40 s wait takes four calls | 4 (glm s2, qwen3.8 s2, qwen4 s0, s2) | harness |

**Boring or too easy.**
- *The commute.* Ten of twelve named the same dull stretch: 2–4 minutes per dive of "hold throttle, wait 15 s, ping,
  read 'open 27 m', repeat" between recorders, with nothing heard. It is worst in s0, where nothing hunts. The legs
  make it duller, because they do not say whether the next point is a recorder or only a turn on the way.
- *Battery and CO2 never mattered.* Lowest battery over the twelve dives: 67 %; highest CO2: 2.1 %. Oxygen is the
  only clock. Two pilots said life support was "forgiving".
- *Scrapes are noise.* 7–22 impacts per dive, of which 3–8 did damage. Several pilots stopped reacting to FLOOR and
  CEILING warnings ("after the 10th impact or so, the scrapes stopped feeling dangerous and started feeling
  tedious", deepseek s0).
- *The third recorder is out of reach.* No dive got it. In s0 the three pilots who came home were turned back by Moss
  for air and docked on 8–15 % oxygen. The oracle bot completes these caves, so the contract fits the air, but not at
  the pace these pilots fly. The same was true in vs-01 (`vs-01-agents.md`, finding 3). This may be the intended
  squeeze; it is the lead's call, not something this round can settle.

## The bite chain (the main pain point)

The intent (Q238): the Listener's first strike is an exploratory bite; then it warns and drives the intruder out; it
never feeds on the sub. What happened in the six lost dives:

| dive | bites (s into the dive) | gap between bites | what re-woke it before the next bite |
|---|---|---|---|
| deepseek s2 | 194, 216, 240 | 22, 24 s | scrubber at 9 m, thrusters at 4 m |
| qwen4-max s1 | 605, 637, 668 | 32, 31 s | scrubber at 19 m, thrusters at 14 m |
| qwen3.8-max s1 | 575, 710, 739 | 135, 29 s | scrubber at 25 m, thrusters at 20 m |
| glm-5.4 s2 | 472, 716, 742 | 244, 26 s | thrusters at 17 m |
| qwen3.8-max s2 | 445, 470, 581 | 25, 111 s | (still hunting), thrusters at 104 m |
| qwen4-max s2 | 193, 250, 797, 820 | 57, 547, 23 s | a decoy at 22 m, pump at 82 m, thrusters at 13 m |

What happens:
1. **The first bite comes with little warning.** In the 30 s before a first bite the sub heard only the Listener's
   breathing (`listener.presence`, 68–77 dB), sometimes once, 1–20 s before. The knock (`listener.warning`) came
   *after* the first bite in every dive. Three pilots called the first bite an ambush ("two 4 m/s rams with zero
   warning", qwen3.8 s2; "the first (and fatal) two hits I never saw coming", glm s2).
2. **The warning window is too short to leave.** After a bite it holds off for 21 s in sector 1 and 18 s in sector 2
   (`listener_later_sectors`). At silent speed the sub covers 16–19 m in that time, about half the Listener's 30 m
   body. When the window ends, the scrubber or a thruster within 4–25 m starts it again (table above). Then the next
   bite follows within seconds.
3. **What the pilots did was what Moss told them, and it killed them.** "Back away, quietly" at 0.8–0.9 m/s
   (qwen3.8 s1: "my death was my own tactical error, retreating at 0.8 m/s from a 4 m/s hunter"; qwen4 s2: "I was
   easing away exactly as Moss said, and it still got me"). Decoys thrown in the window were followed by a bite within
   15 s in three dives (deepseek s2, glm s2, qwen4 s1). The pilots read the decoys as useless.
4. **Three bites end a dive, and a hull of 1 % ends it on any bump** (qwen4 s1 died to a 1.2 m/s scrape on its way
   home, 200 s after its third bite).

In these dives the Listener feeds in all but name: once it has bitten, the sub's own life support brings it back,
and there is no escape tool that works at the sub's speed. The scrubber can be switched off (`scrubber: false`). No
pilot connected the scrubber to the bites, because nothing tells them it is loud.

## Harness gaps

1. **A pilot can override the operator's seed.** `start_session` takes a `seed` argument and pinger-mcp honours it
   over `--seed`. deepseek s1 asked for 42 and flew a different cave. When `--seed`/`--sector` are given, pinger-mcp
   should refuse a different seed, or ignore it and say so.
2. `hold` and `wait_until` stop on every recurring cue (the breathing, a decoy's clicks, a recorder's beacon), so
   pilots switched to blind `step` and lost the early warnings these tools exist for.

## Pilot problems (not the game's)

- deepseek-v4-pro quit two dives with 25–35 % oxygen and a hull of 86–94 %, writing its report while the sub was
  still in the water. Neither the game nor the harness ended them.
- Most of the scrapes were the pilots' own speed into a wall they had just pinged; several said so.

## Candidates for the lead

In order of how much they would change the dives above. None is decided here.
1. **Make the bite survivable as the intent says:** a longer or speed-aware window after the bite, the warning knock
   *before* the first bite, or life support that does not count as "heard" in the window.
2. **Give sector 0 a threat:** in all four dives nothing came for the sub, and the commute was the dullest part.
3. **Name the objective in the legs** ("leg 7, to a recorder" from the start of a run, not only on the last leg), so
   the commute becomes anticipation.
4. **Say what the scrubber, the layer and the decoys do** in the briefing or in Moss's lines (the scrubber is loud,
   the layer cuts comms, decoys sink).
5. **Say why the arm stopped** ("drifted out of reach").
6. Harness: pin the seed; let `hold` ignore cues it has already reported.
