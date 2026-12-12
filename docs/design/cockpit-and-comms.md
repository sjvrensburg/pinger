# Cockpit frame and the comms screen (design direction, 2026-12-12)

Status: **direction agreed in principle, details open**. Raised by the user after the first `--dive`.
Nothing here is scheduled yet; it shapes P6-03 (Moss comms) and the tutorial dive. The decisions in the
last section get settled one at a time before any of it is built.

## The idea
The screen becomes a **cockpit console** in the spirit of mid-90s full-motion-video space sims: a framed
instrument panel with a small **video comms screen in the top-left**. The CRT sonar scope stays the dominant
element; the frame and the comms screen are secondary.

This takes the genre idea (a framed cockpit with a talking-head comms panel) and none of any specific game's
art, layout, characters or look. All art is original.

- **Tutorial:** Moss, the dive supervisor on the MV Ostrander (GDD 2), talks the player through the first
  dive on the comms screen: what a Tick is, the capacitor, the ambient sweep, the fathometer, trim.
- **Story later:** the same screen carries Moss and the crew. The GDD already gives it horror uses: comms
  degrade with depth and across thermoclines, and in act 3 Moss's voice becomes unreliable, and mimics copy
  comms fragments (GDD 7, 9; roadmap phase 9). A picture that freezes, tears, or shows the wrong thing is a
  strong tool for that.

## Constraints from the existing design
- **The link is acoustic** (GDD 2). A live video feed over an acoustic modem is not realistic. We are not
  letting realism get in the way, but the fiction suggests a **slow-scan** picture: low resolution, a frame
  every second or so, built line by line, with dropouts. That is cheaper to make than FMV, fits the CRT
  look, and degrades in interesting ways.
- **The PPI is round.** The scope's corners are already where the HUD panels sit (`hud/layout.rs`: NAV top
  left, LIFE top right, ALERTS, TRIM, SYSTEMS). The comms screen takes the top-left corner and NAV moves.
  The centre keep-out and the fathometer strip stay untouched.
- **Agent parity (ADR 0008).** What Moss says is perception data: a transcript line with its timing and
  degradation, in the observation. Picture and voice are presentation only. Agents get the same words a
  player can hear, with the same dropouts, and nothing more.
- **Q4** ("CRT only for the vertical slice") is relaxed by this: the frame is cockpit dressing around the
  CRT, not glancing away from it. Breakers and leak patches stay out of scope.

## Voice: text-to-speech
- The roadmap already plans "script in `assets/text/`, then placeholder voice (local TTS is fine), then final
  VO. Subtitles for everything." The user suggested Gradium's TTS for the voice.
- **Bake, don't stream.** Generate the lines offline with a script, keyed by line id and a hash of the text,
  into `assets/audio/comms/` (git-lfs). The game never calls a TTS service at run time: it must work offline,
  replays and headless runs must not depend on a network, and an API key must not ship with the game.
- **Licensing first.** Before any generated line is committed, check the provider's terms: commercial use
  of the output in a proprietary game, any rights to the voices used, and attribution. Record them in
  `assets/LICENSES.md` in the same commit (AGENTS.md licensing rule). If the terms don't allow it, a local
  permissively licensed TTS model is the fallback.
- Every line has subtitles, which are also what agents get.

## Decisions to make (one at a time)
1. **What the comms picture is:** slow-scan stills (a few portraits per character, built line by line, with
   degradation), an animated low-frame-rate portrait (blinks, a mouth driven by the voice's loudness), or
   full-motion video clips. Lead recommendation: slow-scan stills.
2. **How much cockpit frame:** a thin bezel and a few labelled panels around the CRT, a fuller instrument
   panel with screws, labels and lamps, or none (the comms screen floats over the corner).
3. **Where the portraits come from:** original commissioned art, art the user makes, or generated images.
   The licensing rule applies to each.
4. **Voice:** Gradium TTS baked offline (subject to its terms), a local TTS model as the placeholder, or text
   only until final VO.
5. **When:** reserve the corner and move NAV now (cheap, avoids rework), or do everything with P6-03 and the
   tutorial dive.
