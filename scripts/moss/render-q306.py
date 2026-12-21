#!/usr/bin/env python3
"""Q306: the low-battery line without the buoy, and the critical one that sends the sub there.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The takes and their per-sentence manifest go under out/moss-q306/.
Clips and baking: scripts/moss/render-q306-clips.sh.
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q306")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "low_battery", [
        ("moss_urgent", "Your battery's low.", 0.4),
        ("moss_urgent", "Cut what you don't need.", 0),
    ]),
    ("game", "battery_critical", [
        ("moss_alarm", "Battery's critical.", 0.3),
        ("moss_alarm", "Head for the buoy.", 0.3),
        ("moss_urgent", "I'll call the legs.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
