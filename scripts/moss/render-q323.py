#!/usr/bin/env python3
"""Q323: Moss teaches what the game does not explain, in the first campaign dives.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The takes and their per-sentence manifest go under out/moss-q323/.
Clips and baking: scripts/moss/render-q323-clips.sh.
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q323")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "teach_scope", [
        ("moss", "The green is your echo off the walls, at your depth.", 0.3),
        ("moss", "It fades.", 0.2),
        ("moss", "Ping again to see again.", 0),
    ]),
    ("game", "teach_decoy", [
        ("moss", "You carry three decoys.", 0.3),
        ("moss", "Throw one well away from you.", 0.3),
        ("moss", "It sinks, then clicks.", 0),
    ]),
    ("game", "teach_layer", [
        ("moss", "There's a warm layer close.", 0.3),
        ("moss", "It muffles sound, both ways.", 0.3),
        ("moss", "You'll lose me as you cross.", 0),
    ]),
    ("game", "teach_scrubber", [
        ("moss_whisper", "Hear that? Something big.", 0.2),
        ("moss_whisper", "Your scrubber and thrusters hum.", 0.15),
        ("moss_whisper", "If it comes closer, switch them off.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
