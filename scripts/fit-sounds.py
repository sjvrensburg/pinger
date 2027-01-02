#!/usr/bin/env python3
"""Fit raw MOSS-SoundEffect takes into the game's sound files (P5-11).

    scripts/fit-sounds.py SEED1_DIR REDO_DIR [OUT_DIR]

SEED1_DIR holds the seed-1 takes, one per sound, named after it
(`ping_tick.wav`, ...), generated with exactly the prompts and lengths of the
table in docs/design/signatures.md ("MOSS-SoundEffect prompts"). REDO_DIR holds
the re-prompted takes `<name>-s<seed>.wav` (vent_hiss,
clatter_click, condensation_drip, manipulator_whine, air_drone, siltback_rush) and the creature
takes re-prompted to sound alive, `<name>-alive-s<seed>.wav` (chatterer_click,
latcher_scrape, listener_presence, listener_warning, listener_kill). OUT_DIR defaults to assets/audio. The raw
takes are not in the repository: regenerate them from the prompt and seed in
assets/LICENSES.md ("Generated audio").

What it does, per sound (the table SOUNDS below; every edit is listed in
assets/LICENSES.md):

* one-shots: find the onset (first 1 ms window within 36 dB of the loudest),
  keep 2 ms before it, keep `keep_s` seconds, raised-cosine fade-out over the
  last `fade_s` (a 1 ms fade-in where the take starts at full level);
  `vent_hiss` also gets the sheet's "thins out" decay (the take holds steady);
* loops: take `length_s` seconds (or the best of a few) from `start_s` (or the
  best start in a range), nudged by at most `nudge_s` so the seam matches best
  (waveform correlation; for sparse sounds the quietest seam just before a
  strong event, so the loop starts on one), then crossfade the `xfade_s` that
  follow the cut into the start (equal-gain when the two sides correlate,
  equal-power when they do not) and drop them. The length stays a whole
  number of the sheet's cycles (seconds, pump strokes, 0.8 s Latcher knocks,
  4 s Listener swells) to within the nudge;
* `condensation_drip`: the cleanest single drop of the take (highest ratio of
  the drop to the noise around it), as a one-shot; the foley spaces them;
* `match`: the Listener's warning call and kill are equalised towards its
  voice (the fitted `listener_presence`), so the three read as one creature
  (Q247): a zero-phase EQ that moves the sound's long-term average spectrum
  (third-octave smoothed) `MATCH_STRENGTH` of the way to the voice's, shape
  only, at most `MATCH_CLAMP_DB` either way, between 30 Hz and 6 kHz, with
  the rumble under 28 Hz rolled off;
* `band_hz`, `level_s`, `peak_over_rms_db` (the Siltback's rush, Q356): the
  take is band-limited, its slow swell is evened out (gain from the RMS of
  a `level_s` Hann window) so that it loops as one steady sound, and after
  the cut its sharpest peaks are turned down (a 5 ms gain curve, no
  clipping) to at most that far over the RMS. The game levels files by
  their peak, so without this a spiky take plays too quiet;
* everything: mono, DC removed, peak-normalised to -1 dBFS, 16-bit PCM at the
  take's rate (48 kHz). The game re-normalises on load (audio/wav.rs).

It prints each result (length, loop points, seam metrics) and fails if a loop
seam is rougher than the rest of the loop. Needs numpy.
"""

import itertools
import sys
import wave
from pathlib import Path

import numpy as np

# name: (source, settings). Source "seed1:<file>" or "redo:<file>".
SOUNDS = {
    # --- one-shots -----------------------------------------------------
    "ping_tick": ("seed1:ping_tick.wav", dict(keep_s=0.15, fade_s=0.03)),
    "ping_sweep": ("seed1:ping_sweep.wav", dict(keep_s=0.62, fade_s=0.03)),
    "clatter_launch": ("seed1:clatter_launch.wav", dict(keep_s=0.45, fade_s=0.1)),
    "vent_hiss": ("redo:vent_hiss-s2.wav", dict(keep_s=2.0, fade_s=0.02, thin_from_s=0.3)),
    "flood_rush": ("seed1:flood_rush.wav", dict(keep_s=2.0, fade_s=0.5)),
    "manipulator_whine": ("redo:manipulator_whine-s2.wav", dict(keep_s=1.5, fade_s=0.08)),
    "hull_creak": ("seed1:hull_creak.wav", dict(keep_s=1.6, fade_s=0.3)),
    "impact_thud": ("seed1:impact_thud.wav", dict(keep_s=0.8, fade_s=0.2)),
    "clatter_click": ("redo:clatter_click-s4.wav", dict(keep_s=0.12, fade_s=0.03)),
    "condensation_drip": ("redo:condensation_drip-s4.wav", dict(drip=True, keep_s=0.3, fade_s=0.12)),
    "chatterer_click": ("redo:chatterer_click-alive-s1.wav", dict(keep_s=0.28, fade_s=0.03)),
    # --- loops ---------------------------------------------------------
    "scrubber_hum": ("seed1:scrubber_hum.wav", dict(loop=True, length_s=8.0, start_s=(0.5,), nudge_s=0.02, xfade_s=0.1)),
    "thruster_hum": ("seed1:thruster_hum.wav", dict(loop=True, length_s=8.0, start_s=(0.5,), nudge_s=0.02, xfade_s=0.1)),
    "cavitation": ("seed1:cavitation.wav", dict(loop=True, length_s=8.0, start_s=(0.5,), nudge_s=0.005, xfade_s=0.1)),
    # Runs 1.5 s, rests 0.5 s: three 2 s cycles, cut in a rest.
    "pump_loop": ("seed1:pump_loop.wav", dict(loop=True, length_s=6.0, start_s=(1.75,), nudge_s=0.005, xfade_s=0.05)),
    "leak_hiss": ("seed1:leak_hiss.wav", dict(loop=True, length_s=8.0, start_s=(0.5,), nudge_s=0.005, xfade_s=0.1)),
    # 13 or 14 knock cycles of 0.8 s. Sparse: the seam goes where it is
    # quiet, just before a strong event, so the loop starts on one (the
    # sheet: "starting on a knock"; the bearing test hears it at once).
    "latcher_scrape": ("redo:latcher_scrape-alive-s3.wav", dict(loop=True, length_s=(11.2, 10.4), start_s=np.arange(0.0, 2.4, 0.005), nudge_s=0.0, xfade_s=0.1, seam="event")),
    # Three 4 s swells.
    "listener_presence": ("redo:listener_presence-alive-s2.wav", dict(loop=True, length_s=12.0, start_s=(2.0,), nudge_s=0.0, xfade_s=0.25)),
    # Five whole seconds of a steady motor (Q326).
    "air_drone": ("redo:air_drone-s11.wav", dict(loop=True, length_s=5.0, start_s=(0.4,), nudge_s=0.02, xfade_s=0.1)),
    # Three whole seconds of the belly dragged over gravel (Q356).
    "siltback_rush": ("redo:siltback_rush-s1.wav", dict(loop=True, length_s=3.0, start_s=(3.4, 3.45, 3.5), nudge_s=0.02, xfade_s=0.1, band_hz=(130.0, 1500.0), level_s=1.0, peak_over_rms_db=11.5)),
    # --- the Listener's other sounds, matched to its voice (after it) ----
    "listener_warning": ("redo:listener_warning-alive-s3.wav", dict(keep_s=2.9, fade_s=0.15, match="listener_presence")),
    "listener_kill": ("redo:listener_kill-alive-s1.wav", dict(keep_s=1.8, fade_s=0.4, match="listener_presence")),
}

PEAK_DBFS = -1.0
# `match`: how far towards the voice's spectrum, and the most it may move, dB.
MATCH_STRENGTH = 0.7
MATCH_CLAMP_DB = 12.0


def load(path):
    with wave.open(str(path)) as w:
        n, sr, ch, sw = w.getnframes(), w.getframerate(), w.getnchannels(), w.getsampwidth()
        raw = w.readframes(n)
    if sw == 2:
        x = np.frombuffer(raw, "<i2").astype(np.float64) / 32768.0
    elif sw == 4:
        x = np.frombuffer(raw, "<i4").astype(np.float64) / 2.0**31
    else:
        raise SystemExit(f"{path}: {8 * sw}-bit PCM not handled")
    return x.reshape(-1, ch).mean(axis=1), sr


def save(path, x, sr):
    x = x - x.mean()
    x = x * (10 ** (PEAK_DBFS / 20) / np.max(np.abs(x)))
    pcm = np.round(x * 32767).astype("<i2")
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(sr)
        w.writeframes(pcm.tobytes())


def rms_db(x):
    return 20 * np.log10(np.sqrt(np.mean(x * x)) + 1e-9)


def envelope(x, sr, win_s):
    n = max(1, int(win_s * sr))
    k = len(x) // n
    return np.sqrt(np.mean(x[: k * n].reshape(k, n) ** 2, axis=1)), n


def onset(x, sr):
    env, n = envelope(x, sr, 0.001)
    first = int(np.argmax(env > env.max() * 10 ** (-36 / 20)))
    return max(0, first * n - int(0.002 * sr))


def raised_cos(n):
    return 0.5 - 0.5 * np.cos(np.pi * (np.arange(n) + 0.5) / n)


def one_shot(x, sr, keep_s, fade_s, thin_from_s=None, start=None):
    s = onset(x, sr) if start is None else start
    y = x[s : s + int(keep_s * sr)].copy()
    fin = int(0.001 * sr)
    y[:fin] *= raised_cos(fin)
    if thin_from_s is not None:
        # Hard attack, then thinning out to nothing (the sheet's vent hiss).
        t = np.arange(len(y)) / sr
        u = np.clip((t - thin_from_s) / (len(y) / sr - thin_from_s), 0.0, 1.0)
        y *= (1.0 - u) ** 1.5
    nf = int(fade_s * sr)
    y[-nf:] *= raised_cos(nf)[::-1]
    return y, s


def cleanest_drip(x, sr, keep_s):
    """The start of the drop with the best ratio of drop to surrounding noise."""
    env, n = envelope(x, sr, 0.005)
    threshold = env.max() * 10 ** (-20 / 20)
    hits = [i for i in range(1, len(env)) if env[i] > threshold and env[i - 1] <= threshold]
    best = None
    for i in hits:
        s = onset(x[max(0, i * n - int(0.05 * sr)) : i * n + int(0.05 * sr)], sr)
        s += max(0, i * n - int(0.05 * sr))
        drop = x[s : s + int(0.12 * sr)]
        around = np.concatenate([x[max(0, s - int(0.3 * sr)) : max(0, s - int(0.01 * sr))],
                                 x[s + int(keep_s * sr) : s + int((keep_s + 0.3) * sr)]])
        if len(around) == 0 or s + int(keep_s * sr) > len(x):
            continue
        score = rms_db(drop) - rms_db(around)
        if best is None or score > best[0]:
            best = (score, s)
    if best is None:
        raise SystemExit("no drip found")
    return best[1], best[0], len(hits)


def seam_metrics(y, sr):
    """Wrap step vs the largest step, and the 10 ms RMS jump across the wrap
    vs the jumps between neighbouring windows elsewhere (dB, floored)."""
    step = np.abs(np.diff(y)).max()
    wrap_step = abs(y[0] - y[-1])
    n = int(0.01 * sr)
    # Windows of y + y, one centred on the wrap.
    yy = np.concatenate([y, y])
    off = len(y) - n // 2
    starts = np.arange(off % n, len(yy) - n, n)
    db = np.array([max(rms_db(yy[a : a + n]), -80.0) for a in starts])
    jumps = np.abs(np.diff(db))
    k = int(np.where(starts == off)[0][0])
    wrap_jump = max(jumps[k - 1], jumps[k])
    inner = np.delete(jumps, [k - 1, k])
    return wrap_step, step, wrap_jump, float(np.percentile(inner, 99))


def make_loop(x, sr, length_s, start_s, nudge_s, xfade_s, seam="corr"):
    lengths = length_s if isinstance(length_s, tuple) else (length_s,)
    xf, d = int(xfade_s * sr), int(nudge_s * sr)
    env, n = envelope(x, sr, 0.01)
    strong = env.max() * 10 ** (-20 / 20)
    best = None
    for st, length in itertools.product(start_s, lengths):
        s, L0 = int(st * sr), int(length * sr)
        head = x[s : s + xf]
        if s + L0 + d + xf > len(x):
            continue
        if seam == "event":
            # A strong event must begin within 0.25 s after the crossfade.
            after = env[(s + xf) // n : (s + int(0.25 * sr)) // n]
            if len(after) == 0 or after.max() < strong:
                continue
            cost = max(rms_db(head), rms_db(x[s + L0 - xf : s + L0 + xf]))
            cand = (-cost, s, L0, 0.0)
        else:
            seg = x[s + L0 - d : s + L0 + d + xf]
            c = np.correlate(seg, head, "valid")
            e = np.sqrt(np.convolve(seg * seg, np.ones(xf), "valid") * np.dot(head, head)) + 1e-12
            r = c / e
            j = int(np.argmax(r))
            cand = (r[j], s, L0 - d + j, float(r[j]))
        if best is None or cand[0] > best[0]:
            best = cand
    _, s, L, _ = best
    head, tail = x[s : s + xf], x[s + L : s + L + xf]
    r = float(np.dot(head, tail) / (np.sqrt(np.dot(head, head) * np.dot(tail, tail)) + 1e-12))
    u = (np.arange(xf) + 0.5) / xf
    if r > 0.6:
        fin, fout, law = u, 1 - u, "equal-gain"
    else:
        fin, fout, law = np.sin(u * np.pi / 2), np.cos(u * np.pi / 2), "equal-power"
    y = x[s : s + L].copy()
    y[:xf] = y[:xf] * fin + tail * fout
    return y, s, L, r, law


def steady(x, sr, band_hz, level_s):
    """`x` within `band_hz` (gentle slopes), its slow swell evened out."""
    f = np.fft.rfftfreq(len(x), 1 / sr)
    lo, hi = band_hz
    gain = 1 / np.sqrt(1 + (lo / np.maximum(f, 1.0)) ** 6) / np.sqrt(1 + (f / hi) ** 4)
    x = np.fft.irfft(np.fft.rfft(x) * gain, len(x))
    w = np.hanning(int(level_s * sr))
    size = len(x) + len(w) - 1
    swell = np.fft.irfft(np.fft.rfft(x * x, size) * np.fft.rfft(w / w.sum(), size), size)
    swell = swell[len(w) // 2 :][: len(x)]
    return x / np.sqrt(np.maximum(swell, 1e-8))


def tame_peaks(y, sr, over_rms_db):
    """A loop's peaks turned down to `over_rms_db` over its RMS, round the seam too."""
    n = int(0.005 * sr) | 1
    for _ in range(8):
        top = np.sqrt(np.mean(y * y)) * 10 ** (over_rms_db / 20)
        if np.max(np.abs(y)) <= top * 1.01:
            break
        need = np.minimum(1.0, top / np.maximum(np.abs(y), 1e-9))
        wrapped = np.concatenate([need[-n:], need, need[:n]])
        held = np.lib.stride_tricks.sliding_window_view(wrapped, n).min(axis=1)
        w = np.hanning(n + 2)[1:-1]
        smooth = np.convolve(held, w / w.sum(), "valid")
        y = y * smooth[(len(smooth) - len(y)) // 2 :][: len(y)]
    return y


def average_spectrum_db(x, sr, n=16384):
    """Long-term average power spectrum, smoothed over a third of an octave, dB."""
    if len(x) < n:
        x = np.concatenate([x, np.zeros(n - len(x))])
    w = np.hanning(n)
    frames = [np.abs(np.fft.rfft(x[i : i + n] * w)) ** 2 for i in range(0, len(x) - n + 1, n // 4)]
    power = np.sum(frames, axis=0) / len(frames)
    f = np.fft.rfftfreq(n, 1 / sr)
    out = np.empty_like(power)
    for i, fc in enumerate(f):
        lo, hi = fc / 2 ** (1 / 6), fc * 2 ** (1 / 6)
        out[i] = power[(f >= lo) & (f <= max(hi, lo + sr / n))].mean()
    return f, 10 * np.log10(out + 1e-20)


def match_voice(x, voice, sr):
    """`x` equalised towards `voice`'s average spectrum (see the module docs)."""
    peak = lambda v: v / np.max(np.abs(v))
    x, voice = peak(x), peak(voice)
    f, sx = average_spectrum_db(x, sr)
    _, sv = average_spectrum_db(voice, sr)
    d = sv - sx
    d -= np.median(d[(f >= 60) & (f <= 2000)])  # shape only, not level
    g = np.clip(MATCH_STRENGTH * d, -MATCH_CLAMP_DB, MATCH_CLAMP_DB)
    fz = np.maximum(f, 1e-3)
    g *= np.clip(np.log2(fz / 15.0), 0, 1) * np.clip(np.log2(12000.0 / fz), 0, 1)  # 30 Hz to 6 kHz
    g += np.minimum(0.0, 24.0 * np.log2(np.maximum(f, 1.0) / 28.0))  # rumble out
    spectrum = np.fft.rfft(x)
    gain = np.interp(np.fft.rfftfreq(len(x), 1 / sr), f, g)
    return np.fft.irfft(spectrum * 10 ** (gain / 20), len(x)), g[np.argmin(np.abs(f - 500.0))]


def main():
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    dirs = {"seed1": Path(sys.argv[1]), "redo": Path(sys.argv[2])}
    out = Path(sys.argv[3]) if len(sys.argv) > 3 else Path(__file__).resolve().parent.parent / "assets" / "audio"
    out.mkdir(parents=True, exist_ok=True)
    bad = []
    fitted = {}
    for name, (src, cfg) in SOUNDS.items():
        kind, file = src.split(":")
        x, sr = load(dirs[kind] / file)
        x = x - x.mean()
        if "band_hz" in cfg:
            x = steady(x, sr, cfg["band_hz"], cfg["level_s"])
        if cfg.get("loop"):
            y, s, L, r, law = make_loop(x, sr, cfg["length_s"], cfg["start_s"], cfg["nudge_s"],
                                        cfg["xfade_s"], cfg.get("seam", "corr"))
            if "peak_over_rms_db" in cfg:
                y = tame_peaks(y, sr, cfg["peak_over_rms_db"])
            ws, ms, wj, p99 = seam_metrics(y / np.abs(y).max(), sr)
            ok = ws <= 1.5 * ms + 1e-4 and wj <= max(p99, 3.0) + 1.0
            if not ok:
                bad.append(name)
            print(f"{name:18} loop  {file:26} {s / sr:6.3f}-{(s + L) / sr:6.3f} s = {L / sr:.4f} s, "
                  f"xfade {cfg['xfade_s'] * 1000:.0f} ms {law} (r={r:.2f}); "
                  f"wrap step {ws:.4f} / max {ms:.4f}, wrap jump {wj:.2f} dB / p99 {p99:.2f} dB"
                  f"{'' if ok else '  ** ROUGH SEAM **'}")
        else:
            start = None
            note = ""
            if cfg.get("drip"):
                start, score, count = cleanest_drip(x, sr, cfg["keep_s"])
                note = f", cleanest of {count} drops ({score:.0f} dB over the noise)"
            y, s = one_shot(x, sr, cfg["keep_s"], cfg["fade_s"], cfg.get("thin_from_s"), start)
            print(f"{name:18} shot  {file:26} from {s / sr:6.3f} s, {len(y) / sr:.3f} s, "
                  f"fade-out {cfg['fade_s'] * 1000:.0f} ms{note}")
        if "match" in cfg:
            y, at_500 = match_voice(y, fitted[cfg["match"]], sr)
            print(f"{'':18} matched to {cfg['match']} ({at_500:+.1f} dB at 500 Hz)")
        fitted[name] = y
        save(out / f"{name}.wav", y, sr)
    if bad:
        raise SystemExit(f"rough loop seams: {bad}")


if __name__ == "__main__":
    main()
