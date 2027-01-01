#!/usr/bin/env python3
"""Q351 (the death scenes): what Moss says as the pilot dies, once each.

`hull_lost` when the sea comes in (the hull or the Listener); `air_lost` when the
air is gone (O2 or CO2), heard from further and further off: the take is dulled and
fades here, for the cabin speaker has no filter of its own.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must be
running. Takes and manifest go under out/moss-q351/. Bake: scripts/moss/bake.sh.
"""
import importlib.util
import sys
import wave
from pathlib import Path

import numpy as np

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
voice.OUT = str(HERE.parent.parent / "out" / "moss-q351")
Path(voice.OUT).mkdir(parents=True, exist_ok=True)
voice.LINES = [
    ("game", "hull_lost", [
        ("moss_panicked", "No.", 0.5),
        ("moss_weary", "Not again.", 0),
    ]),
    ("game", "air_lost", [
        ("moss_urgent", "Stay with me, pilot.", 0.7),
        ("moss_weary", "Stay with me.", 0),
    ]),
]


def dull(path):
    """A low-pass that closes from 6 kHz to 500 Hz over the take, and a fade."""
    with wave.open(path) as w:
        sr, n = w.getframerate(), w.getnframes()
        x = np.frombuffer(w.readframes(n), np.int16).astype(np.float64) / 32768
    k = np.linspace(0, 1, n)
    cut = 6000 * (500 / 6000) ** k
    a = 1 - np.exp(-2 * np.pi * cut / sr)
    for _ in range(2):
        y = 0.0
        for i in range(n):
            y += a[i] * (x[i] - y)
            x[i] = y
    x *= 10 ** (-9 * k / 20)
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(sr)
        w.writeframes((np.clip(x, -0.98, 0.98) * 32767).astype(np.int16).tobytes())


if __name__ == "__main__":
    voice.main()
    dull(f"{voice.OUT}/game/air_lost.wav")
