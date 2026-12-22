#!/usr/bin/env python3
"""Q319: the Listener's warning line says how to leave: quiet, on the last leg, ping once clear.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The takes and their per-sentence manifest go under out/moss-q319/.
Clips and baking: scripts/moss/render-q319-clips.sh.
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q319")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "listener_warning", [
        ("moss_whisper", "That's its warning!", 0.15),
        ("moss_whisper", "Go quiet, follow your last leg.", 0.15),
        ("moss_whisper", "Ping when you're clear.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
