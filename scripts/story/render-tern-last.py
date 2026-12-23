#!/usr/bin/env python3
"""Q321: the Tern's last recorder, played on the debrief after the third sector.

Hanne Strand and Joel Achebe are designed voices (Qwen3-TTS VoiceDesign, model
`qwen3-design` on the local audiocpp-qwen3tts server, one description and seed per
speaker for every sentence). Under them, the Listener's warning call
(assets/audio/listener_warning.wav): far off, then near, then going away. The mix is
band-limited with a little hiss, a recorder heard through a playback console.

Run with ~/venvs/echomimic/bin/python (numpy, pyloudnorm); start the service first
(systemctl --user start audiocpp-qwen3tts) and stop it after. Writes
out/story-q321/tern_last.wav and its manifest; copy the take to
assets/audio/story/tern_last.wav once the lead has heard it.
The words are in docs/design/story-short.md and assets/text/debrief.ron.
"""
import io, json, os, time, urllib.request, wave
import numpy as np
import pyloudnorm as pyln

URL = "http://localhost:8121/v1/audio/speech"
SR = 24000
ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
OUT = os.path.join(ROOT, "out", "story-q321")
HANNE = ("A Norwegian woman in her thirties with a light Scandinavian accent, a submarine pilot, "
         "speaking low and steady close to the microphone, calm and very tired.")
JOEL = ("A British man in his thirties, a scientist, eager and a little breathless, "
        "speaking from across a small cabin.")
SEED = {"hanne": 7, "joel": 11}

# (speaker or "knock", text or knock gain dB, pause after s)
SCRIPT = [
    # Q328: "Recorder four." stood here. The player brings up nine, so it was cut out of the shipped
    # take (1.90 to 3.20 s, 50 ms cross-fade); a new render leaves it out.
    ("hanne", "Tern, Strand.", 0.4),
    ("hanne", "Joel wants one more pass at the knocking.", 0.6),
    ("joel", "Two more pings. That's all I need.", 0.7),
    ("knock", -22, 0.2),
    ("hanne", "It's close.", 0.4),
    ("hanne", "Four knocks.", 0.3),
    ("hanne", "That's not an echo, Joel.", 0.3),
    ("hanne", "It's telling us to go.", 0.5),
    ("hanne", "Cut the ping.", 0.2),
    ("hanne", "Cut it.", 0.6),
    ("knock", -6, 1.2),
    ("hanne", "Ostrander, if this comes up:", 0.4),
    ("hanne", "it isn't hunting.", 0.4),
    ("hanne", "We were loud.", 0.6),
    ("hanne", "Tell Moss it wasn't his plan.", 1.5),
    ("knock", -16, 0.8),
    ("knock", -26, 2.0),
]


def tts(who, text):
    body = json.dumps({"model": "qwen3-design", "input": text, "instructions": HANNE if who == "hanne" else JOEL,
                       "seed": SEED[who], "response_format": "wav"}).encode()
    req = urllib.request.Request(URL, body, {"Content-Type": "application/json"})
    for _ in range(3):
        try:
            w = wave.open(io.BytesIO(urllib.request.urlopen(req, timeout=600).read()))
            assert w.getframerate() == SR
            return np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(np.float32) / 32768
        except Exception as e:  # loading or busy
            print("retry", who, text, e, flush=True)
            time.sleep(20)
    raise RuntimeError(f"tts failed: {who}: {text}")


def trim(x, keep=0.04, threshold=0.01):
    i = np.flatnonzero(np.abs(x) > threshold)
    k = int(keep * SR)
    return x if len(i) == 0 else x[max(i[0] - k, 0): i[-1] + k]


def knock():
    w = wave.open(os.path.join(ROOT, "assets", "audio", "listener_warning.wav"))
    x = np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(np.float32) / 32768
    if w.getnchannels() == 2:
        x = x.reshape(-1, 2).mean(1)
    n = int(len(x) * SR / w.getframerate())
    return np.interp(np.linspace(0, len(x) - 1, n), np.arange(len(x)), x).astype(np.float32)


def band(x, lo=250.0, hi=3400.0):
    f = np.fft.rfft(x)
    fr = np.fft.rfftfreq(len(x), 1 / SR)
    f[(fr < lo) | (fr > hi)] *= 0.08
    return np.fft.irfft(f, len(x)).astype(np.float32)


def main():
    os.makedirs(OUT, exist_ok=True)
    meter = pyln.Meter(SR)
    k = knock()
    voice, under, t = [], [], 0.0
    for who, what, pause in SCRIPT:
        if who == "knock":
            under.append((t, k * 10 ** (what / 20)))
            t += len(k) / SR * (0.5 if what < -15 else 1.0) + pause
            continue
        y = trim(tts(who, what))
        y = pyln.normalize.loudness(y, meter.integrated_loudness(y), -20.0 if who == "hanne" else -27.0)
        voice.append((t, y))
        print(f"  {who:6s} {len(y) / SR:4.1f}s  {what}", flush=True)
        t += len(y) / SR + pause
    n = int((t + 1.0) * SR)
    mix = np.zeros(n, np.float32)
    for at, y in voice:
        i = int(at * SR)
        mix[i:i + len(y)] += y[: n - i]
    for at, y in under:  # the knocks are in the water, not on the recorder's mic: duller
        i = int(at * SR)
        mix[i:i + len(y)] += band(y, 40.0, 1200.0)[: n - i]
    mix = band(mix) + np.random.default_rng(3).normal(0, 0.004, n).astype(np.float32)
    mix = pyln.normalize.loudness(mix, meter.integrated_loudness(mix), -20.0)
    mix = np.clip(mix, -0.98, 0.98)
    path = os.path.join(OUT, "tern_last.wav")
    with wave.open(path, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR)
        w.writeframes((mix * 32767).astype(np.int16).tobytes())
    json.dump({"script": SCRIPT, "hanne": HANNE, "joel": JOEL, "seed": SEED, "seconds": round(n / SR, 2)},
              open(os.path.join(OUT, "manifest.json"), "w"), indent=1)
    print("wrote", path, round(n / SR, 1), "s")


if __name__ == "__main__":
    main()
