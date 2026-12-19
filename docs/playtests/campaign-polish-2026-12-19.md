# P6-13: campaign balance and polish, 2026-12-19

## Scope and recovery

Unattended campaign playtesting, encounter and resource balance, cockpit material
polish without changing layout or scale, and useful recorded dialogue. The starting
revision is `c775721`, retained as `backup/pre-polish-2026-12-19`.

Backups outside the repository:

- `/home/stefan/Backups/pinger/pinger-source-before-polish-2026-12-19.tar.gz`:
  verified source, real LFS assets, Git history and local configuration; excludes
  build output and playtest recordings.
- `/home/stefan/Backups/pinger/pinger-before-polish-2026-12-19.tar.gz`:
  additionally includes existing output and recordings. Its listing verifies;
  the output directory changed during archival, so the separate source archive
  is the consistent restoration point.

`AGENTS.md` is unchanged. This tests the current three-sector campaign.

## Method

The pre-existing release binary was stale: its CRT uniform was 208 bytes while
current assets require 224. Initial `polish-before-sector*` runs are discarded.
The baseline was rebuilt in a detached worktree with matching assets. Only
completed, checksum-verified runs count; interrupted jobs resume completed cases.

The paired matrix uses campaign seeds **1, 4, 7**, three sectors and three policies:
27 baseline and 27 revised dives. Navigator policies use fair observations without
an injected map or oracle. The reckless policy has the contract chart and serves
as an exposure control, not an equal-information comparison with the navigators.
All **27 paired sector content hashes match**: generation and geometry are unchanged.

The separate full campaign driver goes through title, briefings, dives, extraction
and debrief using commands. Launch seed **4** produces campaign
`0x1346b55609e72795`; this differs from the matrix's direct campaign seed 4.
It saves checkpoints at debriefs and a final replay. Optional clatter use spends
the normal rack on heard warning calls; it grants no extra charges or information.

## Balance and encounters

- **Listener progression:** contact memory was 3 / 2 / 1 seconds. The predicate
  requires a recent sound, so shorter windows made late silence safer. Windows
  are now **3 / 4 / 5**. The **25 / 21 / 18 second** post-strike escape windows stay.
  Behavioral tests exercise actual contact after different periods of silence.
- **Recoverable cabin air:** production was 0.8 against scrubber removal of
  0.7 %/min. Restoring power could never recover CO2 after a dark spell. Removal
  is now **1.2**, giving 0.4 %/min net recovery: one minute dark costs two noisy
  minutes of recovery. This revises Q284's earlier default. Oxygen still runs
  out at **20 minutes**; unpowered CO2 failure remains about **5.6 minutes**.
- **Threat feedback:** recorded breathing responds to audible Listener/Latcher
  cues, rising over 1.5 seconds and settling over eight. It uses fair cue timing
  and SNR, changes no gauges, emits no world sound, and cannot reach the
  suffocation loop by itself. Routine radio chatter yields to audible threats.

Extracted dives, with three seeds per cell (displayed sector numbers are 1–3):

| Sector / policy | Baseline | Revised | Median maximum CO2, before → after |
|---|---:|---:|---:|
| 1 / navigator | 3/3 | 3/3 | 2.57 → 1.08% |
| 1 / sparing navigator | 3/3 | 3/3 | 3.88 → 1.74% |
| 1 / reckless | 2/3 | 2/3 | 1.26 → 0.50% |
| 2 / navigator | 3/3 | 3/3 | 2.52 → 1.03% |
| 2 / sparing navigator | 3/3 | 3/3 | 3.15 → 1.07% |
| 2 / reckless | 2/3 | 2/3 | 1.93 → 0.50% |
| 3 / navigator | 2/3 | 2/3 | 3.03 → 1.86% |
| 3 / sparing navigator | 3/3 | 3/3 | 2.71 → 1.55% |
| 3 / reckless | 2/3 | 2/3 | 1.33 → 0.50% |

Both versions extract in **23/27** cases; every paired outcome is unchanged.
The four losses in each are to the Listener. This is a small fixed sample, not a
population estimate of difficulty. It supports recovery without removing danger.

### Full campaign and failed attempts

The baseline normal navigator recovered three first-sector recorders but died to
the Listener at **765 s**. The revised normal navigator also died, at **817 s**.
Both failure replays verify (769/769 and 821/821 checksums respectively).

The revised sparing navigator, without clatter, extracted from the first two
sectors in 855 and 749 seconds. It recovered every final-sector recorder but ran
out of oxygen at **1200 s**, with 27% hull. Its 2809/2809 checksums verify.

Using sparing sonar and one normal clatter charge per sector completed the campaign:

| Sector | Dive duration | Hull at extraction | Recorders |
|---|---:|---:|---:|
| 1 | 836 s | 55% | 3/3 |
| 2 | 801 s | 52% | 3/3 |
| 3 | 1022 s | 58% | 3/3 |

**Nine recorders, three dives, no losses; 2660/2660 replay checksums match.** The
last dive reaches the oxygen critical threshold. This run uses a different pilot
strategy from the no-clatter control; its success is not attributable solely to
the tuning change. Consumables, quieting and time pressure remain consequential.

Reproduce the complete strategy from the repository root:

```bash
cargo build --release -p pinger
PINGER_CADENCE=sparing PINGER_DECOYS=1 cargo run --release \
  -p pinger_playtest --example campaign -- 4 out/campaign.pingrec
cargo run --release -- --headless cpu --replay out/campaign.pingrec
```

## Recorded speech and graphics

All 16 shipped Moss lines were audited against their triggers. Fixed-coordinate
story/demo takes are unused prototypes; live navigation is text generated from
the current sector chart and last fix. Six corrected/new recordings cover the
opening, Latcher, critical oxygen, CO2 warning/critical, and no-progress advice.

Moss now distinguishes CO2 from oxygen, names the Latcher shutdown switches, and
advises returning through the passage rather than ascending into an unknown roof.
Progress advice requires a fresh fix and powered thrusters. Queued alarms are
rechecked; an already-started safety instruction finishes across a recovering
gauge threshold. Whisper verified the words, no take has clipped PCM samples,
and tests check audio duration and complete animation sheets against the text.
Recipes and provenance are in `scripts/moss/` and `assets/LICENSES.md`.

The accepted material pass uses directional bevel and screw lighting, deeper
contact shadows, stronger brushed-metal highlights, worn edges and visible glass
reflections. Instrument rectangles, range mapping, world scale, palette and uniform
layouts stay unchanged. Scope reflections follow the CRT-effects setting. Before
and after captures use the same replay and 1600×900 viewport. All six portrait
clips were inspected. Generation ran sequentially; the previously active model
services were restored afterward.

## Validation and artifacts

- `PINGER_GPU_TESTS=1 scripts/check.sh`: **1473 normal tests and 38 GPU tests pass**,
  plus formatting, Clippy (including the dev feature) and spelling checks.
- After the stronger shader revision: all **14 console/CRT tests pass**, including
  their two GPU tests. The final player-view export also verifies 5/5 checksums.
- Campaign-driver Clippy passes after adding the clatter strategy.
- All three focused release agent regressions pass: navigator, stealthy and
  the 100-dive threat gate. In the gate's constructed encounters, cautious pilots
  survive 50/50 using the thermocline drop; reckless pilots survive 2/50. Both
  sampled encounter replays verify. These are controlled encounters, not campaign
  completion rates.

Artifacts live under `out/polish-2026-12-19/`: `cockpit-strong.png`,
`cockpit-strong-comparison.png`, `moss-all-clips.png`, gate logs and campaign
recordings/summaries. The completed campaign is
`campaign-revised-clatter-fixed.pingrec`. Paired matrix reports and recordings are
under `playtest_logs/polish-{baseline,revised}-sector{0,1,2}/`.

These checks establish timing, counterplay and reproducibility. The intensity of
fear and the voice performance remain matters for human playtesting.
