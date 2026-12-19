#!/usr/bin/env python3
"""Moss's lines re-recorded on the local Qwen3-TTS server (qwen3-clone, voices moss_*).

One request per sentence, trimmed, joined with chosen silences, each finished line
normalised to -20 LUFS (pyloudnorm). Writes ../<group>/<name>.wav and ../manifest.json.
Run with a Python that has numpy + pyloudnorm (e.g. ~/venvs/echomimic/bin/python).
Usage: render.py [name-filter]
"""
import io, json, os, sys, time, urllib.request, wave
import numpy as np
import pyloudnorm as pyln

URL = "http://localhost:8121/v1/audio/speech"
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
SR = 24000

# (group, name, [(voice, sentence, pause after in s)])
# A pause of None cuts the sentence's tail short (a link dropping mid-word).
LINES = [
    ("game", "air_half", [("moss", "Pilot, you're at half your air.", 0.5), ("moss", "Mind the clock.", 0)]),
    ("game", "air_warning", [("moss_urgent", "Your air's getting thin.", 0.4), ("moss_urgent", "Start working back to the buoy.", 0)]),
    ("game", "air_critical", [("moss_alarm", "You've got minutes of air left.", 0.3), ("moss_alarm", "Come up. Now.", 0)]),
    ("game", "no_progress", [("moss_weary", "You're going in circles, Pilot.", 0.5), ("moss_weary", "Pick a way and commit to it.", 0)]),
    ("game", "bump", [("moss_urgent", "Easy.", 0.3), ("moss_urgent", "You'll hole her.", 0)]),
    ("game", "knock", [("moss_urgent", "That knocked something loose.", 0.4), ("moss_urgent", "Check your board.", 0)]),
    ("game", "low_battery", [("moss_urgent", "Your battery's low.", 0.4), ("moss_urgent", "Cut what you don't need and head for the buoy.", 0)]),
]


def tts(voice, text):
    body = json.dumps({"model": "qwen3-clone", "voice": voice, "input": text, "response_format": "wav"}).encode()
    req = urllib.request.Request(URL, body, {"Content-Type": "application/json"})
    for attempt in range(3):
        try:
            w = wave.open(io.BytesIO(urllib.request.urlopen(req, timeout=600).read()))
            assert w.getframerate() == SR, w.getframerate()
            return np.frombuffer(w.readframes(w.getnframes()), dtype=np.int16).astype(np.float32) / 32768
        except Exception as e:  # server busy or loading: wait and retry
            print("retry", voice, text, e, flush=True)
            time.sleep(20)
    raise RuntimeError(f"tts failed: {voice}: {text}")


def trim(x, cut_tail=False, keep=0.04, threshold=0.01):
    i = np.flatnonzero(np.abs(x) > threshold)
    if len(i) == 0:
        return x
    k = int(keep * SR)
    y = x[max(i[0] - k, 0): i[-1] + k]
    if cut_tail:  # the link drops: keep ~60 %, hard cut with a 5 ms fade
        y = y[: int(len(y) * 0.6)]
        y[-120:] *= np.linspace(1, 0, 120)
    return y


def main():
    filt = sys.argv[1] if len(sys.argv) > 1 else ""
    meter = pyln.Meter(SR)
    man_path = os.path.join(OUT, "manifest.json")
    manifest = json.load(open(man_path)) if os.path.exists(man_path) else {}
    for group, name, sents in LINES:
        if filt not in name:
            continue
        parts = []
        for voice, text, pause in sents:
            t0 = time.time()
            y = trim(tts(voice, text), cut_tail=pause is None)
            print(f"  {voice:14s} {time.time() - t0:5.1f}s  {text}", flush=True)
            parts += [y, np.zeros(int((pause or 0) * SR), np.float32)]
        x = np.concatenate([np.zeros(int(0.15 * SR), np.float32)] + parts + [np.zeros(int(0.3 * SR), np.float32)])
        x = pyln.normalize.loudness(x, meter.integrated_loudness(x), -20.0)
        x = np.clip(x, -0.98, 0.98)
        path = os.path.join(OUT, group, name + ".wav")
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with wave.open(path, "wb") as w:
            w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR)
            w.writeframes((x * 32767).astype(np.int16).tobytes())
        manifest[f"{group}/{name}"] = {"sentences": [{"voice": v, "text": t, "pause_s": p} for v, t, p in sents],
                                       "seconds": round(len(x) / SR, 2), "lufs": -20.0}
        json.dump(manifest, open(man_path, "w"), indent=1)
        print("done", group, name, flush=True)


if __name__ == "__main__":
    main()
