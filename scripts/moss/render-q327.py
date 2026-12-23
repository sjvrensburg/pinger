#!/usr/bin/env python3
"""Q327: Moss says less, with longer pauses. The lead chose every line's words (2026-12-23).

Where the new words are part of a shipped take, that take's sentences are kept and only the
silences between them are set; the rest is recorded afresh, one request per sentence.
Between sentences: 0.7 s in ordinary lines, 0.5 s in whispered and urgent ones.

Run with ~/venvs/echomimic/bin/python; the on-demand Qwen3-TTS service must be running.
The shipped takes as they were before Q327 are read from out/moss-q327/from/<id>.wav (from
git: the commit before this one); the new ones go to out/moss-q327/game/.
Usage: render-q327.py [id ...]
Q328: the pilot of the Tern was called Hanne; the voice said that name differently in each line, so she
is Hannah now, and the three sentences that name her are recorded again.
Clips and baking: scripts/moss/render-q327-clips.sh.
"""
import importlib.util
import sys
import wave
from pathlib import Path

import numpy as np
import pyloudnorm as pyln

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("voice", HERE / "render-voice.py")
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)
OUT = HERE.parent.parent / "out" / "moss-q327"
SR = voice.SR
ORDINARY, URGENT = 0.7, 0.5
M, W, U, A, R, H = "moss", "moss_weary", "moss_urgent", "moss_alarm", "moss_relieved", "moss_whisper"

# id: (pause between sentences, sentences). A sentence is (voice, words) to record, or
# ("take", id, n, sentences in it): the n-th sentence of a shipped take.
LINES = {
    "dive_start": (ORDINARY, [("take", "dive_start", 0, 3), ("take", "dive_start", 1, 3)]),
    "story_1": (ORDINARY, [("take", "story_1", 0, 4), (M, "The Tern's pilot was Hannah Strand."), ("take", "story_1", 2, 4)]),
    "story_2": (ORDINARY, [(M, "We played what you brought up."), (W, "It knocked on the Tern's hull, too.")]),
    "story_3": (ORDINARY, [(W, "This is where Hannah went quiet.")]),
    "teach_scope": (ORDINARY, [(M, "Green is rock at your depth."), (M, "It fades.")]),
    "amber_lines": (ORDINARY, [(M, "Amber is rock above or below you.")]),
    "teach_layer": (ORDINARY, [(M, "You're approaching a warm layer."), (M, "You might lose me for a moment.")]),
    "teach_scrubber": (URGENT, [(H, "Hear that?"), (H, "Go quiet if it comes closer.")]),
    "listener_warning": (URGENT, [("take", "listener_warning", 0, 4), (H, "Leave, quietly.")]),
    "strike": (URGENT, [("take", "strike", 0, 3), (H, "Quietly!")]),
    "struck_1": (URGENT, [("take", "struck_1", 0, 3), ("take", "struck_1", 2, 3)]),
    "struck_2": (URGENT, [("take", "struck_2", 0, 2)]),
    "struck_3": (URGENT, [("take", "struck_3", 0, 3)]),
    "latcher": (URGENT, [(H, "Something's on the hull!"), (H, "Thrusters, scrubber, heater."), (H, "Off!")]),
    "recorder_in_reach": (ORDINARY, [("take", "recorder_in_reach", 0, 2), (M, "Use the arm.")]),
    "recorder_aboard": (ORDINARY, [(M, "Got it.")]),
    "exit_found": (ORDINARY, [(R, "Hannah's log has a way up."), (U, "The buoy's going in.")]),
    "extract": (ORDINARY, [(R, "Got you."), ("take", "extract", 1, 2)]),
    "air_half": (ORDINARY, [("take", "air_half", 0, 2), ("take", "air_half", 1, 2)]),
    "air_warning": (ORDINARY, [("take", "air_warning", 0, 2), (W, "Say the word, and I'll send an oxygen bottle.")]),
    "air_warning_last": (ORDINARY, [(W, "Air's getting thin, pilot.")]),
    "air_critical": (URGENT, [("take", "air_critical", n, 3) for n in range(3)]),
    "air_critical_last": (ORDINARY, [(W, "Not long now, pilot.")]),
    "bottle_called": (ORDINARY, [("take", "bottle_called", 0, 3)]),
    "bottle_waiting": (ORDINARY, [(M, "It's there."), (M, "Go and get it.")]),
    "bottle_aboard": (ORDINARY, [("take", "bottle_aboard", 0, 3), ("take", "bottle_aboard", 2, 3)]),
    "bottle_none": (ORDINARY, [(W, "There isn't another one, pilot.")]),
    "co2_warning": (ORDINARY, [("take", "co2_warning", 0, 2), ("take", "co2_warning", 1, 2)]),
    "co2_critical": (URGENT, [(A, "Get that scrubber on."), (A, "Now!")]),
    "low_battery": (ORDINARY, [(U, "Battery's low."), (U, "Cut what you can.")]),
    "battery_critical": (URGENT, [("take", "battery_critical", 0, 2)]),
    "knock": (URGENT, [("take", "knock", 0, 2), ("take", "knock", 1, 2)]),
    "link_back": (ORDINARY, [("take", "link_back", 0, 2), ("take", "link_back", 1, 2)]),
    "no_progress": (ORDINARY, [(M, "Don't force her."), (M, "Look for another way.")]),
    "no_progress_high": (ORDINARY, [(M, "You're over it."), ("take", "no_progress_high", 1, 2)]),
    "no_progress_low": (ORDINARY, [("take", "no_progress_low", 0, 2), ("take", "no_progress_low", 1, 2)]),
    "no_progress_away": (ORDINARY, [(M, "Wrong way."), (M, "Come about.")]),
    "bump_calm_3": (ORDINARY, [("take", "bump_calm_3", 0, 2)]),
    "bump_calm_4": (ORDINARY, [(W, "Rock doesn't move, pilot.")]),
    "bump_tense_3": (URGENT, [("take", "bump_tense_3", 1, 2)]),
}


def cuts(name, x, count):
    """Where the take `x`, called `name`, parts into `count` sentences: in the middles of its longest silences."""
    step = SR // 100
    env = np.sqrt((x[: len(x) // step * step].reshape(-1, step) ** 2).mean(1))
    quiet = env < env.max() * 10 ** (-35 / 20)
    gaps, start = [], None
    for i, q in enumerate(quiet):
        if q and start is None:
            start = i
        elif not q and start is not None:
            if start > 20:
                gaps.append((i - start, start, i))
            start = None
    ends = sorted(sorted(gaps, reverse=True)[: count - 1], key=lambda g: g[1])
    assert len(ends) == count - 1, (name, gaps)
    return [0] + [(a + b) // 2 * step for _, a, b in ends] + [len(x)]


def take(name, n, count):
    with wave.open(str(OUT / "from" / f"{name}.wav")) as w:
        assert w.getframerate() == SR and w.getnchannels() == 1
        x = np.frombuffer(w.readframes(w.getnframes()), "<i2").astype(np.float32) / 32768
    at = cuts(name, x, count)
    return voice.trim(x[at[n]: at[n + 1]])


def edges(x):
    """`x` without the quiet at its ends (as the pauses are measured)."""
    step = SR // 100
    env = np.sqrt((x[: len(x) // step * step].reshape(-1, step) ** 2).mean(1))
    on = np.flatnonzero(env >= env.max() * 10 ** (-35 / 20))
    return on[0] * step, (on[-1] + 1) * step


def main():
    (OUT / "game").mkdir(parents=True, exist_ok=True)
    meter = pyln.Meter(SR, block_size=0.2)
    for name in sys.argv[1:] or LINES:
        pause, sentences = LINES[name]
        parts, tail = [np.zeros(int(0.15 * SR), np.float32)], None
        for s in sentences:
            y = take(*s[1:]) if s[0] == "take" else voice.trim(voice.tts(*s))
            y = y * 10 ** ((-20 - meter.integrated_loudness(y)) / 20) if len(y) > 0.25 * SR else y
            a, b = edges(y)
            if tail is not None:  # What the ends keep of their quiet counts.
                parts.append(np.zeros(max(0, int(pause * SR) - tail - a), np.float32))
            parts.append(y)
            tail = len(y) - b
        x = np.concatenate(parts + [np.zeros(int(0.3 * SR), np.float32)])
        x = np.clip(x, -0.98, 0.98)
        with wave.open(str(OUT / "game" / f"{name}.wav"), "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(SR)
            w.writeframes((x * 32767).astype("<i2").tobytes())
        print(f"{name}: {len(x) / SR:.2f} s", flush=True)


if __name__ == "__main__":
    main()
