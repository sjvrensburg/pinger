# Phase 4: Procedural 2.5D band & validation (GDD M4)

Goal: from one seed, generate a sector band (vertical slice: 6–8 chambers over
200 m, with loops, chimneys and one thermocline) that is deterministic,
navigable and acoustically readable. Reject the seeds that are not.

Can start once P2-01/P2-04 (storage) exist. P4-07 needs P1-02 (CPU FDTD).

**Agent gate (ADR 0008):** an oracle `completionist` bot recovers all three recorders and extracts on ≥ 95 %
of accepted seeds (P4-11), so no accepted seed is unwinnable. `waypoint_pilot` (fair channel) completes ≥ 50 %.

**Phase target (≥ 70 % of seeds accepted; deterministic; ≤ 10 s), P4-08 batch, 2026-12-13:** **met.**
`trenchgen --seed 0 --batch 200` accepts **181 of 200 seeds (90.5 %)** with the tuned defaults; rejected: 12 for a
readability dead zone, 5 for readability coverage, 2 for recorder spacing. A band generates in 0.22–0.37 s (the
readability check 0.02 s of it) on the dev box; the 200-seed batch takes 59 s. Identical on one thread and on the
default pool, pinned by snapshots (P4-09). Thresholds and distributions: open questions Q97–Q100.

**Agent gate, P4-11 batch, 2026-12-13:** **met for the generator (creature-free); not met with the creatures on.**
`trenchgen --seed 0 --batch 100 --playability --no-creatures`: the oracle `completionist` recovers all three recorders
and extracts on **98 of 98 accepted seeds (100 %)** (rejected: 19, 38), in 531–1217 game s with ≥ 70 % battery and
≥ 75 % O2 left; the batch takes **3 min 5 s** wall (16 dives at once). No accepted seed is unwinnable: no generator
bugs to file. With the generated creatures on (`trenchgen --seed 0 --batch 100 --playability`, 6 min 2 s) it completes
**21 of 98 (21.4 %)**: 56 Listener strikes, 11 stalls, 5 one-hour timeouts, 4 accidental docks with 1/3 recorders
(seeds 6, 37, 76, 93), 1 CO2 blackout (seed 69). Those are stealth and balance findings, not generator bugs: open question Q134 (which
rate the gate counts) and Q133 (how the bot plays). `waypoint_pilot` on generated seeds was not measured.

**P4-12 batch (placement vs the objectives), 2026-12-13.** Recorders now sit ≥ 6 m above the 3150 m depth rating
and never down a shaft under their chamber; the Listener's patrol keeps out of the buoy's chamber and off at least one
recorder chamber, preferably ≥ 100 m (nav path) from the buoy, with a level (chimney-free) patrol as the last fallback
(open questions Q160, Q161). `trenchgen --seed 0 --batch 200` accepts **151 of 200 (75.5 %)** (was 198/200 after
the silt fix): rejected 27 for the depth rating (`RecorderDepth`), 20 for the patrol against the objectives
(`PatrolObjectives`: the only chimney is the thermocline chimney and the buoy sits in one of its two chambers), 2 for
recorder spacing; 0 for readability. Creature-free (`--playability --no-creatures`): **70 of 70 (100 %)**, 2 min 22 s
wall, gate **met**. With creatures on (`--playability`, 3 min 57 s wall): **15 of 70 (21.4 %)**, the same rate as
before (21/98): 31 Listener strikes (17 before the first recorder), 9 stalls, 8 one-hour timeouts, 6 accidental
docks with 1/3 recorders, 1 CO2 blackout. Every accepted recorder now lies at 3144 m or shallower (no recovery creaks),
and 66 of 70 patrols keep ≥ 100 m from the buoy. **Why the rate did not move:** the Listener still sits on the sub's
way to the objectives. In 66 of 70 accepted seeds the shortest route from the spawn to at least one recorder passes
through a patrol chamber or patrol passage (the thermocline chimney is the patrol's chimney and the main way down to the
recorder below the thermocline); the 4 seeds where no route does all complete, against 11 of the other 66. A quiet
recorder chamber does not help when the way to it crosses the patrol (all 3 recorders off the patrol: 4 of 11
complete), and two-chamber out-and-back patrols on that chimney fare worst (5 of 38 complete). Placement can only move
the problem so far (Q162: keep the patrol off the sub's routes, a second chimney); the rest is the bot's stealth (it
knows no rock and no Listener route, Q133) and creature balance, judged in P6-08 and by the fair bots (P6-10).

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P4-01 | Generator config, RNG streams, `GeneratedSector` output type | P2-01 | C | done (9eae2af) |
| P4-02 | Macro graph (petgraph): chambers, passages, chimneys, guaranteed loops | P4-01 | C | done (9eae2af) |
| P4-03 | Carving: SDF + noise + cellular automata into slices | P4-02 | C | done (96d3ffe) |
| P4-04 | Acoustic material pass | P4-03 | C | done (3f18cea) |
| P4-05 | Thermocline / SOFAR placement | P4-02 | C | done (96d3ffe) |
| P4-06 | Placement: spawn, recorders, extraction buoy, creature territories, nav graph | P4-03, P4-05 | C | done (3f18cea) |
| P4-07 | Headless readability check (CPU FDTD pings) | P4-04, P1-03 | B/C | done (3954d21) |
| P4-08 | `trenchgen` CLI: dumps, batch stats, tuning | P4-07 | C | done (3954d21) |
| P4-09 | Determinism & snapshot tests | P4-06 | C | done (3954d21) |
| P4-10 | In-game integration: async generation + loading screen | P4-06, P2-09 | A | done (7ffb0fc) |
| P4-11 | Playability check: oracle `completionist` bot over generated seeds | P4-10, P3-11, P6-02 | G | done (9478958) |
| P4-12 | Creature and recorder placement vs the objectives (Q134 follow-up) | P4-11 | D | done (cf202fb) |

---

### P4-01 · Config, RNG, output type
- **Paths:** `crates/pinger_procgen/src/{config,output}.rs`, add `rand`, `rand_chacha`, `petgraph`, `noise`, `rayon`
- **Spec:** `GenConfig` (serde/RON, `assets/tuning/procgen.ron`) holds the band depth range, chamber count, radii
  ranges, loop count and noise parameters. `generate(seed, sector_index, &GenConfig) -> Result<GeneratedSector, GenError>`.
  `GeneratedSector { volume, graph, placements, thermoclines, metrics }`. Each stage uses
  `stage_seed(campaign, sector, "<stage>")` with `ChaCha8Rng`.
- **Acceptance:** the pipeline skeleton compiles and returns an empty-but-valid sector. Every stage is a separate function.

### P4-02 · Macro graph
- **Spec:** Chambers are 3D points with radii, placed by Poisson-disc sampling in the band. Edges are a
  relative-neighbourhood graph or a Delaunay subset, plus extra edges until the graph is **2-edge-connected** on the
  main component (every chamber lies on a cycle, which gives flanking and escape routes). Some edges are marked
  *chimney* (mostly vertical, ≥ 15 m clearance). At least one chimney crosses every thermocline. The entry chamber is
  near the top of the band.
- **Acceptance (proptest over 256 seeds):** connected; no bridges on the main component; chamber count within config;
  ≥ 1 chimney per thermocline.

### P4-03 · Carving
- **Spec:** Build a signed distance from capsules along edges (radius tapered, perturbed with 3D noise) and
  ellipsoids for chambers. Write density = smoothstep(SDF) into slices. Apply 2–3 cellular-automata smoothing passes
  per slice, never closing main passages (protected by an SDF margin). Overhangs come from offsetting chamber
  ellipsoid centres between slices. Rayon over slices; the output must not depend on thread count.
- **Acceptance:** 3D flood fill from the entry reaches every chamber. Main passages and chimneys keep ≥ 15 m vertical /
  ≥ 8 m horizontal clearance. Carving a band takes ≤ 3 s in `--release`.

### P4-04 · Acoustic material pass
- **Spec:** Silt on floor cells with a low gradient (horizontal floors). Vents along 1–2 "fault lines" (noise-based
  curves) and only on walls. Metal wreckage near survey waypoints (as placements, small clusters). Everything else is
  rock. Proportions are tunable.
- **Acceptance:** proportions are within the configured ranges. Vents are never placed in the spawn chamber.

### P4-05 · Thermoclines / SOFAR
- **Spec:** For the vertical slice, one thermocline inside the band (energy loss 0.95–0.98), never inside a
  chamber's middle third (so the drop is a deliberate move). SOFAR channel: optional, off for the vertical slice
  (config flag). Constraint B8: every Listener patrol chamber has a thermocline within 40 m below its floor, or a chimney through one.
- **Acceptance:** the constraints hold across 256 seeds.

### P4-06 · Placement
- **Spec:** Spawn in the entry chamber. The extraction buoy sits near the upper thermocline. Three recorders go in
  distinct chambers with path distance ≥ 150 m between them and at least one below the thermocline. Latcher
  territory goes in a silt basin. The Listener patrol loop spans ≥ 3 chambers including a chimney. Also output a
  navigation graph (chamber nodes, passage edges with clearance) for creature steering (P3-04).
- **Acceptance:** every placement is reachable, and the constraints hold across 256 seeds.

### P4-07 · Headless readability check
- **Paths:** `crates/pinger_procgen/src/readability.rs`
- **Spec:** For each chamber: sample the slice at the chamber centre depth, then run a Sweep (4 headings) and a Pulse
  from the centre with the CPU solver (P1-02) on a cropped window, 2 m cells if needed for speed (document the scale
  factor). Metrics: **coverage** = fraction of chamber-boundary cells whose envelope exceeds the threshold;
  **clutter** = late reverberation energy over direct energy; **dead zones** = boundary arcs > 20 m never lit.
  Reject if any chamber falls outside the thresholds (`procgen.ron`).
- **Acceptance:** ≤ 6 s per band on the dev box (rayon over chambers). Metrics are reported in `GeneratedSector.metrics`.

### P4-08 · `trenchgen` CLI
- **Spec:** `trenchgen --seed N [--out dir] [--slices a..b] [--batch K] [--config path]`. Writes slice PNG images
  (material colours), ghost previews, `graph.dot`, `metrics.json`. Batch mode generates K seeds and prints the
  acceptance rate and the metric distributions. Use it to tune thresholds.
- **Acceptance:** the acceptance rate is ≥ 70 % with tuned defaults. The full batch of 100 runs in < 10 min.

### P4-09 · Determinism & snapshots
- **Spec:** `insta` snapshots of a hash (FNV over volume bytes + graph + placements) for 5 fixed seeds. The test runs
  generation with `RAYON_NUM_THREADS=1` and with the default thread count, and compares.
- **Acceptance:** stable across runs and thread counts. Changing the generator updates snapshots deliberately (reviewed).

### P4-10 · In-game integration
- **Spec:** A new dive generates the sector on `AsyncComputeTaskPool` with a CRT-styled loading screen
  ("CALIBRATING HYDROPHONE…"). On rejection, retry with `seed.derive("retry/<n>")` up to 8 times, then fall back
  to `test_sector`. `--seed N` CLI flag.
- **Acceptance:** the main thread never stalls more than 50 ms during generation.

### P4-11 · Playability check
- **Depends:** P4-10, P3-11, P6-02 (recorders and extraction must exist; until then, check reachability of placements only)
- **Paths:** `crates/pinger_bots/src/completionist.rs`, `pinger_procgen` (`trenchgen --playability`)
- **Spec:** `completionist` uses the oracle channel (nav graph and placements) to plan a route through every
  recorder to extraction. It flies it with sensible stealth and resource management. For each seed it reports:
  completed?, time, battery/O2 margins, the closest creature encounter, and the failure cause.
  `trenchgen --batch K --playability` runs it headless-cpu in parallel processes. Seeds that are unwinnable even
  for the oracle are a generator bug: file them with the seed.
- **Acceptance:** the phase gate above. A batch of 100 seeds takes < 30 min on the dev box.

### P4-12 · Creature and recorder placement vs the objectives
- **Depends:** P4-11 (decided by the user, Q134, 2026-12-13)
- **Paths:** `pinger_procgen` placement (`place.rs` / its tunables in `assets/tuning/procgen.ron`), `pinger_fauna` patrol setup if needed
- **Spec:** keep the Listener's patrol route away from the extraction buoy's chamber and from at least one recorder
  chamber (a quiet objective per sector); place recorders above the vessel's depth rating (with a tunable margin), so a
  recovery does not make the hull creak by itself. Seeds that cannot meet the rules are rejected like other
  placement failures. Then re-run `trenchgen --batch 100 --playability` with creatures on and record the rate next to
  P4-11's (21/98 before).
- **Acceptance:** creature-free completion stays ≥ 95 %; the acceptance rate stays ≥ 70 %; the creature-on rate is
  recorded (no fixed bar: difficulty is judged in the P6-08 playtests and by the fair bots in P6-10); insta snapshots
  re-blessed with the reason.
