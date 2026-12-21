#!/usr/bin/env python3
"""Q314: what the amber lines on the scope are, said the first time a ping lights some.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The take and its per-sentence manifest go under out/moss-q314/.
Clip and baking: scripts/moss/render-q314-clips.sh.
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q314")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "amber_lines", [
        ("moss", "See the amber lines?", 0.3),
        ("moss", "That's rock above you, or below.", 0.35),
        ("moss", "Mind it when you change depth.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
