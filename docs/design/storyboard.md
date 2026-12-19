# PINGER storyboard: first draft (2026-12-18)

Companion to `docs/design/story-draft.md`. **A working aid for the team only, not a plan for in-game pictures**:
the story is told by recordings (audio with an oscilloscope trace) and Moss on comms. One panel per key beat: what is on screen, what is heard,
and the line. The game has no cutscenes (GDD 8): the dive panels are the console as the player sees it;
the ship panels are the lit space between dives (the playback console and short crew scenes). The
pictures are mood frames generated locally (baidu/ERNIE-Image-Turbo, Apache-2.0) from the prompts below;
they are in `out/storyboard-2026-12-18/` (git-ignored, with `index.html` and a contact sheet) and are not
game art. The console in them is the model's guess; the real console is `console::layout` (Q270).

**Superseded numbering (2026-12-19):** the panels follow the first draft's twelve dives and crew scenes. The
campaign is now eight dives with no crew scenes (story-draft.md): old dives 3-4 are dive 2, 5 is 3, 6-7 are 4,
8 is 5, 9-10 are 6, 11 is 7 and 12 is 8. The crew panels stand for beats now carried by recordings or Moss.

Common style suffix for every prompt: *"storyboard frame, muted cinematic illustration, deep navy and
teal palette with small amber accents, film grain, no text, no captions, no logos, no watermark"*.

| # | Beat | Seen | Heard | Prompt (before the suffix) |
|---|---|---|---|---|
| 01 | Prologue: launch | the *Ostrander*'s stern at night, the sub hanging from the A-frame over black water | Pell's deck patter, the winch, rain | a small support ship's stern at night in a grey swell, a yellow one-person submersible hanging from a steel A-frame crane over black water, deck floodlights, rain |
| 02 | Dive 0: comms check | the console in the dark cabin, the comms screen lit | Moss: "Pilot, this is Moss on the *Ostrander*. Comms check." | the cramped dark cabin of a one-person submersible, a gunmetal instrument console glowing cyan, a small square video screen at top left showing a grainy grey face of an older man with a headset, a round sonar screen in the middle, seen over the pilot's shoulder |
| 03 | Dive 0: the first Tick | the sonar: walls drawn in phosphor, fading | Moss: "Give it one Tick ... That's your world, for about three seconds." | a vintage round sonar screen glowing cyan on navy glass, the outline of underwater cave walls drawn by a bright expanding ring, fading phosphor trails, a tiny submarine marker in the centre |
| 04 | Dive 0: the layer | comms picture tearing into lines and static | Moss: "When you cross it, you'll lose me. Don't go chasing —" [link drops] | a small analogue video monitor showing a grainy black and white portrait of a weathered Scottish man in his late fifties with short grey hair, grey stubble and a heavy wool jumper, wearing an old headset with a boom microphone, breaking apart into horizontal scan lines and static, a glitching slow-scan picture |
| 05 | Ship: hear yourself | the playback console, Ines at the spectrogram | your own pings played back | a dim ship laboratory at night, a woman in her thirties with headphones at a desk of monitors showing scrolling blue spectrogram waterfalls, coffee cup, rain on a porthole |
| 06 | Dive 2: Latcher | amber warning lamp, the scrape on the waterfall | the scrape; Moss: "Go dead still. All of it. Let it lose interest." | the dark interior of a submersible cockpit with every screen dimmed, one amber warning lamp lit, condensation on the steel hull, the feeling of something outside |
| 07 | Dive 3: off-mic argument | a corridor, a door ajar, two silhouettes | Moss and Lund, muffled | a narrow ship corridor at night, a steel door ajar with warm light behind, two silhouettes arguing inside, a man in a wool jumper and a woman in a company jacket |
| 08 | Dive 4: the strike | red lamps, the hull alarm, the scope smeared | four hollow knocks, the impact, Moss: "Get out of there. Now." | a submersible console in alarm, red warning lamps, the round sonar screen smeared with a large dark void, the glass of a gauge cracked, shaking motion |
| 09 | Ship: the answer | the crew around the playback console, silent | the *Tern*'s ping, and something answering | three people crowded around a sonar playback console on a ship at night, an older man in a headset, a woman technician, an old deckhand, their faces lit blue by a spectrogram, stunned silence |
| 10 | Act 2: the airguns | a survey ship towing an airgun array, the blasts below (what the recorders hold) | a blast every ten seconds, then knocks | a seismic survey ship at night towing cables, underwater view of huge pressure blasts from an airgun array spreading through deep dark water, tiny against the vast trench below |
| 11 | Dive 6: Hanne | Moss alone at the comms desk | Moss: "I trained her ... I signed her last dive plan." | an older weathered man with grey stubble alone at a ship's communications desk at night, a headset around his neck, an old photograph of a young woman in a pilot's jumpsuit taped beside the screen |
| 12 | Dive 7: Lund breaks | Lund on deck with the locked recorder case | Lund: "I wasn't told either." | a woman in a company rain jacket on a ship's deck at dawn holding a locked metal equipment case, grey sea, wind, determined and frightened |
| 13 | Dive 9: wrong bearing | the BTR waterfall with a voice trace where no ship is | Moss's voice on the hydrophone, then the real Moss: "That wasn't me." | a vintage sonar waterfall display in cyan on navy, scrolling noise traces, one bright trace that looks like a human voice coming from the wrong side, eerie |
| 14 | Dive 10: the Mimic | the comms picture too clear, Moss too calm | `moss_too_calm`: "Come down a little further. Trust me." | a perfectly sharp black and white video portrait of a weathered Scottish man in his late fifties with short grey hair, grey stubble and a heavy wool jumper, wearing an old headset with a boom microphone, smiling slightly, unnaturally calm, eyes too steady, on a small monitor in a dark submersible |
| 15 | Dive 11: the *Tern* | the wreck as a sonar outline below rating | the hull creaking, no link | a round vintage sonar screen glowing cyan on navy glass, showing as a ghostly phosphor outline the small crushed shape of a two-person submersible lying on a rocky ledge, faint speckle, seen in a dark cockpit |
| 16 | Finale: two beacons | the scope with two beacon bearings, two Moss voices | two voices, one with "Kittiwake" | a round sonar screen in a dark cockpit showing two identical bright beacon marks on opposite bearings, the pilot's hand hesitating over the controls |
| 17 | Ending: home | the sub lifted out at dawn | the winch, Pell, Moss off-mic: "Hanne. We heard her." | a yellow submersible being lifted out of the sea by a crane at dawn, water streaming off it, a small group of crew on deck, an older man with his head bowed, pale gold light |
| 18 | Ending: the wrong bearing | the comms picture, perfectly clear, last frame | "Come down a little further." | a small analogue monitor in a dark flooded cockpit showing a perfectly clear black and white portrait of a weathered Scottish man in his late fifties with short grey hair, grey stubble and a heavy wool jumper, wearing an old headset with a boom microphone, everything else black, water rising |
