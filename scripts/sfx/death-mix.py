#!/usr/bin/env python3
"""Q351: the takes of the death scenes, mixed to the times of assets/tuning/death_scene.ron.

Usage: ~/venvs/echomimic/bin/python scripts/sfx/death-mix.py RAWDIR
RAWDIR holds the raw sounds of scripts/sfx/death-gen.sh; the rest are the game's own.
Writes assets/audio/death/{hull,listener,air,power}.wav: 10 s, mono, 48 kHz. The hull
bus plays them at 0 dB. Moss's line starts 1 s in and must stay plain to hear: the
water is kept down until he is done. Change these times and the RON's together.
"""
import re
import sys
import wave
from pathlib import Path

import numpy as np
import pyloudnorm as pyln
from scipy.signal import butter, sosfilt

SR, LENGTH = 48000, 10.0
ROOT = Path(__file__).resolve().parents[2]
RAW = Path(sys.argv[1])
OUT = ROOT / "assets/audio/death"


def load(path):
    with wave.open(str(path)) as w:
        assert w.getframerate() == SR and w.getsampwidth() == 2, path
        x = np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(np.float64) / 32768
        return x.reshape(-1, w.getnchannels()).mean(1)


def raw(name):
    return load(RAW / f"{name}.wav")


def own(name):
    return load(ROOT / f"assets/audio/{name}.wav")


def env(n, points):
    """A level curve from (seconds, dB) points."""
    t, db = zip(*points)
    return 10 ** (np.interp(np.arange(n) / SR, t, db) / 20)


def part(x, start=0.0, length=None, fade=0.02):
    a = int(start * SR)
    y = x[a : None if length is None else a + int(length * SR)].copy()
    k = min(int(fade * SR), len(y) // 2)
    y[:k] *= np.linspace(0, 1, k)
    y[-k:] *= np.linspace(1, 0, k)
    return y


def low(x, hz):
    return sosfilt(butter(4, hz, "low", fs=SR, output="sos"), x)


def level(x, lufs):
    """To a loudness, whatever the take came at."""
    return x * 10 ** ((lufs - pyln.Meter(SR).integrated_loudness(x)) / 20)


class Mix:
    def __init__(self):
        self.x = np.zeros(int(LENGTH * SR))

    def add(self, y, at=0.0, db=0.0):
        a = int(at * SR)
        y = y[: len(self.x) - a]
        self.x[a : a + len(y)] += y * 10 ** (db / 20)

    def write(self, name, points, peak=0.89):
        x = self.x * env(len(self.x), points)
        x = np.tanh(x * 1.1) / 1.1
        x *= min(1.0, peak / np.abs(x).max())
        OUT.mkdir(parents=True, exist_ok=True)
        with wave.open(str(OUT / f"{name}.wav"), "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(SR)
            w.writeframes((x * 32767).astype(np.int16).tobytes())
        m = pyln.Meter(SR, block_size=0.4)
        half = [m.integrated_loudness(x[int(i * SR) : int((i + 1) * SR)]) for i in range(10)]
        print(f"{name:9s} peak {20 * np.log10(np.abs(x).max()):.1f} dB, LUFS by the second:",
              " ".join(f"{v:.0f}" if np.isfinite(v) else "-" for v in half))


def times(script):
    """The seconds at which `script`'s screens go out, and the sonar's."""
    ron = (ROOT / "assets/tuning/death_scene.ron").read_text()
    body = ron[ron.index(f"\n    {script}: (") :]
    body = body[: body.index("\n    ),")]
    out = {k: float(v) for k, v in re.findall(r"(\w+)_out_s: Some\(([\d.]+)\)", body)}
    blows = [float(v) for v in re.search(r"blows_s: \[(.*?)\]", body)[1].split(",") if v.strip()]
    return out, blows


TUBE = level(part(raw("tube-1"), 0, 1.5), -24)
FLOOD = level(raw("inrush-2"), -14)
DULL = low(level(raw("inrush-1"), -12), 260)
UNDER = level(raw("under-1"), -20)
BUCKLE = [level(raw("buckle-1"), -14), level(raw("buckle-2"), -14)]
BITE = [level(part(raw("bite-1"), 0, 1.4, 0.05), -11), level(part(raw("bite-2"), 0, 2.6, 0.05), -11)]


def sea(m, out):
    """The sea comes in; over the pilot's head from about 5 s."""
    hiss = part(own("leak_hiss"), 0, 7.0, 0.4)
    m.add(hiss * env(len(hiss), [(0, -20), (1, -16), (3, -12), (5, -14), (5.8, -60)]), 0.2)
    n = len(FLOOD)
    m.add(FLOOD * env(n, [(0, -26), (0.6, -13), (2.3, -11), (3.3, 0), (4.6, 1), (5.4, -12), (6, -60)]), 0.7)
    m.add(DULL * env(len(DULL), [(0, -60), (3.6, -30), (4.8, 0), (7, -6), (8, -14)]), 0.4)
    m.add(part(UNDER, 0, 5.5, 0.5), 4.3, -1)
    breath = part(own("breath_laboured"), 0, 4.1, 0.1)
    m.add(breath * env(len(breath), [(0, -14), (2, -9), (3.6, -5), (4.1, -30)]), 1.2)
    for name, at in out.items():
        m.add(TUBE, at, 4 if name == "sonar" else -3)


def hull():
    out, blows = times("hull")
    m = Mix()
    m.add(own("impact_thud"), blows[0], -2)
    m.add(part(BUCKLE[1], 0, 2.2, 0.3) * env(int(2.2 * SR), [(0, 2), (0.9, -3), (1.2, -14), (2.2, -24)]), blows[0])
    m.add(part(BUCKLE[0], 0, 4.5, 0.1), blows[1], 1)
    m.add(own("hull_creak"), 5.6, -12)
    sea(m, out)
    m.write("hull", [(0, 0), (7.6, 0), (8.5, -50), (8.6, -120), (10, -120)])


def listener():
    out, blows = times("listener")
    m = Mix()
    for i, at in enumerate(blows):
        m.add(BITE[(i + 1) % 2] * env(len(BITE[(i + 1) % 2]), [(0, 2), (0.5, 0), (0.9, -12), (2.6, -24)]), at)
        m.add(own("impact_thud"), at, -6)
    m.add(own("listener_kill"), 0.15, -6)
    m.add(part(BUCKLE[0], 0, 4.0, 0.1), blows[-1] + 0.5, -2)
    sea(m, out)
    m.write("listener", [(0, 0), (7.6, 0), (8.5, -50), (8.6, -120), (10, -120)])


def heart(beats):
    """A heartbeat felt more than heard, at the given seconds."""
    x = np.zeros(int(LENGTH * SR))
    t = np.arange(int(0.22 * SR)) / SR
    thump = np.sin(2 * np.pi * (48 + 26 * np.exp(-t / 0.02)) * t) * np.exp(-t / 0.05) * (1 - np.exp(-t / 0.004))
    for at, db in beats:
        for lag, less in ((0.0, 0.0), (0.24, -4.0)):
            a = int((at + lag) * SR)
            x[a : a + len(t)] += thump[: len(x) - a] * 10 ** ((db + less) / 20)
    return x


def air():
    m = Mix()
    breath = level(raw("breath-1"), -22)
    breath = part(breath, 0.8, 8.0, 0.3)
    m.add(breath * env(len(breath), [(0, -7), (3.2, -6), (4, 0), (7.4, -2), (8, -20)]), 0)
    at, gap, beats = 0.4, 0.85, []
    while at < 8.4:
        beats.append((at, -9 - 0.9 * at))
        at, gap = at + gap, gap * 1.11
    m.add(heart(beats))
    t = np.arange(int(LENGTH * SR)) / SR
    m.add(np.sin(2 * np.pi * 5600 * t) * env(len(t), [(0, -80), (1.5, -52), (5.5, -40), (7.0, -52), (7.6, -120)]))
    m.write("air", [(0, 0), (8.4, 0), (8.8, -60), (8.9, -120), (10, -120)])


def power():
    out, _ = times("power")
    m = Mix()
    down = level(raw("down-1"), -20)
    m.add(down * env(len(down), [(0, 0), (4.5, -2), (5.5, -20), (7, -60)]), 0.0)
    for name, at in out.items():
        m.add(TUBE, at + 0.3, 5 if name == "sonar" else 0)
    breath = level(own("breath_heavy"), -24)
    m.add(part(breath, 5.2, 3.7, 0.15), 5.4)
    m.add(own("hull_creak"), 6.9, -16)
    m.write("power", [(0, 0), (8.9, 0), (9.2, -60), (9.3, -120), (10, -120)])


if __name__ == "__main__":
    hull()
    listener()
    air()
    power()
