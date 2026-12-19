#!/usr/bin/env python3
"""Q290: Moss's "recorder in reach" take, using the existing local voice pipeline.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The take and its per-sentence manifest go under out/moss-q290/.
Clip and baking: scripts/moss/render-q290-q292-clips.sh.
"""
import importlib.util
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q290")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "recorder_in_reach", [
        ("moss", "You're on it.", 0.3),
        ("moss", "Hold her still and use the arm.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
