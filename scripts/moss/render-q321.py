#!/usr/bin/env python3
"""Q321: Moss's three story lines, one opening each campaign dive (docs/design/story-short.md).

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The takes and their per-sentence manifest go under out/moss-q321/.
Clips and baking: scripts/moss/render-q321-clips.sh.
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q321")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "story_1", [
        ("moss", "Moss on the Ostrander.", 0.4),
        ("moss", "The Tern's pilot was Hanne Strand.", 0.3),
        ("moss_weary", "I trained her.", 0.4),
        ("moss", "Bring her recorders home.", 0),
    ]),
    ("game", "story_2", [
        ("moss", "Ines played what you brought up.", 0.3),
        ("moss_weary", "Something knocked on the Tern's hull.", 0.4),
        ("moss_urgent", "Ping as little as you can.", 0),
    ]),
    ("game", "story_3", [
        ("moss_weary", "This is where Hanne went quiet.", 0.4),
        ("moss_weary", "Her last recorder's down there.", 0.3),
        ("moss", "Bring it home.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
