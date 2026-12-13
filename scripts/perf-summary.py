#!/usr/bin/env python3
"""Summarise a `pinger --perf-log` CSV (P6-07) as the Markdown tables of docs/perf.md.

    scripts/perf-summary.py LOG.csv [--state Dive] [--skip N]

Only rows whose fixed tick advanced since the previous row count (a paused or
finished replay, a held menu, an idle agent server are left out). --state keeps
rows of one AppState; --skip drops the first N such rows (warm-up).

Per metric: the mean over the frames (or ticks), the 95th percentile of the
per-second p95 values, and the largest single frame. Memory and counts:
start, end, min and max.
"""

import argparse
import csv
import math
import sys

TIMES = [
    ("frame_ms", "Frame interval (vsync included)", "frames"),
    ("main_ms", "Main schedule, CPU", "frames"),
    ("fixed_ms", "Fixed tick (rules), CPU, per tick", "fixed_ticks"),
    ("update_ms", "Update + PostUpdate, CPU", "frames"),
    ("gpu_total", "GPU, all timed passes", "gpu_frames"),
    ("gpu_wave", "GPU wave work (copies, FDTD, phosphor)", "gpu_frames"),
    ("gpu_fdtd", "GPU FDTD substeps + listeners", "gpu_frames"),
    ("gpu_phosphor", "GPU phosphor update", "gpu_frames"),
    ("gpu_crt", "GPU CRT composite (2D opaque pass)", "gpu_frames"),
    ("gpu_2d", "GPU 2D transparent pass (text, sprites)", "gpu_frames"),
    ("gpu_ui", "GPU bevy_ui pass", "gpu_frames"),
    ("gpu_post", "GPU tonemapping + upscaling", "gpu_frames"),
]
LEVELS = [
    "entities", "images", "meshes", "materials", "fonts", "audio_samples",
    "rss_mb", "proc_vram_mb", "proc_gtt_mb", "sys_vram_mb", "sys_gtt_mb", "loadavg",
    "runq_wait_ms",
]


def num(row, key):
    v = row.get(key, "")
    try:
        return float(v)
    except ValueError:
        return None


def pct(values, p):
    if not values:
        return None
    s = sorted(values)
    return s[max(1, math.ceil(p / 100 * len(s))) - 1]


def fmt(v, d=3):
    return "-" if v is None else f"{v:.{d}f}"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("log")
    ap.add_argument("--state")
    ap.add_argument("--skip", type=int, default=0)
    a = ap.parse_args()
    with open(a.log, newline="") as f:
        rows = [r for r in csv.DictReader(f) if r.get("wall_s") != "wall_s"]
    kept, last_tick = [], None
    for r in rows:
        t = num(r, "tick")
        if last_tick is not None and t is not None and t > last_tick:
            if a.state is None or r.get("state") == a.state:
                kept.append(r)
        last_tick = t
    kept = kept[a.skip:]
    if not kept:
        sys.exit("perf-summary: no rows with advancing ticks")
    wall = num(kept[-1], "wall_s") - num(kept[0], "wall_s")
    ticks = num(kept[-1], "tick") - num(kept[0], "tick")
    frames = num(kept[-1], "frames") - num(kept[0], "frames")
    hitches = sum(num(r, "hitches") or 0 for r in kept)
    print(f"{len(kept)} rows, {wall:.0f} wall s, {ticks:.0f} ticks ({ticks / 60:.0f} game s), "
          f"{frames:.0f} frames ({frames / wall if wall else 0:.1f} fps), {hitches:.0f} frames over 25 ms\n")
    print("| Measure | Mean | p95 (per-second p95s) | Max |")
    print("|---|---|---|---|")
    for key, label, weight in TIMES:
        # "frames" is cumulative; every row covers the same number of frames.
        means = [(num(r, f"{key}_mean"), 1 if weight == "frames" else (num(r, weight) or 0)) for r in kept]
        means = [(m, w) for m, w in means if m is not None and w > 0]
        if not means:
            continue
        mean = sum(m * w for m, w in means) / sum(w for _, w in means)
        p95 = pct([v for v in (num(r, f"{key}_p95") for r in kept) if v is not None], 95)
        mx = max(v for v in (num(r, f"{key}_max") for r in kept) if v is not None)
        print(f"| {label} | {fmt(mean)} | {fmt(p95)} | {fmt(mx)} |")
    print("\n| Level | Start | End | Min | Max |")
    print("|---|---|---|---|---|")
    for key in LEVELS:
        v = [x for x in (num(r, key) for r in kept) if x is not None]
        if v:
            print(f"| {key} | {fmt(v[0], 1)} | {fmt(v[-1], 1)} | {fmt(min(v), 1)} | {fmt(max(v), 1)} |")


if __name__ == "__main__":
    main()
