#!/usr/bin/env python3
"""Q292: Moss's no-progress nudges that name the cause, using the existing local voice pipeline.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The takes and their per-sentence manifest go under out/moss-q292/.
Clips and baking: scripts/moss/render-q290-q292-clips.sh.
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q292")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "no_progress_high", [
        ("moss", "You're over it, but high.", 0.3),
        ("moss", "Take her down.", 0),
    ]),
    ("game", "no_progress_low", [
        ("moss", "You're under it.", 0.3),
        ("moss", "Bring her up.", 0),
    ]),
    ("game", "no_progress_away", [
        ("moss", "You're heading the wrong way.", 0.3),
        ("moss", "Come about, and follow my call.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
