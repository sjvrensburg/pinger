# First LLM playtest round (P6-11, 2026-12-21)

Pilot: GLM-5.3 (text only), fresh for each dive, told only the player guide (`llm-protocol.md`). Game rules as of
`6095266`, shipped tunables, 90 m/s. Two variants: the test sector (seed 0) and the generated sector of seed 18, the
same seeds as the earlier playthroughs of the day (`out/playtest-2026-12-21`), whose review started this work. Dives
and replays: `out/playtests/vs-01-agents/` (not in git). Every replay re-runs without divergence.

| dive | end | recorders | game time | oxygen, lowest | hull | impacts | pings | tool calls |
|---|---|---|---|---|---|---|---|---|
| gen18-1 | extracted, contract short | 1/3 | 19:30 | 3 % | 78 % | 43 | 41 | 236 |
| gen18-2 | extracted, contract short | 2/3 | 17:42 | 11 % | 98 % | 13 | 24 | 167 |
| gen18-3 | extracted, contract short | 2/3 | 17:32 | 12 % | 98 % | 14 | 44 | 206 |
| test-2 | lost, Listener | 2/3 | 10:55 | 45 % | 0 % | 8 | 29 | 172 |
| test-3 | lost, oxygen | 2/3 | 20:00 | 0 % | 78 % | 30 | 71 | 312 |
| test-4 | extracted, contract short | 2/3 | 19:03 | 5 % | 90 % | 25 | 63 | 291 |

`test-1` does not count: the pilot asked for the scope's picture, which its provider does not take, and the
conversation ended after 91 s. `--text-only` prevents that; `test-4` replaces it.

**Against the earlier playthroughs.** There the pilot of the test sector, without a chart, got no recorder in 520 s and
gave the reason: nothing told it where to go. Its MCP text had no guidance line. With the line every finished dive
found at least one recorder and most found two. The number of dives is small and more than one thing changed (guidance,
the arm's event, `turn_to`, the whole guide), so this shows that the gap mattered, not how much each part did.

## Harness gaps

Found by the review of the earlier dives and closed before this round: no guidance in the text, the arm's result
visible for 2 s only, events that named sounds differently from the HEARD line, only the extremes of the look-ahead,
no way to turn to a heading, and half the player guide cut off by the client.

Found by this round and closed after it, so **these dives were flown with them**:

- The look-ahead profile ran on past the wall that closes the way, and read as open water. Named in gen18-1, test-2,
  test-3 and test-4, and behind several of their hits.
- "25 m below it" in the guidance was read the wrong way round (test-2).
- Images killed the conversation of a model that takes none (test-1).

## What the game did not tell them

1. **Moss's warning about the Listener was skipped when it mattered** (test-2). The Listener struck at 574 s and knocked
   its warning at 577 s and 605 s, both heard "above"; the line is skipped for warnings from above. It struck again at
   602 s and 655 s. Moss said "THAT'S ITS WARNING. BACK AWAY, QUIETLY. DON'T PING." at 659 s, four seconds after the
   dive was lost. The pilot: "That single sentence, said once earlier, would likely have saved the dive." The lead's
   third dive had the same (Q307).
2. **"GOT YOU ON THE LINE" comes when docking starts, five seconds before it holds** (test-3). Oxygen ran out 1.6 s after
   the line and the dive was lost at the buoy (Q313).
3. **Air is the binding constraint, and it is learnt too late.** No finished dive met the contract; five ended at 12 %
   oxygen or less. All four pilots who came home had been turned back by Moss before the third recorder. Three
   asked for an earlier or clearer sense of how long the air lasts (gen18-1, test-3, test-4).
4. **Nobody could tell what green and amber mean on the scope** (named in five of six reports). Part of this is the text:
   it reduces the picture to distances per sector. But the guide says no more than a human is told (Q314).
5. **The buoy's beacon was taken for a creature** (gen18-2, gen18-3). gen18-2 threw two of its three decoys at it. Moss
   gives the buoy a bearing and never says that it pings.
6. **Docking with the arm surprises** a pilot who is short of the contract (gen18-1, gen18-2): the prompt shows only at the
   buoy, with the air nearly gone.
7. The passive sweep's faint dots meant nothing to three of them. test-4 worked out that they are nearby rock and called
   them "the single most useful instrument once I trusted it, and the least explained".
8. **The test sector's third recorder lies below the hull's rated depth** (3182 m against 3150 m), and Moss's legs lead
   there without a word about it. test-3 and test-4 both stopped to ask whether it was a trap or a fault.

## Claims that did not hold

- "The arm fails while you are still moving" (gen18-2, gen18-3, test-4): for a recorder, speed does not matter to it. A lever off zero, another
  action or drifting past 6 m cancels it. The prompt says only ARM CANCELLED, so the wrong rule is easy to learn.
  Docking is different: there the sub must be slower than 0.3 m/s for five seconds.
- "A creature with a loud high ping hunted me" (gen18-2): it was the buoy, as the pilot suspected at the end.
- "Rock closes the way" contradicts the profile: it does not. The way is judged at the depth of the ping.

## Triage

| Finding | Goes to |
|---|---|
| Warning skipped from above | Q307: decided and fixed the same day |
| The line before the dock holds | Q313, decided and fixed 2026-12-21: a dock that has begun saves the pilot |
| Scope colours unexplained | Q314, decided and done 2026-12-21: a briefing line, and Moss says it once a dive |
| Air, the buoy's ping, the arm at the buoy, the recorder below the rating | the tuning list ("Next up" item 5 of phase 6) and the briefing text |
| Harness gaps | closed; the next round checks them |

The local decision models of the same day (Clef-2, Qwen4) are a different case: they read the raw protocol, which always
held the guidance, and their recordings still replay after the Latcher fix (Q309). The gaps above do not explain them.
