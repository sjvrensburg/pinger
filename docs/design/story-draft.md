# PINGER story: first draft (2026-12-18)

Status: **draft for the project lead's review.** Nothing here is built. The GDD (sections 3 and 8) gives
the premise and a three-act outline; this note turns them into people, dives and lines that fit the game
as it now plays: Moss on the comms screen with chart calls (Q255, Q259), recorders and a buoy per contract,
a territorial Listener (Q238) with its warning call (Q240), Chatterers, Latchers, thermal layers, and a
campaign of sectors (Q248). The storyboard (`docs/design/storyboard.md`; frames in the git-ignored
`out/storyboard-2026-12-18/`) draws the key beats.

It takes the GDD's defaults for the open narrative questions (Q1 two-pinger ending, Q3 loyal Moss) and
puts the alternatives in "Decisions" at the end. Names are placeholders unless the lead likes them.

## The shape in one paragraph

A cheap contract pilot is hired to bring up a mining company's acoustic recorders from a trench where the
company's own survey sub, the *Tern*, went silent. The recorders are the story: between dives the crew plays
them back, and they show, dive by dive, that the trench was quiet until Halvorsen's seismic airguns shouted
into it, and that something down there shouted back. The Listener is not a monster that eats subs. It is
an animal defending its ground, and the airguns were the loudest intruder it ever heard. What actually killed
the *Tern* was quieter: the Mimics learned her pinger and led her past her depth rating. The pilot follows the
same pinger down, with Moss in their ear, and finds out whose voice they have been trusting.

## People

**The pilot (the player).** Never speaks and is never seen; Moss calls them "Pilot" and, later, by
name once (placeholder: the save's name, else nothing). A one-person outfit with a second-hand sub,
the *Wren* (placeholder), hired because nobody else would sign. The player's silence is the GDD's "no
cutscenes" rule: everything they learn they hear.

**Moss** (Alasdair Moss). Dive supervisor on the MV *Ostrander*. Late fifties, Scottish, low and dry,
the locked TTS voice. Thirty years in saturation diving and subs. He is the only warm thing in the game,
which is what makes act 3 work. **Loyal (Q3 default).** His weight: he trained Hanne Strand, the *Tern*'s
pilot, and he signed the *Tern*'s last dive plan as the duty supervisor on the company's other ship. He
does not lie to the pilot; he does not tell them that either until act 2.

Moss only knows what the surface knows (Q259): the chart and the last acoustic fix. He says so. "I can see
where you were, not where you are." The fiction for the comms screen is a slow-scan picture over the
acoustic modem, which is why it builds line by line and dies across a layer.

**The *Ostrander*'s crew** (no scenes of their own: heard only through recordings and Moss):
- **Ines Varga**, sonar technician, thirties. Runs the recorder playback console. Curious, then frightened,
  then the first to say out loud what the recordings mean. Her mood is the clearest read on crew morale.
- **Pell**, winch operator, sixties. Jokes, superstitions, hates the company. Launches and recovers the sub,
  so he is the first and last voice of every dive (deck chatter as the sub is lowered).
- **Carys Lund**, Halvorsen's representative. Polite, exact, never raises her voice. Wants the recorders
  and the silence clause honoured. Not a villain: she is frightened of her own company, and act 2 shows why.

**The *Tern*'s crew** (heard only on recorders):
- **Hanne Strand**, pilot. Moss's former trainee; careful, funny under stress.
- **Joel Achebe**, survey scientist. The one who first heard the answer and wanted to go back for it.

**The trench.** No faces. Chatterers (clicking swarms, prey), Latchers (hull leeches), the Listener (apex,
territorial, warns with four hollow knocks before it strikes and lets a sub go that leaves), and, from
act 2, the Mimics (they copy sounds: echoes, the scrubber, the *Tern*'s pinger, at last Moss).

## What the player hears, and where (GDD 8)

**Picture rule (lead, 2026-12-18):** the story unfolds through the recordings the pilot retrieves, heard as
audio with an oscilloscope trace while they play. No video carries story. The only moving picture is Moss
talking to the pilot on the comms screen (the talking-head clips, EchoMimicV3 trials).

**No crew scenes (lead, 2026-12-18):** the story comes only from the recordings and Moss. The crew below are heard
only where a recording or Moss carries them (Moss mentioning Pell, Ines's voice on a recorder she annotated, Lund's
memo read into a log). The "Ship" column in the act tables is to be folded into recordings or Moss's lines; until
that rewrite, read it as what the next recording or Moss's next line conveys.

| Channel | Where | Carries |
|---|---|---|
| Moss on comms | the dive (comms screen, voice + transcript) | the job, the tutorial, warnings, the relationship, act 3's unreliable voice |
| Recorders | the *Ostrander*'s playback console between dives: audio only, drawn as an oscilloscope trace | the trench's history: biology, the airgun surveys, the *Tern*'s last dives |
| The *Tern*'s pinger | the dive (hydrophone, a fixed bearing) | the long goal; from act 2 a second one answers it out of phase |

Agents get every line as transcript (ADR 0008), with the same dropouts.

## The campaign: twelve dives in three acts

The campaign today is three generated sectors (Q248). This draft asks for twelve dives (GDD 4: 10-15),
grouped in acts by depth band, each a contract in a generated sector plus fixed story beats: the recorder
contents, Moss's scripted lines, the ship scene. A lost dive repeats the same sector (Q249) and replays the
same beats with a short "again" line from Moss, so a failure never skips story.

Each row: the dive's depth band, what is new for the player, what the recorders carry (played after the
dive), Moss's beat, and the ship scene.

### Prologue: Dive 0, the check-out dive (tutorial, 400-900 m)

A dive the company calls "sea trials": no contract money, one practice recorder Pell dropped off the stern
that morning, the buoy close. It is the tutorial the GDD and the comms note ask for.

- **Moss teaches, in this order,** each as the console shows it: comms check; throttle and heading; trim
  and depth; the Tick ("say hello to the walls"); the capacitor; the Sweep, aimed; the fathometer's past /
  now / ahead; the BTR waterfall ("that's a sound you didn't make"); the arm; the buoy. Then the layer:
  the link drops as the sub crosses it, and comes back on the way up with "There you are."
- **The Chatterers** are the first thing on the waterfall. Moss: "Shrimp. Harmless. Noisy. Use them."
- **The *Tern*'s pinger** is audible at the bottom of the dive, faint, on one bearing. Moss doesn't
  mention it until the pilot is at the buoy: "You'll have heard that. That's the *Tern*. Not today."
- **Ship:** Pell recovers the sub. Lund hands over the contract (the first briefing screen, now with a
  name on it). Ines, idly: "Your practice recorder picked up the whole dive. Want to hear yourself?"
  The player hears their own pings on the playback console: the mechanic that carries the story,
  shown on something harmless.

### Act 1: The Job (dives 1-4, 1 000-3 000 m)

Routine work that teaches silent running and listening. The horror is at the edges: a recording that
doesn't fit, a crew that stops joking.

| Dive | New for the player | Recorders (played after) | Moss | Ship |
|---|---|---|---|---|
| 1 | full contract: 3 recorders, buoy | baseline: Chatterer colonies, vent hiss, a whale far off | the job, flat and dry; "you're paid by the recorder, not the hour" | Pell's launch patter; Lund collects the recorders in a locked case |
| 2 | Latchers; shedding one | the same site months apart: the clicks stop for an hour at a time | a Latcher on the hull: talks the pilot through going dead still | Ines notices the hour-long silences; Lund says the data is the company's |
| 3 | the first Listener presence (far, below a layer); the warning call heard, not met | a long, low moan under the clicks, then nothing for a day | very quiet: "Whatever that is, it's not on my chart. Come up." | Moss and Lund argue off-mic (heard through a door) |
| 4 | the Listener met: the warning, the strike, leaving | the act's last recorder: the *Tern*'s active ping, and something answering it (GDD 8, act 1) | after the strike, steady: "It let you go. Don't make it do that twice." | Ines plays the answer three times. Nobody speaks. Pell: "That's not an echo." |

The act ends on the GDD's beat: the *Tern*'s ping, and an answer that isn't an echo.

### Act 2: The Answer (dives 5-8, 3 000-6 000 m)

The Mimics arrive and the recorders turn from biology to evidence.

| Dive | New for the player | Recorders | Moss | Ship |
|---|---|---|---|---|
| 5 | Mimics: false echoes on the scope (a wall that isn't there) | the first airgun survey: a blast every ten seconds for six hours; the trench goes silent, then answers with the four knocks, louder each hour | "Ping it twice. If it moves, it's not rock." | Ines works out the dates: the surveys came first. Lund: "Recorders only, please." |
| 6 | a second pinger out of phase with the *Tern*'s (GDD 8) | the *Tern* hears the Listener's warning and Joel wants to record it closer; Hanne overrules him | tells the pilot about Hanne, at last, in one long line after a quiet stretch | Pell won't launch until Moss talks to him; morale low |
| 7 | the Mimics copy the scrubber (a sound behind you that is yours) | the company's own memo, read into a recorder by the survey crew as a joke: "acoustic events: do not log" | angry for the first time, at Lund, on an open channel | Lund, alone with the pilot: she wasn't told either; she wants the recorders up so it can't be buried |
| 8 | the depth rating: the hull creaks below 3 150 m (Q17) | the *Tern*'s last dive begins: Hanne follows "our pinger" to a chamber deeper than it should be | "That pinger's in the wrong place. Hanne's sub can't be there." | the company orders the *Tern* search ended; Moss says he'll run one more dive on his own signature |

The act ends with the realisation the GDD plants: the pinger the *Tern* followed was not her own.

### Act 3: The *Tern* (dives 9-11, 6 000 m and below rating)

Past the rating, the hull talks, the link fails more often, and Moss's voice becomes unreliable.

| Dive | New for the player | Recorders | Moss | Ship |
|---|---|---|---|---|
| 9 | below rating for the whole dive; links drop at every layer | Hanne and Joel below rating, arguing; the pinger answering every time they ping | Moss's voice once arrives on the hydrophone from the wrong bearing (GDD 8). The real Moss, a beat later: "That wasn't me." | Ines has built a check: Moss will start every call with a word only the crew knows |
| 10 | the Mimic speaks: Moss's voice, too calm, giving calls toward deeper water | Hanne's last clear words: "It sounds like Moss. It sounds exactly like Moss." | the true Moss uses the check word; the false one doesn't | Pell: "Whatever you hear down there, if it's kind, it isn't him" |
| 11 | the wreck of the *Tern* | none; the *Tern*'s own recorder is the prize | silent for most of the dive (link down); returns at the end exhausted | no ship scene: straight on |

### Finale: Dive 12, the ascent

You reach the *Tern* (end of dive 11). Its pinger has been dead for months; the beacon you tracked was
never hers (GDD ending draft). You take her recorder and begin the emergency ascent.

On the climb through the upper thermocline the *Ostrander*'s homing beacon broadcasts from two bearings.
Two voices give calls, both Moss, one with the check word. The game does not say which is which; the
player must choose by what they have learned: the true Moss knows only the last fix and says so; the Mimic
knows where the sub is *now* (it can hear it). The Mimic's calls are more accurate. That is how you tell.

- **Right bearing:** Pell's voice on deck, the winch, the sub swinging in the air. Moss, off-mic, not to
  the pilot: "Hanne. We heard her." Then the *Tern*'s recorder plays on the console over the credits:
  Hanne's last minutes, and under them, four hollow knocks, slow, going away.
- **Wrong bearing:** the link fails, the depth climbs then falls, and the last thing on the comms screen is
  the slow-scan picture of Moss, perfectly clear, saying "Come down a little further."

## How the mechanics carry the story (so nothing needs a cutscene)

- **Listening is the plot.** The recorders teach each creature by its sound before you meet it (GDD 3), and
  the act turns are all things you *hear* differently: the answer, the airgun's shape, a second pinger,
  a voice from the wrong bearing.
- **Moss's honesty is a rule of the game.** Q259 says Moss knows the chart, not the sub. In act 3 this
  becomes the tell: anything that knows where you are right now is not Moss.
- **The Listener's warning is its character.** Four knocks, then a strike, then it lets you go. The act 2
  recordings show it warned the airguns, too, for six hours.
- **The link is a clock.** Layers cut comms; deeper dives have more layers; act 3 is mostly alone.
- **The briefing screen is the company.** Contract text gets shorter, colder and more redacted as Lund's
  bosses take over (act 2), and warmer again when Lund breaks with them.

## Example lines (spelled for the voice: numbers as words)

Dive 0, opening (voice `moss`): "Pilot, this is Moss on the *Ostrander*. Comms check. ... Good. Ease the
throttle forward, and hold your depth. You're doing fine."

Dive 0, the Tick (`moss`): "Give it one Tick. Short and quiet. Watch the walls come up. ... That's your
world, for about three seconds. Remember it."

Dive 0, the layer (`moss`, then the link drops): "There's a warm layer under you at three hundred metres.
Sound bends off it. When you cross it, you'll lose me. Don't—" [link down]

Dive 4, after the strike (`moss_urgent` then `moss_weary`): "Get out of there. Now. ... It's stopped.
It let you go. Don't make it do that twice."

Dive 6, about Hanne (`moss_weary`): "I trained her. Two years on the *Tern*. She was better than me by
the end. I signed her last dive plan. ... That's all. Carry on."

Dive 10, the Mimic (`moss_too_calm`): "Come down a little further. The buoy is just below you. Trust me."

Dive 12, the true Moss (`moss_whisper`): "Pilot. It's me. Kittiwake. ... I can't see you. I can only see
where you were. Come up."

## Decisions for the lead (one at a time; each has a default used above)

1. **Moss: loyal or complicit (Q3)?** Default loyal, with guilt (he signed the *Tern*'s plan). Alternatives:
   complicit (he knew about the airgun events and kept them off the log); or loyal but he *goes down*
   after Hanne in act 3 and it is his real voice that is lost, so the Mimic's copy is all that is left.
2. **The ending (Q1).** Default: the two beacons, the player chooses by the "knows too much" tell.
   Alternatives: the bleaker one (the *Ostrander* was ordered to recover the recorders and scuttle the
   contract; Lund's last line reveals it); or both, as the right/wrong-bearing outcomes.
3. **What the Listener is.** Default: a territorial animal the airguns provoked; never evil, never fed. The
   alternative leans weirder: it guards something (the chimneys are a nursery; the second act's recordings
   reveal the young are what the Mimics are).
4. **Length.** Twelve dives plus the check-out dive. Shorter (8: act 1 two dives, act 2 three, act 3 two,
   finale) or longer (15) are easy; the beats compress by merging the ship scenes.
5. **The check word.** Default: the name of the ship where Moss trained Hanne ("Kittiwake"),
   set up by Ines in dive 9.
   It gives the player a rule to use in the finale. Alternative: no check word, the player has only the
   "knows too much" tell.
6. **Names.** Moss is fixed. Ines Varga, Pell, Carys Lund, Hanne Strand, Joel Achebe, the *Wren*: all
   placeholders.

## What this would need built (not scheduled)

Roadmap phase 9 covers most of it: the playback console, the *Tern*'s pinger and the second one, crew
scenes, scripted comms by dive, the wrong-bearing voice. New beyond phase 9: a check word in Moss's
calls; a Mimic that gives calls from the sub's true position (it uses the same `guidance` pipe with a
different source, so agents get it too, fairly); a scripted ascent for dive 12; the campaign length (Q248).
