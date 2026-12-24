#!/usr/bin/env python3
"""Draws the game's icon: the round sonar scope, its sweep and the eel (Q338).

    scripts/make-icon.py        writes packaging/icon/pinger.png (256 px) and pinger.ico

Needs Pillow and numpy. Our own drawing, no third-party material.
"""
from pathlib import Path

import numpy as np
from PIL import Image

OUT = Path(__file__).resolve().parent.parent / "packaging" / "icon"
N = 1024
TEAL = np.array([0.36, 1.0, 0.86])
AMBER = np.array([1.0, 0.72, 0.30])
SWEEP = np.radians(52)


def smooth(edge0, edge1, x):
    t = np.clip((x - edge0) / (edge1 - edge0), 0, 1)
    return t * t * (3 - 2 * t)


def draw():
    y, x = np.mgrid[0:N, 0:N] + 0.5
    x, y = x / N * 2 - 1, 1 - y / N * 2
    r, a = np.hypot(x, y), np.arctan2(y, x)
    line = lambda d, w: 1 - smooth(w * 0.6, w * 1.4, np.abs(d))

    scope = 1 - smooth(0.80, 0.812, r)
    light = np.zeros_like(r) + 0.05
    for ring in (0.27, 0.54):
        light += 0.30 * line(r - ring, 0.011)
    light += 0.16 * (line(x, 0.008) + line(y, 0.008))
    # The sweep turns clockwise and leaves its light behind it.
    behind = np.mod(a - SWEEP, 2 * np.pi)
    light += 0.62 * np.exp(-behind / 0.55) * (0.35 + 0.65 * r)
    arm = np.abs(np.sin(a - SWEEP)) * r
    light += np.where(np.cos(a - SWEEP) > 0, line(arm, 0.014), 0)
    rgb = (light * scope)[..., None] * TEAL

    # The eel: a wave of blobs that thins towards the tail.
    s = np.linspace(0, 1, 90)
    ex, ey = -0.60 + 0.72 * s, -0.33 + 0.13 * np.sin(s * 7.2 + 0.4) + 0.06 * s
    width = 0.062 * (1 - 0.82 * (1 - s)) * np.where(s > 0.9, 1 - 2.5 * (s - 0.9), 1)
    d = np.full_like(r, 9.0)
    for px, py, w in zip(ex, ey, width):
        d = np.minimum(d, np.hypot(x - px, y - py) - w)
    body, glow = 1 - smooth(-0.006, 0.006, d), 0.45 * np.exp(-np.clip(d, 0, None) / 0.05)
    k = np.clip(body + glow, 0, 1)[..., None] * scope[..., None]
    rgb = rgb * (1 - k) + k * AMBER

    # The bezel.
    bezel = smooth(0.80, 0.812, r) * (1 - smooth(0.955, 0.967, r))
    shade = 0.20 + 0.16 * y + 0.35 * line(r - 0.822, 0.012)
    rgb += (bezel * shade)[..., None] * np.array([0.55, 0.85, 0.85])
    alpha = 1 - smooth(0.955, 0.967, r)
    rgb = np.clip(rgb + np.array([0.004, 0.022, 0.028]), 0, 1) ** (1 / 1.35)
    px = np.dstack([rgb, alpha])
    return Image.fromarray((px * 255 + 0.5).astype(np.uint8), "RGBA")


if __name__ == "__main__":
    big = draw()
    OUT.mkdir(parents=True, exist_ok=True)
    big.resize((256, 256), Image.LANCZOS).save(OUT / "pinger.png", optimize=True)
    big.save(OUT / "pinger.ico", sizes=[(n, n) for n in (16, 24, 32, 48, 64, 128, 256)])
    print(f"wrote {OUT}/pinger.png and pinger.ico")
