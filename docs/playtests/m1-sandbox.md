# M1 sandbox playtest (P1-11)

**Date:** 2026-12-12 · **Tester:** project lead · **Build:** `main` after P1-14 (2ee5d6a), windowed,
`cargo run -- --sandbox`, test cavern (P1-08a), GPU wave backend, AMD Radeon 8060S.

## Checklist

| Question | Answer |
|---|---|
| Can rock, silt and metal be told apart? | Yes, no concern raised |
| Is the Sweep's direction readable? | Yes, no concern raised |
| Is the Pulse overwhelming? | **A bit much** |
| Speed of the pings (90 m/s) | **All three too fast** |
| Does the glow clear quickly enough between pings? | **No, the decay is too slow** |
| Wall outline (Q12: 1-cell, water side only) | No concern raised: kept |
| Material overlay (Tab) and click placement on the curved scope | No concern raised |
| `echo_delayed_reveal` | Not A/B tested; stays off |

## Changes

| Tunable | File | Was | Now | Effect |
|---|---|---|---|---|
| `sound_speed_mps` | `wave.ron` | 90 | **60** | 4.3 s to the window edge instead of 2.8 s; 2 substeps per tick instead of 3 |
| `green_decay_per_s` | `phosphor.ron` | 0.5 | **0.25** | After 2 s a rock return keeps 6 % of its glow instead of 25 % (metal, hold 1.8: 21 % instead of 46 %) |
| `pulse.amplitude` | `pings.ron` | 1.05 | **0.75** | About 30 % dimmer. Open-water reach 205 m instead of 249 m, inside the window's 232 m |

Follow-up (P1-16): `green_decay_per_s` is gone. A glow now lives a fixed `glow_lifetime_s` (1.5 s, × the material's hold) after each ping's first arrival, and reverb no longer relights it: after one Pulse the last visible glow goes out at 6.5 s instead of 13.4 s at 60 m/s.

The Rust defaults (`WaveTiming`, `PhosphorTuning`, `PingTuning`) match the files. Tick and Sweep are
unchanged (60 m and 150 m). Ranges are in metres, so the speed change does not move them (ADR 0004).

Things to watch at the next playtest:
- **Two of the changes add up.** At 60 m/s a return from 200 m arrives about 3.3 s after the ping, by which time
  the near walls have faded to about 2 %. The Pulse now reveals the cavern as a moving band rather than all at once.
  If that loses too much context, raise `green_decay_per_s` towards 0.35 before going back up in speed.
- **The Pulse stands out less in the test cavern.** The walls there limit how far any ping travels, so in a straight
  line the Pulse now reaches only about 10 % further than the Sweep (161 m against 148 m). Its advantage is coverage:
  it lights about 3.5 times the Sweep's area.
- All three values hot-reload under `cargo dev`. The dev overlay (F2) has the 60 / 90 / 120 m/s presets.

## Open questions
None new. Q12 (wall outline) moved to Decided with the default kept.
