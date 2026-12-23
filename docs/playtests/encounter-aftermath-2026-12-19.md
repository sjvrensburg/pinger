# P6-14: encounter aftermath and escape strategies

## Scope and baseline

Requested after the P6-13 polish pass was merged to `main` (`d846247`). Work is
on `p6/P6-14-encounter-aftermath`. The approved graphics, geometry, creature hearing,
strike damage, grace windows and resource budgets are unchanged.

Previously the Listener held still for 6 seconds ±25% after giving up, then
returned to patrol/home. The new optional aftermath uses only its remembered
sound estimate and its own position:

1. Listen silently for **7.2–16.8 seconds**, drawn deterministically on entry.
2. Make a **1.2 m/s** probe for at most **14 seconds**, toward a seeded point
   near the old estimate and no farther than **18 m** from its current position.
3. Listen for **5 seconds**, then return to patrol/home even if blocked.

Normal navigation and collision govern the probe. The existing body-movement
sound passes through the real ledger, masking and thermoclines. There is no
special search cue, danger meter or all-clear. Fresh noise can interrupt the
search; early silence still makes the hull uninteresting. The post-strike grace
remains 25/21/18 seconds. Prey feeding and the lost-prey linger are unchanged.
`listener.brain.aftermath: None` restores the old behaviour.

## Experiment

The campaign matrix crosses launch seeds **1–8** with normal/sparing sonar and
clatter off/on: **32 campaigns per build**. Each gets three dive attempts; losses
consume attempts. The fair navigator uses the cockpit's observations, spends
real charges on heard warnings, and has no map injection or oracle access.
The same pilot binary and immutable tuning snapshots are used for both builds.
Every included campaign is replayed with checksums and telemetry. Failed campaigns
are retained. Completion means all nine recorders extracted without needing a
fourth attempt; it does not mean every incomplete seed is unwinnable by a human.

Both cadences use the existing quiet-on-presence and leave-on-warning reactions.
Normal sonar refreshes fixes halfway along a leg and also looks into unknown
water. Sparing sonar refreshes at three quarters, accepts fixes up to 120 seconds
old instead of 60, and omits look-only pings. Clatter variants add a charge on a
heard warning, at least 30 seconds apart and only while the real rack has stock.
The pilot was not retuned for aftermath, so the comparison includes the cost of
reacting to its renewed movement with the existing escape policy.

Artifacts: `out/aftermath-2026-12-19/{baseline,candidate}-matrix/`, containing
binary/tuning manifests, per-run outcomes, recordings, telemetry and verification
logs. The script refuses to resume a directory with a changed snapshot.

Reproduce a matrix from the repository root:

```bash
cargo build --release -p pinger
cargo build --release -p pinger_playtest --example campaign
python3 scripts/playtest-escape-strategies.py \
  --game target/release/pinger --tuning assets/tuning \
  --out out/escape-matrix --jobs 8
```

Use isolated binaries and tuning directories when comparing builds. A saved
outcome alone is insufficient: the matrix includes only checksum-verified runs.

Seed 6 exercises the existing fallback map when generation exhausts its candidates.
The first reporter assumed every sector had a generated-content hash and rejected
these summaries after successful replay. It now records the sector kind and a null
hash for fallback maps. Those summaries were rebuilt from completed `replay=ok`
logs and checksum-matched telemetry; their losses remain in the outcome counts.

## Results and decision

All **64 campaigns / 192 dives** were verified, covering **42.4 simulated dive
hours**. The baseline matched **76,748/76,748** checkpoints; the candidate matched
**76,016/76,016**. There are no excluded campaigns or replay divergences. Both
builds reach the same 22 generated sector identities with matching content hashes,
plus the same fallback sector. Only `fauna.ron` differs between tuning snapshots.

| Strategy | Campaigns, before → after | Dives extracted, before → after | Charges, before → after |
|---|---:|---:|---:|
| Normal sonar | 4/8 → 4/8 | 16/24 → 18/24 | 0 → 0 |
| Normal + clatter | 6/8 → 5/8 | 21/24 → 20/24 | 17 → 20 |
| Sparing sonar | 3/8 → 3/8 | 17/24 → 16/24 | 0 → 0 |
| Sparing + clatter | 4/8 → 6/8 | 18/24 → 19/24 | 23 → 21 |
| **Total** | **17/32 → 18/32** | **72/96 → 73/96** | **40 → 41** |

Losses change from **19 Listener / 3 oxygen / 2 hull** to **18 / 4 / 1**. Among
extracted dives, median oxygen remaining is 35.0% → 34.6% and median hull is
82.8% → 82.8%. These are different surviving subsets, not paired resource gains.
Successful exits below 10% oxygen rise from **6/72 to 9/73**; exits below 50% hull
rise from **10/72 to 15/73**. Escape remains costly despite similar completion.

The paired changes explain why one successful route is insufficient for balance:

- Sparing + clatter gains seeds 1 and 3; both still fail without clatter.
- Seed 4 loses normal + clatter completion but gains sparing completion. Sparing
  + clatter also completes there without throwing a charge.
- Seed 8 loses sparing completion. Both candidate sparing variants exhaust oxygen
  on their first attempt, extract on the second, and lose the third to the Listener.
- No policy completes fallback seed 6 within three attempts in either build.

**Keep the default.** It adds a bounded, uncertain departure while preserving
quiet escape and useful diversion. This matrix does not show a general increase
in difficulty: aggregate completion barely changes, and the preferred tactic
depends on the route. Eight paired seeds with one navigator are a regression
sample, not an estimate of human win rates or proof that every layout is fair.

## Regression coverage

`scripts/check.sh` passes: **1478 tests**, zero failures, 79 intentionally ignored,
plus formatting, both Clippy configurations and spelling. The separate clatter
sweep below is additional to that gate. No renderer or shader changed in P6-14.

Pure tests check the seeded pause/probe sequence, bounded displacement and time,
withdrawal when blocked, fresh-sound re-engagement and invalid tuning rejection.
Headless command scenarios use actual sonar and machinery: the quiet player
hears a pause, renewed movement and another pause, survives, and reproduces the
same recording. Restarting machinery during the pause re-engages the Listener.
Existing strike-grace, prey, collision and thermocline tests remain applicable.
Two scenario deadlines now derive from the configured aftermath duration, rather
than the old six-second linger. Their assertions also cover rock avoidance and
ignoring a silently relocated sub throughout the new probe.

The first full gate exposed an old clatter assertion: the Listener had to be
farther from the hull at exactly 75 seconds than when it first heard the charge.
The longer aftermath changes that endpoint. In the three smoke scenarios the
charge still redirects the target and keeps it at least 15.6/22.3/18.8 m away,
while each no-charge control comes within 12 m. The assertion now checks target
diversion, no hit, **clearance from the first heard click to the end of the
75-second scenario**, and eventual loss of interest. It retains the 12 m encounter
boundary and the 50-seed gate's 80%
threshold; a delayed return home alone no longer counts as a failed diversion.
The expanded **50 decoy + 50 control** sweep passes: diversion preserves clearance
in **49/50**, and the no-charge control reaches the hull in **50/50**. These are
constructed encounters, not campaign survival rates; quiet hull contact is not
itself a strike. The constructed test aims the throw toward the Listener's flank;
the campaign wrapper throws along the navigator's current heading on a warning.
It does not optimise decoy placement, so these success rates are not interchangeable.

A pre-change encounter replay also runs on the new binary with its old recorded
tuning and matching checksums, exercising the disabled aftermath path.
All **70/70** checkpoints match.

Human testing is still needed to judge suspense and whether the quiet recheck
is recognisable through headphones. The automated results measure counterplay
and reproducibility, not fear.
