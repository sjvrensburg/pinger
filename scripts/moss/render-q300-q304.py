#!/usr/bin/env python3
"""Q300, Q304: the turn for the buoy, the reworded air lines, and the whispered "something hit you" lines.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The takes and their per-sentence manifest go under out/moss-q300/.
Clips and baking: scripts/moss/render-q300-q304-clips.sh.

The three `struck_*` lines ask the pilot to go quiet, so they are whispered
(`moss_whisper`) with short pauses (the standing rule of Q296).
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q300")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    # Q300: the warning no longer sends the sub to the buoy; the turn is its own call.
    ("game", "air_warning", [
        ("moss_urgent", "Your air's getting thin.", 0.4),
        ("moss_urgent", "Keep an eye on the buoy's mark.", 0),
    ]),
    ("game", "turn_back", [
        ("moss_urgent", "You've air to reach the buoy and no more.", 0.3),
        ("moss_alarm", "Go now.", 0.3),
        ("moss_urgent", "I'll call the legs.", 0),
    ]),
    ("game", "air_critical", [
        ("moss_alarm", "Oxygen is critical.", 0.3),
        ("moss_alarm", "Get to the buoy.", 0.2),
        ("moss_alarm", "Now.", 0),
    ]),
    # Q304: something hit a sub that was not moving that fast. Whispered.
    ("game", "struck_1", [
        ("moss_whisper", "That wasn't rock!", 0.2),
        ("moss_whisper", "Something hit you!", 0.25),
        ("moss_whisper", "Go quiet!", 0),
    ]),
    ("game", "struck_2", [
        ("moss_whisper", "That was no wall, pilot!", 0.25),
        ("moss_whisper", "Kill the noise and back away!", 0),
    ]),
    ("game", "struck_3", [
        ("moss_whisper", "It's right beside you!", 0.2),
        ("moss_whisper", "Not a sound!", 0.25),
        ("moss_whisper", "Ease away.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
