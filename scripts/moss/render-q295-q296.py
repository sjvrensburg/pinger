#!/usr/bin/env python3
"""Q295, Q296: Moss's bump remarks by mood, and the three lines that ask for quiet as urgent whispers.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The takes and their per-sentence manifest go under out/moss-q295/.
Clips and baking: scripts/moss/render-q295-q296-clips.sh.

Q296 is a standing rule: a line in which Moss asks the pilot to go quiet is
whispered (`moss_whisper`) with short pauses, never spoken aloud.
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q295")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    # Q295: the hull is sound. Long and dry.
    ("game", "bump_calm_1", [("moss", "Careful...", 0)]),
    ("game", "bump_calm_2", [("moss_weary", "I remind you that damages will be docked from your pay.", 0)]),
    ("game", "bump_calm_3", [
        ("moss", "Mind your clearances, pilot.", 0.3),
        ("moss_weary", "She's not yours to dent.", 0),
    ]),
    ("game", "bump_calm_4", [
        ("moss", "Easy on her.", 0.3),
        ("moss_weary", "The rock doesn't move.", 0),
    ]),
    # Real damage. Short.
    ("game", "bump_tense_1", [("moss_alarm", "Dammit, pilot!", 0)]),
    ("game", "bump_tense_2", [("moss_urgent", "Watch your hull!", 0)]),
    ("game", "bump_tense_3", [
        ("moss_urgent", "Slow down.", 0.25),
        ("moss_urgent", "She won't take much more.", 0),
    ]),
    # The hull is failing. Shortest.
    ("game", "bump_dire_1", [("moss_panicked", "Shit!", 0)]),
    ("game", "bump_dire_2", [("moss_alarm", "Pilot!", 0.15), ("moss_alarm", "The hull!", 0)]),
    ("game", "bump_dire_3", [("moss_panicked", "One more and she's gone!", 0)]),
    # Q296: asking for quiet is whispered, with urgency (short pauses).
    ("game", "listener_warning", [
        ("moss_whisper", "That's its warning!", 0.25),
        ("moss_whisper", "Back away, quietly!", 0.2),
        ("moss_whisper", "Don't ping!", 0),
    ]),
    ("game", "strike", [
        ("moss_whisper", "Get out of there!", 0.15),
        ("moss_whisper", "Now!", 0.25),
        ("moss_whisper", "Back the way you came, and keep quiet!", 0),
    ]),
    ("game", "latcher", [
        ("moss_whisper", "Something's on the hull!", 0.2),
        ("moss_whisper", "Thrusters, scrubber, heater off!", 0.25),
        ("moss_whisper", "Drift until the scraping stops.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
