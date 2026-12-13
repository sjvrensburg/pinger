# Playtest report template (vertical slice gate, P6-08)

Copy this file to `docs/playtests/vs-01.md` and fill it in after running the sessions of
[`protocol.md`](protocol.md). Quote testers by id (T01) only. Raw data stays in
`out/playtests/vs-01/` (local, not committed). Delete this paragraph.

# VS-01: vertical slice playtest

**Dates:** … · **Moderators:** … · **Build:** `<sha>` (release, windowed, GPU wave backend) ·
**Machine:** … (GPU, OS, headphones) · **Seeds:** A = …, B = … · **Sound speeds:** 90 / 60 m/s ·
**Testers:** N booked, N complete

## Summary
One paragraph: the decision (Go / Iterate / Rethink), the scores of C1–C4, and the one or two findings that
drove the decision.

| Criterion | Score | Evidence in one line |
|---|---|---|
| C1 navigation (lost in ≤ ~20 % of rooms) | pass / partial / fail | |
| C2 going quiet on an unfamiliar signature | pass / partial / fail | |
| C3 thermocline drop feels emergent | pass / partial / fail | |
| C4 sonar described in visual and auditory terms | pass / partial / fail | |

## Sessions

| Tester | Date | Dive 1 (seed, speed) | Dive 2 (seed, speed) | Input | CRT settings | Outcomes (dive 1 / dive 2) | Lost rooms (dive 1 / dive 2) | Incidents (crash, discomfort, coaching log) |
|---|---|---|---|---|---|---|---|---|
| T01 | | A, 90 | B, 60 | keyboard | default | extracted 3/3 / lost (Listener) | 1/7 / 2/6 | |

Background (part G) in brief: gaming frequency, horror or simulator experience, headphone habit.

## C1 · Navigation
* **Telemetry:** `lost_rooms.share` per tester and dive; the lost chambers and their reasons
  (stale re-entries or dwell); pings by kind; impacts. The pooled share across all scored dives.
* **Questionnaire:** C1-L1 to C1-L4 (median, range; L4 reversed); notable answers to C1-O1 and C1-O2.
* **Heatmaps:** the dive-1 overview of each tester (`diveNN_overview.png`), referenced by path under
  `out/playtests/vs-01/`; copy one or two telling ones next to this report if they are small.
* **Per tester:** meets / partly / misses / no evidence, with the reason.
* **Score and why:**

## C2 · Going quiet
* **Per tester and threat cue:** the cue (`latcher.scrape` / `listener.presence`), its onset, the time
  to the first quieting change, the time to thrusters and scrubber off, any pings in the first 5 s, and whether
  the creature was really investigating or hunting (oracle). Dive 2 reported separately.
* **Questionnaire:** C2-L1 to C2-L3; quotes from C2-O1.
* **Per tester:** meets / partly / misses / no evidence.
* **Score and why:** (at most Partial if fewer than 3 testers heard a threat cue)

## C3 · The thermocline drop
* **Episodes:** for each downward crossing while the Listener was investigating or hunting: tester,
  dive, time, flood or trim before it, systems state, and whether the Listener lost interest (shake) or
  attacked.
* **Questionnaire:** C3-L1 to C3-L4; where the idea came from (C3-O1), in the tester's words.
* **Per tester:** meets / partly / misses / no evidence.
* **Score and why:**

## C4 · Visual and auditory terms
* **Coding:** per tester, the V, A and VA counts (spontaneous only), and the agreement between the two
  coders before discussion (%).
* **Quotes:** the best V and A quotes (by tester id).
* **Context:** C4-L1 and C4-L2 (not scored).
* **Per tester:** meets / partly / misses.
* **Score and why:**

## Sound speed A/B (ADR 0004)
* Part D answers: which dive was easier to navigate and which was tenser, by speed (counts), and the
  differences noticed in D1 (did anyone notice the speed?).
* Telemetry by speed: lost-rooms share, time to the first recorder, pings per minute, deaths.
* The order effect (dive 1 against dive 2), since order and speed are counterbalanced.
* **Recommendation:** keep 90 m/s, or change it (to what, and why).

## Humans, bots and agents
| Metric | Humans (seeds A, B) | Bots (P6-10, per agent) | LLM agents (P6-11) | Agree? |
|---|---|---|---|---|
| % of rooms lost | | | | |
| Time from first threat cue to systems-off | | | | |
| Thermocline-drop success rate | | | | |
| Completion rate, causes of death | | | | |
| Pings by kind per minute | | | | |
| C4 coding (LLM notes, not scored) | | n/a | | |

Where they disagree, say what it suggests (for example, the bots' rules know something the screen
does not show, or the humans lack a cue the agents get). Agents cannot judge tension or fear: C2, C3
and C4 are scored from humans only.

## Other findings
Confusions, bugs, comfort issues (photosensitivity settings used, discomfort), controls problems, notable
moments. Give each one a severity (blocker / major / minor) and the testers who hit it.

## Decision
**Go / Iterate / Rethink**, and why.

* **Iterate:** the specific fixes to make before re-testing, as task rows.
* **Rethink:** which core mechanic is not working, and the GDD sections to revise.
* **Go:** the phase 7–12 breakdown of `docs/plan/roadmap-post-slice.md` follows in the plan.

## Deviations from the protocol
Anything run differently from `protocol.md` (fewer testers, other seeds, a coaching slip, a crash), and how
it affects the scores.
