#!/usr/bin/env python3
"""The menu music (Q345): makes assets/audio/music/{title,briefing}.ogg from two takes of ACE Music V1 Flash.

  scripts/music/make-loops.py TAKES_DIR     # holds title-1-bowed-metal.wav and briefing-1-bowed-pulse.wav

The lead chose the takes by ear on 2026-12-24. They were made with the local model server (audio.cpp v0.9.9,
Q8_0 weights, 75 s, seeds below); the same seed and prompt gave the same bytes again in an earlier test. A take
becomes a loop by laying its last OVERLAP_S seconds under its first, so the end runs into the beginning.
Needs numpy and ffmpeg.
"""
import pathlib
import subprocess
import sys
import wave

import numpy as np

NO = "Instrumental only, no vocals, no choir, no drum kit."
TAKES = {
    "title": ("title-1-bowed-metal", 11,
              "Dark ambient, deep underwater, very slow and empty. Low bowed metal and bowed cello drones in D minor, a "
              "distant sub-bass hum, long silences, a few lonely felt piano notes far away in a huge dark reverb. "
              "Melancholic, vast, cold, cinematic horror game title music. No beat. " + NO),
    "briefing": ("briefing-1-bowed-pulse", 21,
                 "Dark ambient tension music in D minor for a mission briefing on a ship. Low bowed cello drone, a slow "
                 "soft muffled heartbeat-like bass pulse at 50 bpm, sparse felt piano notes, faint metallic creaks, dry "
                 "and close, restrained, uneasy, patient. " + NO),
}
OVERLAP_S = 3.0
LUFS = -20.0


def loudness(path):
    log = subprocess.run(["ffmpeg", "-hide_banner", "-nostats", "-i", path, "-af", "ebur128=framelog=quiet", "-f", "null",
                          "-"], capture_output=True, text=True, check=True).stderr
    return float(log.rsplit("I:", 1)[1].split()[0])


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    takes = pathlib.Path(sys.argv[1])
    out = pathlib.Path(__file__).resolve().parents[2] / "assets/audio/music"
    out.mkdir(parents=True, exist_ok=True)
    for name, (take, _seed, _prompt) in TAKES.items():
        path = takes / f"{take}.wav"
        with wave.open(str(path)) as w:
            rate, channels = w.getframerate(), w.getnchannels()
            assert w.getsampwidth() == 2 and channels == 2
            x = np.frombuffer(w.readframes(w.getnframes()), "<i2").reshape(-1, 2) / 32768.0
        n = int(OVERLAP_S * rate)
        t = np.linspace(0.0, np.pi / 2, n)[:, None]
        y = np.concatenate([x[n:-n], x[-n:] * np.cos(t) + x[:n] * np.sin(t)])
        y *= 10 ** ((LUFS - loudness(str(path))) / 20)
        ogg = out / f"{name}.ogg"
        subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-f", "f32le", "-ar", str(rate), "-ac", "2", "-i", "-",
                        "-map_metadata", "-1", "-c:a", "libvorbis", "-q:a", "5", str(ogg)],
                       input=y.astype("<f4").tobytes(), check=True)
        print(f"{ogg.name}: {len(y) / rate:.2f} s, {len(y)} frames, peak {np.abs(y).max():.2f}, {ogg.stat().st_size // 1024} KiB")


if __name__ == "__main__":
    main()
