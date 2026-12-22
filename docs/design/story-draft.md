# PINGER story: first draft (2026-12-18)

Status: **superseded in scope by Q320 (2026-12-22): the game is three dives**; this eight-dive draft is kept as the source the shorter story draws on. Earlier status: draft for the project lead's review. Nothing here is built. The GDD (sections 3 and 8) gives
the premise and a three-act outline; this note turns them into people, dives and lines that fit the game
as it now plays: Moss on the comms screen with chart calls (Q255, Q259), recorders and a buoy per contract,
a territorial Listener (Q238) with its warning call (Q240), Chatterers, Latchers, thermal layers, and a
campaign of sectors (Q248). The storyboard (`docs/design/storyboard.md`; frames in the git-ignored
`out/storyboard-2026-12-18/`) draws the key beats.

The lead's decisions (2026-12-19) are listed at the end: loyal Moss, both endings, a provoked Listener,
eight dives, a check word that is a trap, and the names as written.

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
memo read into a log). The act tables say which of the two channels carries each crew beat.

| Channel | Where | Carries |
|---|---|---|
| Moss on comms | the dive (comms screen, voice + transcript) | the job, the tutorial, warnings, the relationship, act 3's unreliable voice |
| Recorders | the *Ostrander*'s playback console between dives: audio only, drawn as an oscilloscope trace | the trench's history: biology, the airgun surveys, the *Tern*'s last dives |
| The *Tern*'s pinger | the dive (hydrophone, a fixed bearing) | the long goal; from act 2 a second one answers it out of phase |

Agents get every line as transcript (ADR 0008), with the same dropouts.

## The campaign: eight dives in three acts

The campaign today is three generated sectors (Q248). The story asks for eight dives after the check-out
dive (lead, 2026-12-19): act 1 two, act 2 three, act 3 two, then the finale. Acts go by depth band. Each dive
is a contract in a generated sector plus fixed story beats: what the recorders carry and Moss's scripted
lines. A lost dive repeats the same sector (Q249) and replays the same beats with a short "again" line from
Moss, so a failure never skips story.

**Two channels only (no crew scenes).** The recorders carry the trench's history, and their playback between
dives also carries the *Ostrander*: Ines logs each recorder before it plays ("Recorder two, site four, the
seventh to the ninth. Pilot, you'll want to hear the end of this one."). That log note is the only place the
crew speak for themselves. Moss carries the rest on comms: what Pell said at the launch, what Lund decided,
how the ship is taking it.

Each row gives the dive's depth band, what is new for the player, what the recorders carry (played after the
dive, with Ines's log note), and Moss's beat. The last column says what the old ship scenes carried, and which
of the two channels carries it now.

### Prologue: Dive 0, the check-out dive (tutorial, 400-900 m)

A dive the company calls "sea trials": no contract money, one practice recorder that Pell dropped off the
stern that morning, and the buoy close by. It is the tutorial the GDD and the comms note ask for.

- **Moss teaches, in this order,** each as the console shows it: comms check; throttle and heading; trim
  and depth; the Tick ("say hello to the walls"); the capacitor; the Sweep, aimed; the fathometer's past /
  now / ahead; the BTR waterfall ("that's a sound you didn't make"); the arm; the buoy. Then the layer:
  the link drops as the sub crosses it, and comes back on the way up with "There you are."
- **The Chatterers** are the first thing on the waterfall. Moss: "Shrimp. Harmless. Noisy. Use them."
- **The *Tern*'s pinger** is audible at the bottom of the dive, faint, on one bearing. Moss doesn't
  mention it until the pilot is at the buoy: "You'll have heard that. That's the *Tern*. Not today."
- **After the dive:** the practice recorder plays on the console, with Ines's first log note ("Practice
  recorder. It picked up your whole dive. Have a listen."). The player hears their own pings, which shows
  on something harmless the mechanic that carries the story.

### Act 1: The Job (dives 1-2, 1 000-3 000 m)

Routine work that teaches silent running and listening. The horror is at the edges: a recording that
doesn't fit, a crew that stops joking.

| Dive | New for the player | Recorders (played after) | Moss | Carried from the old ship scenes |
|---|---|---|---|---|
| 1 | a full contract (3 recorders and the buoy); Latchers, and shedding one; the Listener's warning heard far off, below a layer, never met | baseline: Chatterer colonies, vent hiss, a whale far off; then the same site months apart, where the clicks stop for an hour at a time | the job, flat and dry: "you're paid by the recorder, not the hour". A Latcher on the hull: he talks the pilot through going dead still. At the warning, very quiet: "Whatever that is, it's not on my chart. Come up." | Ines's log note on the hour-long silences. Moss: "Lund says the data's the company's. Bring it up anyway." |
| 2 | the Listener met: the warning, the strike, leaving | the *Tern*'s active ping, and something answering it (GDD 8, act 1) | the game's lines: "That's its warning. Back away, quietly. Don't ping." Then "Get out of there. Now." Afterwards, steady: "It let you go. Don't make it do that twice." | Ines's log note, flat: "I've played the end three times." Moss, opening dive 3: "Pell says that's not an echo. Pell's right." |

The act ends on the GDD's beat: the *Tern*'s ping, and an answer that isn't an echo.

### Act 2: The Answer (dives 3-5, 3 000-6 000 m)

The Mimics arrive, and the recorders turn from biology to evidence.

| Dive | New for the player | Recorders | Moss | Carried from the old ship scenes |
|---|---|---|---|---|
| 3 | Mimics: false echoes on the scope (a wall that isn't there) | the first airgun survey: a blast every ten seconds for six hours. The trench goes silent, then answers with the four knocks, louder each hour | "Ping it twice. If it moves, it's not rock." | Ines's log note works out the dates: the surveys came first |
| 4 | a second pinger, out of phase with the *Tern*'s (GDD 8); the Mimics copy the scrubber (a sound behind you that is yours) | the *Tern* hears the Listener's warning, and Joel wants to record it closer; Hanne overrules him. Then the company's memo, read into a recorder by the survey crew as a joke: "acoustic events: do not log" | after a quiet stretch, in one long line, he tells the pilot about Hanne at last. Later, angry for the first time, at Lund, on an open channel | Moss: "Pell wouldn't launch you till I'd talked to him." Lund's break is heard on that open channel: "I wasn't told either. Get them up, so it can't be buried." |
| 5 | the depth rating: the hull creaks below 3 150 m (Q17) | the *Tern*'s last dive begins: Hanne follows "our pinger" to a chamber deeper than it should be | "That pinger's in the wrong place. Hanne's sub can't be there." | Moss: "They've ended the search. I'm running the next dive on my own signature." |

The act ends with the realisation the GDD plants: the pinger the *Tern* followed was not her own.

### Act 3: The *Tern* (dives 6-7, 6 000 m and below rating)

Past the rating, the hull talks, the link fails more often, and Moss's voice becomes unreliable.

| Dive | New for the player | Recorders | Moss | Carried from the old ship scenes |
|---|---|---|---|---|
| 6 | below rating for the whole dive, with the link dropping at every layer. Moss's voice once arrives on the hydrophone from the wrong bearing (GDD 8); then the Mimic speaks: Moss's voice, too calm, giving calls toward deeper water | Hanne and Joel below rating, arguing, with the pinger answering every time they ping. Hanne's last clear words: "It sounds like Moss. It sounds exactly like Moss." | The real Moss, a beat after the wrong-bearing voice: "That wasn't me." **The check word:** Ines's log note sets it up ("Moss trained Hanne on the *Kittiwake*. He'll say it first on every call."), and Moss **plays that log note down the acoustic link**, so the pilot knows the word. Sound in the water carries; the Mimics hear it too. | Moss, passing on Pell: "Whatever you hear down there, if it's kind, it isn't him." |
| 7 | the wreck of the *Tern* | none; the *Tern*'s own recorder is the prize | silent for most of the dive (the link is down); he comes back at the end, exhausted | none: straight on to the finale |

### Finale: Dive 8, the ascent

You reach the *Tern* (end of dive 7). Its pinger has been dead for months; the beacon you tracked was
never hers (GDD ending draft). You take her recorder and begin the emergency ascent.

On the climb through the upper thermocline, the *Ostrander*'s homing beacon broadcasts from two bearings.
Two voices give calls, both Moss, and **both say "Kittiwake"** (decision 5: the check word is a trap,
because the Mimic heard it go down the link in dive 6). The game does not say which is which. The word no
longer helps; only the tell does. The true Moss knows only the last fix and says so. The Mimic knows where
the sub is *now*, because it can hear it. Its calls are more accurate, and that is how you tell.

- **Right bearing:** Pell's voice on deck, the winch, the sub swinging in the air. Moss, off-mic, not to
  the pilot: "Hanne. We heard her." Then the *Tern*'s recorder plays on the console over the credits:
  Hanne's last minutes, and under them four hollow knocks, slow, going away.
- **Wrong bearing (decision 2):** the link fails, the depth climbs and then falls, and the last thing on the
  comms screen is the slow-scan picture of Moss, perfectly clear, saying "Come down a little further."
  Over the credits the *Ostrander*'s own log plays, Lund dictating the next morning: the recorders came up on
  the buoy, the contractor was lost, and "per instructions, the contract is closed and no search will be
  made." She was ordered to recover the recorders and scuttle the contract all along.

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

Dive 2, after the strike (`moss_urgent` then `moss_weary`): "Get out of there. Now. Back the way you came,
and keep quiet. ... It's stopped. It let you go. Don't make it do that twice."

Dive 4, about Hanne (`moss_weary`): "I trained her. Two years on the *Tern*. She was better than me by
the end. I signed her last dive plan. ... That's all. Carry on."

Dive 6, the Mimic (`moss_too_calm`): "Come down a little further. The buoy is just below you. Trust me."

Dive 8, the true Moss (the Mimic says the same first word) (`moss_whisper`): "Pilot. It's me. Kittiwake. ... I can't see you. I can only see
where you were. Come up."

## Decisions (made by the lead, 2026-12-19)

1. **Moss: loyal, with guilt (Q3).** He signed off on the *Tern*'s plan and carries it; he is on the player's side.
2. **The ending (Q1): both.** The right beacon brings the player home. The wrong one gives the bleak reveal:
   the *Ostrander* was ordered to recover the recorders and scuttle the contract, and Lund's last line says so.
3. **The Listener: a provoked, territorial animal.** The airguns provoked it. It is never evil and never feeds.
4. **Length: 8 dives** plus the check-out dive: act 1 two, act 2 three, act 3 two, then the finale.
5. **The check word is a trap.** Ines sets up "Kittiwake" as the check word, but the Mimic heard it on a
   recording the player played aloud, so it can say it. In the finale only the "knows too much" tell works.
6. **Names: kept.** Ines Varga, Pell, Carys Lund, Hanne Strand, Joel Achebe and the *Wren* are final.

## What this would need built (not scheduled)

Roadmap phase 9 covers most of it: the playback console, the *Tern*'s pinger and the second one,
scripted comms by dive, the wrong-bearing voice (phase 9's crew scenes are dropped: Ines's log notes on the
playback console replace them). New beyond phase 9: a check word in Moss's calls, which the Mimic also
learns from dive 6; a Mimic that gives calls from the sub's true position (it uses the same `guidance` pipe
with a different source, so agents get it too, fairly); a scripted ascent for dive 8; the *Ostrander*'s log
over the wrong-bearing ending; and eight campaign dives instead of three sectors (Q248).
