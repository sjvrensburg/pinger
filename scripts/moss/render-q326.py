#!/usr/bin/env python3
"""Q326 (one life, one bottle of air, and the way out in the recorders): the bottle's
three lines, the exit's one, the air alarms with a bottle left and with none, and the
CO2 and battery alarms without "return to the buoy".

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. The takes and their per-sentence manifest go under out/moss-q326/.
Clips and baking: scripts/moss/render-q326-clips.sh.
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q326")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "air_warning", [
        ("moss_weary", "Your air's getting thin.", 0.35),
        ("moss_weary", "Say the word, and I'll send the bottle.", 0),
    ]),
    ("game", "air_critical", [
        ("moss_alarm", "Oxygen is critical.", 0.35),
        ("moss_urgent", "Call for the bottle. Now.", 0),
    ]),
    ("game", "bottle_called", [
        ("moss_urgent", "Bottle's on its way.", 0.3),
        ("moss_urgent", "It's the only one I've got.", 0.3),
        ("moss_urgent", "It's slow, and it's loud.", 0),
    ]),
    ("game", "bottle_waiting", [
        ("moss_weary", "The bottle's down, close to where you called.", 0.35),
        ("moss_weary", "Follow the legs.", 0),
    ]),
    ("game", "exit_found", [
        ("moss_relieved", "That's all three.", 0.35),
        ("moss_relieved", "Hanne's log has a way up.", 0.35),
        ("moss_urgent", "The buoy's going in there now.", 0),
    ]),
    ("game", "bottle_aboard", [
        ("moss_relieved", "You've got it.", 0.4),
        ("moss_weary", "That's the last of the air, pilot.", 0.3),
        ("moss_weary", "Finish the job.", 0),
    ]),
    ("game", "air_warning_last", [
        ("moss_weary", "Your air's getting thin.", 0.4),
        ("moss_weary", "I've no more to send you.", 0),
    ]),
    ("game", "air_critical_last", [
        ("moss_alarm", "Oxygen is critical.", 0.35),
        ("moss_urgent", "There's no more coming. Finish it.", 0),
    ]),
    ("game", "co2_critical", [
        ("moss_alarm", "Carbon dioxide is critical.", 0.35),
        ("moss_urgent", "Get the scrubber on, and keep it on.", 0),
    ]),
    ("game", "battery_critical", [
        ("moss_alarm", "Battery's critical.", 0.3),
        ("moss_urgent", "Cut everything you can live without.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
