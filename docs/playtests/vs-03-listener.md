# Third LLM playtest round: the Listener after Q316/Q317 (2026-12-22)

The same four models and the same two caves as the second and third sectors of
[vs-02](vs-02-caves.md): campaign 8, sector 1 (halls) and campaign 10, sector 2 (shelves). One dive per model and
cave, text only, with `--pin-seed`. The rules are at `6eb7ca2`:
- the Listener knocks before it bites, and holds off until the sub is clear (Q316);
- its warnings vary from one to the next (Q317);
- decoys draw a Listener that is holding off.

The interview questions are the same as vs-02's. The dives, the replays and the answers are in
`out/playtests/vs-03-listener/` (not in git). Every recording re-runs without divergence. One dive left no recording
(below).

| dive | vs-02 | vs-03 | recorders | game time | O2, lowest | hull at the end | bites | knocks heard |
|---|---|---|---|---|---|---|---|---|
| glm-5.4 s1 | home, 2/3 | **lost, Listener** | 2/3 | 14:15 | 29 % | 0 % | 3 | 5 |
| qwen4-max s1 | lost | **home**, contract short | 2/3 | 15:38 | 22 % | 81 % | 0 | 1 |
| qwen3.8-max s1 | lost | **timed out** † | 2/3 | 9:10+ | – | – | – | – |
| deepseek-v4-pro s1 | quit (another cave) | **abandoned** | 1/3 | 7:41 | 62 % | 99 % | 0 | 0 |
| glm-5.4 s2 | lost | **lost, Listener** | 2/3 | 10:05 | 50 % | 0 % | 3 | 6 |
| qwen4-max s2 | lost | **home**, contract short | 2/3 | 14:05 | 30 % | 92 % | 0 | 5 |
| qwen3.8-max s2 | lost | **home**, contract short | 2/3 | 16:11 | 19 % | 88 % | 0 | 1 |
| deepseek-v4-pro s2 | lost | **lost, Listener** | 1/3 | 5:17 | 74 % | 0 % | 4 | 5 |

† The conversation hit the 75-minute limit while the pilot was still flying, so the session never ended and left no
recording. Its last screen text in the stream: 9:10, hull 100 %, 2/3 recorders. Its interview describes two
rams, a hull of 9 % and a dash home on 4 % oxygen. None of that can be checked against a replay, so it is not
counted.

Counted over the seven dives with a recording:
- **Home:** three (one in vs-02 on these seven).
- **Lost:** three, all to the Listener (five in vs-02).
- **Abandoned:** one.
- **Bites:** 10 in all (17 in vs-02 on the same seven), every one in the three lost dives. No dive that got home
  was bitten.

These are seven dives, and pilots differ from one dive to the next as much as the rules do. So this shows the
direction, not the size.

## What changed for the pilots

- **Every first bite now comes after a knock.** In the three lost dives, the first bite came 8–53 s after the first
  knock was heard. In vs-02 the knock came only after the first bite. Three pilots named the knock as the peak of
  tension (qwen4-max s2: "Peak was the first hollow knocks … with Moss cutting in"; deepseek s2; glm s1).
- **Backing off works when the pilot does it.** qwen4-max s2 heard five knocks and was never bitten.
- **Decoys draw the Listener again.** Three pilots threw one while it was holding off (glm s1, glm s2, deepseek s2).
  It went for the charge each time.

## What still kills them (the bite chains)

| dive | knock → bite | what ended the warning or kept it close |
|---|---|---|
| glm-5.4 s1 | 685 → 693 s | a tick ping sent at 684 s reached it after the knock and ended the warning; thrusters started the hunt 1 s later |
| | 696 → 717 s | a decoy thrown beside the sub at 696 s: it went for the charge, which lay next to the sub, and was there when the warning ended |
| glm-5.4 s2 | 150 → 159 s | a tick ping 2 s after the knock ended the warning |
| | 280 → 337 s | a decoy beside the sub again; the sub stayed within reach for the whole warning (52 s) |
| deepseek s2 | 228 → 232 s | a tick ping in the same second as the knock ended the warning |
| | 235 → 271 s, 274 → 279 s | the sub stayed beside it; tick pings at 266 s and 275 s |

1. **A ping ends the warning with no time to react** (Q238's rule). In three of the six chains, a tick ping sent
   just before the knock, with it, or within 2 s after it ended the warning at once. A pilot cannot have heard the
   knock by then. Pilots ping to navigate: Moss's legs only update on a ping. Two said so: "being told 'don't
   ping' when a quiet tick was the only way to get a fix and legs" (glm s1), and "'DON'T PING' from Moss while legs
   only update *by* pinging — a direct contradiction at the worst moment" (qwen3.8-max s1).
2. **A decoy thrown beside the sub brings the Listener to the sub.** The lure works as built, but a charge thrown
   while the Listener is already beside the sub lands where the sub is. glm s2: "The decoy only throws along the
   heading, so my last one landed on my escape route."
3. **Pilots who stay close are bitten, as designed.** But they do not know they must leave. Silent running caps them
   at about 0.9 m/s. glm s1: "the 'quiet' option and the 'survive' option were mutually exclusive, and that's what
   killed me".

## Judgement against vs-02

- **Fairer:** every bite was announced, and no pilot who got home was bitten. Some pilots still called the
  bites unexplained ("three rams with no discernible cause", glm s2). They did not know that their own ping, sent
  just after the knock, was what set it off.
- **Still tense:** tension 6–9 (median 8), as in vs-02. The knock is now named as a peak. One pilot found it
  flat: qwen3.8-max s2, tension 6, "the chittering thing that followed me for 200 s at 90 dB turned out to do
  nothing at all".
- **Not too easy for these pilots:** three of seven died. The bot's 36 of 40 (Q316) does not carry over, because
  the bot never pings into a knock.
- **The same complaints as vs-02:** the legs flip and do not name the recorder; a scope colour that nobody can name;
  scrapes; air learnt too late. Two new or sharper ones:
  - the air budget wanted as a number (glm s2, qwen3.8-max s2, qwen4-max s1);
  - the chatterers mistaken for the threat. qwen4-max s1 threw three decoys at them ("Decoys did nothing on the
    chittering predators").

## Harness

- `--pin-seed` worked: every dive flew its intended cave.
- The 75-minute limit cut off qwen3.8-max s1 in flight. The limit should end the session first, so that the
  recording is written.
- `hold` still stops on every recurring cue (qwen4-max s2: "every decoy click interrupted my holds").
- deepseek-v4-pro abandoned a dive again, with 99 % hull and 62 % oxygen (a pilot problem).

## Candidates for the lead

1. **A short grace after the knock, in which a ping does not end the warning** (for example 3 s), so a ping already
   on its way, or sent before the pilot can have heard the knock, does not count as answering back.
2. **The ping rule and the legs pull against each other:** a quiet way to refresh Moss's legs without a ping, or a
   gentler ping rule (only a sweep ends the warning, not a tick).
3. Say in the briefing or through Moss that **a knock means leave, at speed if need be**.
