#!/usr/bin/env python3
"""P6-13: hazard-specific Moss takes, using the existing local voice pipeline.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must
be running. Outputs and per-sentence provenance go under out/moss-polish/.
No coordinates: navigation remains generated from the current sector's fix.
"""
import importlib.util
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-polish")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "dive_start", [
        ("moss", "Moss on the Ostrander. Link is good.", 0.4),
        ("moss", "Check your clearances before you move.", 0),
    ]),
    ("game", "latcher", [
        ("moss_urgent", "Something's on the hull.", 0.3),
        ("moss_urgent", "Thrusters, scrubber, heater off.", 0.4),
        ("moss_urgent", "Drift until the scraping stops.", 0),
    ]),
    ("game", "air_critical", [
        ("moss_alarm", "Oxygen is critical.", 0.3),
        ("moss_alarm", "Return to the buoy. Follow the passage.", 0),
    ]),
    ("game", "co2_warning", [
        ("moss_urgent", "Carbon dioxide is rising.", 0.3),
        ("moss_urgent", "Check the scrubber.", 0),
    ]),
    ("game", "co2_critical", [
        ("moss_alarm", "Carbon dioxide is critical.", 0.3),
        ("moss_alarm", "Keep the scrubber on and return to the buoy.", 0),
    ]),
    ("game", "no_progress", [
        ("moss", "Check your approach on the scope and fathometer.", 0.4),
        ("moss", "Don't force her through rock.", 0),
    ]),
]

if __name__ == "__main__":
    voice.main()
