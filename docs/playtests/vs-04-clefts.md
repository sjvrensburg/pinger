# Fourth LLM playtest round: can a primed pilot use a cleft? (2027-01-01)

The lead asked for LLM pilots who know beforehand that a cleft (Q353) is a way out of the Listener's reach. Each
pilot got [a text](llm-tip-clefts.md) from "another pilot, over a drink", between the usual prompt and the guide: what
a cleft is, that the Listener does not fit, how one looks on the sonar. The game itself says none of this.

Four models (qwen4-max, qwen3.8-max, glm-5.4, deepseek-v4.1-flash-1017), two caves each: the first sectors of
campaigns 8 (25 clefts) and 10 (23 clefts). The pilots could ask for a picture. Every recording re-runs without
divergence.

## Three rounds, one of which counts

| round | rules | what the pilots could see of a ping |
|---|---|---|
| a | Q353, the old Listener | only what was left of the picture when the wait was over: the glow is gone in 3 s |
| b (stopped) | Q354 | a line with the outline, but a fault in it: where a ping reached no wall it read the edge of the sub's own glow, "6 m". An opening looked like rock beside the hull |
| **c** | Q354 | the same line, mended (`THE PING DREW`): on real frames the three cleft mouths tried stand out, as in `290:28 300:24` with 10 to 12 m on both sides |

So in round a the tool hid what a player at the screen sees, and round b was stopped after three dives.
Someone at the screen sees clefts well, as thin crooked arms after a ping, best after a sweep.

## The dives

`lit`: pings that reached the mouth of a cleft. `near`: how far the nearest mouth was 10 s before each bite, metres.

| dive | round a | round c | recorders (c) | bites (c) | near | pings / lit | in a cleft |
|---|---|---|---|---|---|---|---|
| deepseek-v4.1-flash-1017 s1 | lost, 1/3 | **lost** at 207 s | 0/3 | 3 | 13, 20, 44 | 11 / 1 | no |
| deepseek-v4.1-flash-1017 s2 | lost, 1/3 | **lost** at 529 s | 1/3 | 2 | 49, 58 | 12 / 1 | 5 s, not past the bend |
| glm-5.4 s1 | lost, 1/3 | **home** | 3/3 | 0 | – | 47 / 3 | no |
| glm-5.4 s2 | home | **home** | 3/3 | 2 | 38, 35 | 37 / 3 | 4 s, by chance |
| qwen3.8-max s1 | lost, 3/3 aboard | **lost** at 516 s | 1/3 | 3 | 44, 29, 29 | 15 / 7 | no |
| qwen3.8-max s2 | home | **home** † | 3/3 | 0 | – | 29 / 5 | no |
| qwen4-max s1 | lost, 1/3 | **lost** at 225 s | 0/3 | 3 | 32, 34, 38 | 6 / 1 | no |
| qwen4-max s2 | home | **home** | 3/3 | 0 | – | 17 / 6 | 20 s, without knowing it |

† The provider's content filter cut this pilot off after 17 turns; the row is a second attempt.
The filter also refused this pilot's interview, so there are seven interviews for round c.

Home: three of eight in round a, four of eight in round c.

The outcomes of rounds a and c are not a measure of the mended Listener: pilots differ more from dive to dive than the
rules do. The bots are (Q354 in the [open questions](../design/open-questions.md)).

## What came out

1. **Nobody used a cleft to get away from the Listener**, in either round, though all of them had been told how.
   Most said why in the interview, and it is the same story:
   - *They had none when they needed one.* A pilot starts to look for a cleft when the knocking starts, and looking
     means a ping, which is what they least want to do then. Before that they ping to find the way, and few pings
     reach a mouth (1 to 7 in a dive).
   - *They were not sure.* "I could never tell whether it was a cleft arm or a passage mouth" (qwen4-max s1, and
     four others in other words). glm-5.4 s2 recognised one, at 6 % hull, and did not go back to it.
   - *It was far for a sub that must be quiet.* The nearest mouth was 13 to 58 m off: 5 to 20 s at full
     speed, and a minute at the crawl.
2. **One took a dead end for a cleft and died in it** (deepseek s2): open enough for the Listener to come in.
3. **What got pilots away instead:** up or down through the thermocline (qwen4-max s2), up a shaft (glm-5.4 s2), a
   decoy and distance.
4. **The creaking hull (Q352).** Moss does not explain it, on purpose. Eleven pilots of the two rounds noticed it. Four, all in
   round a, worked out unaided that the Listener may hear it too ("it's *my own noise*, so it undercut my belief
   that standing still made me quiet"). Seven took it for damage or mood. One of those, qwen3.8-max s1, lay with everything off at
   17 % hull; a creak brought the Listener to look at 501 s and the next one to bite at 516 s. Its verdict: "the
   game taught me silence saves you, then killed me for it."
   These pilots read `hull_creak 57 dB` in a list and do not hear it; a player with headphones may do better or worse.
5. **Ratings:** tension 6 to 10, excitement 7 to 9, frustration 4 to 8. All would dive again.

## What the pilots asked for

Hints that do not explain: a cleft that sounds different (a hollow or double echo), a mark left where a ping showed one,
the Listener seen or heard to stop at a mouth, one remark by Moss that Hannah used to slip into the walls.
None of this is built; it is the lead's call.

## What this does not show

A language model reads the outline as numbers, or as a still picture when it asks for one. It does not watch a ping
run along a wall. Whether a person finds the clefts has to come from a person.
