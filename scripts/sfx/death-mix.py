#!/usr/bin/env python3
"""Q351: the takes of the death scenes, mixed to the times of assets/tuning/death_scene.ron.

Usage: ~/venvs/echomimic/bin/python scripts/sfx/death-mix.py RAWDIR
RAWDIR holds the raw sounds of scripts/sfx/death-gen.sh; the rest are the game's own.
Writes assets/audio/death/{hull,listener,air,power}.wav: 10 s, mono, 48 kHz. The hull
bus plays them at 0 dB. Moss's line starts 1 s in and must stay plain to hear: the
water loses its middle, where his voice lies, until he is done. Change these times and the RON's together.
"""
import re
import sys
import wave
from pathlib import Path

import numpy as np
import pyloudnorm as pyln
from scipy import signal
from scipy.ndimage import gaussian_filter1d
from scipy.signal import butter, sosfilt, sosfiltfilt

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
BURST = [level(raw(f"burst-{k}"), -11) for k in (1, 2, 3)]
FLOOD = level(raw("inrush-2"), -12)
DULL = low(level(raw("inrush-1"), -12), 260)
UNDER = level(raw("under-1"), -20)
BUCKLE = [level(raw("buckle-1"), -14), level(raw("buckle-2"), -14)]
BITE = [level(part(raw("bite-1"), 0, 1.4, 0.05), -11), level(part(raw("bite-2"), 0, 2.6, 0.05), -11)]


def onset(x, db=-20):
    """`x` from where it first gets loud."""
    near = np.abs(x) > 10 ** (db / 20) * np.abs(x).max()
    return x[max(0, int(np.argmax(near)) - int(0.01 * SR)) :]


def room(x, start, end, share=0.85):
    """Room for a voice: most of 400-3600 Hz goes between `start` and `end`."""
    band = sosfiltfilt(butter(2, (400, 3600), "band", fs=SR, output="sos"), x)
    t = np.arange(len(x)) / SR
    return x - share * np.interp(t, [start - 0.15, start, end, end + 0.25], [0, 1, 1, 0]) * band


# When each hole opens in the flood's film (scripts/flood/sim.py).
HOLES = (0.07, 0.95, 1.7)


def sea(m, out):
    """The sea bursts in through every hole; over the pilot's head from about 2.5 s."""
    water = Mix()
    for k, at in enumerate(HOLES):
        x = part(onset(BURST[k % 3]), 0, 4.0, 0.01)
        water.add(x * env(len(x), [(0, 3), (0.5, 0), (2.2, -2), (3.2, -16), (4, -40)]), at, (1, -2, -2)[k])
    flood = part(FLOOD, 1.5, 4.0, 0.3)
    water.add(flood * env(len(flood), [(0, -14), (1.0, 0), (2.2, 1), (3.0, -14), (4, -40)]), 0.3)
    m.add(room(water.x, 1.0, 3.2))
    breath = part(own("breath_laboured"), 0, 1.9, 0.1)
    m.add(breath * env(len(breath), [(0, -2), (1.5, 2), (1.9, -20)]), 0.5)
    # Under it the roar goes dull, then far away.
    m.add(DULL * env(len(DULL), [(0, -60), (1.4, -30), (2.4, 0), (3.6, -3), (5.2, -16), (7, -34), (8, -50)]), 0.4)
    m.add(part(UNDER, 0, 5.6, 0.5), 2.7, 0)
    for name, at in out.items():
        m.add(TUBE, at, 5 if name == "sonar" else -4)


WET_END = [(0, 0), (7.4, 0), (8.2, -50), (8.3, -120), (10, -120)]


def hull():
    out, blows = times("hull")
    m = Mix()
    m.add(own("impact_thud"), blows[0], 0)
    m.add(part(BUCKLE[1], 0, 2.2, 0.02) * env(int(2.2 * SR), [(0, 3), (0.9, -3), (1.2, -12), (2.2, -24)]), blows[0])
    m.add(part(BUCKLE[0], 0, 4.5, 0.05), blows[1], 0)
    m.add(own("hull_creak"), 5.3, -12)
    sea(m, out)
    m.write("hull", WET_END)


def listener():
    out, blows = times("listener")
    m = Mix()
    for i, at in enumerate(blows):
        bite = BITE[(i + 1) % 2]
        m.add(bite * env(len(bite), [(0, 3), (0.5, 0), (0.9, -12), (2.6, -24)]), at)
        m.add(own("impact_thud"), at, -4)
    m.add(own("listener_kill"), 0.15, -5)
    m.add(part(BUCKLE[0], 0, 4.0, 0.1), blows[-1] + 0.5, -2)
    sea(m, out)
    m.write("listener", WET_END)


def heart(beats):
    """A heartbeat felt more than heard, at the given seconds."""
    x = np.zeros(int(LENGTH * SR))
    t = np.arange(int(0.22 * SR)) / SR
    thump = np.sin(2 * np.pi * (48 + 26 * np.exp(-t / 0.02)) * t) * np.exp(-t / 0.05) * (1 - np.exp(-t / 0.004))
    for at, db, lag in beats:
        for late, less in ((0.0, 0.0), (lag, -4.0)):
            a = int((at + late) * SR)
            x[a : a + len(t)] += thump[: len(x) - a] * 10 ** ((db + less) / 20)
    return x


# The foley's level of the laboured loop (assets/audio/foley.ron `laboured_db`).
LABOURED_DB = -4


def same_throat(x, like, amount=0.8):
    """`x` with the long-term colour of `like`, so that two takes are one person in one place."""
    def colour(a):
        power = np.mean(np.abs(signal.stft(a, SR, nperseg=2048)[2]) ** 2, axis=1)
        return np.exp(gaussian_filter1d(np.log(power + 1e-12), 12))
    gain = np.clip((colour(like) / colour(x)) ** (amount / 2), 0.1, 10)
    spectrum = signal.stft(x, SR, nperseg=2048)[2] * gain[:, None]
    return signal.istft(spectrum, SR, nperseg=2048)[1][: len(x)]


def air():
    m = Mix()
    # The breath that has been in the cabin for minutes goes on, and gets worse: the
    # scene takes it over at its own level while the foley's fades (`cabin_s`).
    own_breath = own("breath_laboured")
    going = part(own_breath, 0.0, 3.7, 0.5)
    m.add(going * env(len(going), [(0, 0), (1.5, 1), (3.0, 3), (3.7, 1)]), 0, LABOURED_DB)
    # The throat closes: long thin pulls for air that hardly comes. No voice in any of it.
    loud = pyln.Meter(SR).integrated_loudness(own_breath) + LABOURED_DB
    pull = level(same_throat(raw("strain-1"), own_breath), loud + 5)
    for start, length, at, db in ((0.0, 1.3, 1.9, -9), (2.0, 1.4, 3.1, -4), (4.2, 1.6, 4.6, -1)):
        m.add(part(pull, start, length, 0.4), at, db)
    # And the last of it.
    last = level(same_throat(raw("fading-3"), own_breath), loud - 2)
    for start, length, at, db in ((2.25, 1.2, 6.25, 0), (6.0, 1.1, 7.45, -4)):
        m.add(part(last, start, length, 0.15), at, db)
    # The heart races, then it cannot keep up. It comes up from nothing.
    at, gap, beats = 0.3, 0.5, []
    while at < 8.3:
        rise = min(0.0, -16 + 8 * at)
        beats.append((at, rise - 9 if at < 5 else -9 - 2.4 * (at - 5), 0.42 * min(gap, 0.6)))
        at, gap = at + gap, gap * (0.98 if at < 4 else 1.15)
    m.add(heart(beats))
    t = np.arange(int(LENGTH * SR)) / SR
    m.add(np.sin(2 * np.pi * 5600 * t) * env(len(t), [(0, -80), (1.5, -56), (5.5, -42), (7.0, -52), (7.6, -120)]))
    m.write("air", [(0, 0), (8.5, 0), (8.8, -60), (8.9, -120), (10, -120)])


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
