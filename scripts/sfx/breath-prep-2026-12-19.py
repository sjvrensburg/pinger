#!/usr/bin/env python3
"""Turn the approved MOSS-SoundEffect breath takes (Q288) into game loops.

Takes chosen by the lead on 2026-12-19: calm seed 11, heavy seed 11,
laboured seed 12, from out/breath-sfx-2026-12-19/gen.sh.

* calm: the pop at 3.80-4.05 s is cut out (20 ms crossfade).
* laboured: looped between two quiet points, 0.24 s and 7.36 s (a 7 s
  loop: no breath is overlapped by the seam crossfade).
* every take: the tail is crossfaded into the head so the loop has no seam,
  then peak-normalised to -1 dBFS and written as 16-bit 48 kHz mono.

Usage: breath-prep-2026-12-19.py TAKES_DIR OUT_DIR   (needs ffmpeg + numpy)
"""
import subprocess
import sys
import wave

import numpy as np

SR = 48000


def load(path):
    raw = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", path, "-ac", "1", "-ar", str(SR), "-f", "f32le", "-"],
        capture_output=True,
        check=True,
    ).stdout
    return np.frombuffer(raw, np.float32).astype(np.float64)


def cut(x, a_s, b_s, fade_s=0.02):
    """Remove [a, b) and crossfade the join."""
    a, b, f = int(a_s * SR), int(b_s * SR), int(fade_s * SR)
    ramp = np.linspace(0.0, 1.0, f)
    join = x[a - f : a] * (1 - ramp) + x[b - f : b] * ramp
    return np.concatenate([x[: a - f], join, x[b:]])


def seamless(x, fade_s):
    """Crossfade the tail into the head, equal power. The fade is at least
    `fade_s`, lengthened so the loop is a whole number of seconds (the
    shipped-file test wants whole 1 s cycles)."""
    whole = (len(x) - int(fade_s * SR)) // SR * SR
    f = len(x) - whole
    t = np.linspace(0.0, np.pi / 2, f)
    head = x[:f] * np.sin(t) + x[-f:] * np.cos(t)
    return np.concatenate([head, x[f:-f]])


def write(path, x):
    x = x / np.max(np.abs(x)) * 10 ** (-1 / 20)
    pcm = np.round(x * 32767).astype("<i2")
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes(pcm.tobytes())


def main(takes, out):
    calm = cut(load(f"{takes}/calm_s11.wav"), 3.80, 4.05)
    write(f"{out}/breath_calm.wav", seamless(calm, 0.25))
    heavy = load(f"{takes}/heavy_s11.wav")
    write(f"{out}/breath_heavy.wav", seamless(heavy, 0.25))
    laboured = load(f"{takes}/laboured_s12.wav")[int(0.24 * SR) : int(7.36 * SR)]
    write(f"{out}/breath_laboured.wav", seamless(laboured, 0.12))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
