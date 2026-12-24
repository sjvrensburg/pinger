#!/usr/bin/env python3
"""Q333: the heater is gone, so Moss no longer asks for it to be switched off.

The first and last sentence of the shipped `latcher` take stay; the middle one is recorded again.
Reads the shipped take from out/moss-q333/from/latcher.wav (copy it there first, or take it from
git: the commit before this one) and writes out/moss-q333/game/latcher.wav.
Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must be running.
Clip and baking: scripts/moss/render-q333-clips.sh.
"""
import importlib.util
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("q327", HERE / "render-q327.py")
q327 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(q327)
q327.OUT = HERE.parent.parent / "out" / "moss-q333"
q327.LINES = {
    "latcher": (q327.URGENT, [("take", "latcher", 0, 3), (q327.H, "Thrusters and scrubber."), ("take", "latcher", 2, 3)]),
}

if __name__ == "__main__":
    q327.main()
