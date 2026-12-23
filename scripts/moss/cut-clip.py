#!/usr/bin/env python3
"""Q327: a line that is now one sentence of a shipped take keeps that sentence's frames of the
shipped clip, so that it need not be rendered again.

Reads the shipped take and frame sheet from out/moss-q327/from/ (git: the commit before Q327) and
the new take from out/moss-q327/game/; writes a lossless 10 fps clip for scripts/moss/bake.sh.
Run with ~/venvs/echomimic/bin/python. Usage: cut-clip.py ID OUT.mkv
"""
import importlib.util
import subprocess
import sys
import wave
from pathlib import Path

import numpy as np
from PIL import Image

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("q327", Path(__file__).resolve().parent / "render-q327.py")
q327 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(q327)
W, H, FPS, SR = 160, 120, 10, q327.SR


def samples(path):
    with wave.open(str(path)) as w:
        return np.frombuffer(w.readframes(w.getnframes()), "<i2").astype(np.float32) / 32768


name, out = sys.argv[1:]
_, [(kind, source, n, count)] = q327.LINES[name]
assert kind == "take"
old, new = samples(q327.OUT / "from" / f"{source}.wav"), samples(q327.OUT / "game" / f"{name}.wav")
cuts = q327.cuts(source, old, count)
first, last = cuts[n], cuts[n + 1]
shift = (first + q327.edges(old[first:last])[0] - q327.edges(new)[0]) / SR
sheet = np.asarray(Image.open(q327.OUT / "from" / f"{source}.png").convert("L"))
# Never into the sentences beside it: its mouth rests there.
low, high = int(np.ceil(first / SR * FPS)), int(last / SR * FPS) - 1
frames = []
for i in range(int(len(new) / SR * FPS)):
    k = min(max(round(i + shift * FPS), low), high)
    y, x = k // 10 * H, k % 10 * W
    frames.append(sheet[y:y + H, x:x + W].tobytes())
subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "gray", "-s", f"{W}x{H}",
                "-r", str(FPS), "-i", "-", "-c:v", "ffv1", out], input=b"".join(frames), check=True)
print(f"{name}: {len(frames)} frames, from {shift:.2f} s of {source} (its part ends at {last / SR:.2f} s)")
