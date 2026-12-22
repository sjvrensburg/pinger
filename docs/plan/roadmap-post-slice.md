# Roadmap after the vertical slice (phases 7–12)

> **Q320 (lead, 2026-12-22): PINGER is a short, complete game of three dives.** Phases 7–11 below are out of
> scope and kept only as a record of the larger design. What remains is finishing the three-dive game: its story
> through the recorders and Moss, the open playtest items, and the release work of phase 12.

These phases are deliberately **not** broken into tasks yet. At gate P6-08 the
project lead turns each phase into a `phase-N-*.md` file with tasks in the
standard format, adjusted for what the playtest showed. Agents should not
start these phases before then, except for research spikes that are explicitly assigned.

**Standing rule for every later phase (ADR 0008):** each new mechanic, screen, sound or upgrade ships with
its command and perception data, an agent test, and (where relevant) a bot behaviour, so it is playable
headlessly the day it lands. The agent playtest matrix (P6-10) runs nightly once CI exists, and regressions
in its proxies block merges, like failing tests.

## Phase 7: Campaign meta & the Ostrander
- **Started early (Q248-Q251, 2026-12-17):** a minimal campaign exists (`pinger::campaign`): a run of 3 generated
  sectors, the sector index advancing on each fulfilled contract, progress saved between sessions. It has no hub,
  pay, fees or wrecks; the points below still stand.
- The **Ostrander hub**: the only lit, safe space. Use a different visual register (warm, readable UI) from the CRT.
- Contracts per dive: depth target, recorder quota, pay. Halvorsen paperwork as UI flavour.
- **Save/load** between dives (RON in the platform data dir, versioned with migrations).
- Depth-band progression across **8 dives plus the check-out dive** (story decision, 2026-12-19; GDD said 10–15). The descent spine persists across dives (GDD section 9).
- Losing the sub: a replacement hull, fees and standing; the **old wreck persists** at its (x, y, z) with its pinger
  and cargo (open question Q2, hardcore mode).
- Risks: save compatibility while the procgen is still changing. Mitigation: version the generator, and store the
  generator version with each save.

## Phase 8: Fauna roster
- **Chatterers:** colonies raise the ambient noise field (a material `ambient_noise` plus ledger masking). They
  scatter on pings, which injects a bright noisy ripple. "Stealth by rhythm" needs a cadence that the player can learn.
- **Mimics:** delayed false echoes (fake emitters plus transient phantom material in the wave window), copies of the
  scrubber hum, and later the Tern's pinger and comms fragments. They need a learnable tell (B10).
- **Latcher** (full) and **Listener** (full): multi-slice presence, chimney travel, boldness scaling with depth/act.
- Risks: Mimic phantoms undermining trust in the display. This needs focused playtesting.

## Phase 9: Narrative & story through sound
- A **recorder playback console** on the Ostrander, with an oscilloscope trace (lead, 2026-12-18; a waterfall/spectrogram view, scrubbing and bookmarks are optional),
  and Ines's spoken log note before each recorder.
  The recorders teach creature signatures (signature sheet, P5-05).
- **Moss comms system:** degradation, delays, and later the wrong-bearing voice on the hydrophone (Q3).
- The **Tern pinger** and the second, out-of-phase pinger past 3000 m.
- ~~Crew conversations between dives~~ dropped (lead, 2026-12-18): the story comes only from the recordings and
  Moss. Crew morale is heard in Ines's log notes and in what Moss passes on.
- The three-act beats and the ending (Q1): decided in `docs/design/story-draft.md` (2026-12-19): both endings,
  the check word is a trap, Moss is loyal. Moss's talking-head clips: `scripts/moss/`.
- Pipeline: script in `assets/text/`, then placeholder voice (local TTS is fine), then final VO. Subtitles for everything.

## Phase 10: World scale & procgen content
- A multi-sector campaign trench, sector streaming, and the descent spine.
- SOFAR channels, vent fields, chatterer colonies, wreck sites, the Tern's site.
- Per-act generator configs. The readability check is extended to SOFAR and vent conditions.
- Memory: keep at most 2 sectors resident. Cache them on disk.

## Phase 11: Upgrades & systems depth (GDD section 11)
- Quiet propeller, variable-buoyancy micro-pump, better hydrophone, waterfall display, narrow-beam sonar, sonar
  plotter, clatter charges (if not in the vertical slice), electric deterrent, hull reinforcement, battery bank.
- Each upgrade is a tunables delta plus, where needed, a UI module. Every one is a trade-off, never a flat buff.
- Optional: microphone input (Q5) and cockpit glance-away (Q4).

## Cross-cutting: agent playtesting growth
- Bots for new fauna (chatterer rhythm-sneaking, Mimic-echo discrimination) and for the hub (contract choice, upgrade buying).
- Campaign-length agent runs (10–15 dives) to measure the economy and the difficulty curve.
- Optional: an audio-spectrogram observation (a "waterfall" image of the hydrophone bus) for vision agents, which
  pairs with the waterfall display upgrade.
- Optional: a Python Gymnasium binding over the JSON-lines protocol for RL experiments (not required by any gate).

## Phase 12: Polish & release
- Full accessibility pass: remapping, subtitles, bearing ring, haptics, photosensitivity, colour-blind-safe danger cues.
- Localisation-ready strings.
- Options, performance on the minimum spec (Q9), shader warm-up and pipeline cache.
- Packaging for Linux (AppImage/Flatpak, or tarball for Steam) and Windows. Optional Steam integration.
- Licences and credits (`assets/LICENSES.md`, the dependency licences via `cargo-about`, which is installed on the dev box).
