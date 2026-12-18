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
    # The six VoxCPM2 round-3 reel lines, for a side-by-side comparison.
    ("compare", "1-tutorial-warm", [("moss", "Pilot, this is Moss on the Ostrander.", 0.6), ("moss", "Comms check.", 0.9),
        ("moss", "Ease the throttle forward, and hold your depth.", 0.8), ("moss", "You're doing fine.", 0)]),
    ("compare", "2-warning-urgent", [("moss_urgent", "Something large is moving below you.", 0.5), ("moss_urgent", "Stop pinging.", 0.35),
        ("moss_urgent", "Stop everything.", 0.7), ("moss_urgent", "Wait for it to pass.", 0)]),
    ("compare", "3-warning-whisper", [("moss_whisper", "Something large is moving below you.", 0.8), ("moss_whisper", "Stop pinging.", 0.6),
        ("moss_whisper", "Stop everything.", 1.0), ("moss_whisper", "Wait for it to pass.", 0)]),
    ("compare", "4-attack-alarm", [("moss_alarm", "It's on you!", 0.3), ("moss_alarm", "Full reverse!", 0.3), ("moss_alarm", "Get out of there, now!", 0)]),
    ("compare", "4b-attack-panicked", [("moss_panicked", "It's on you!", 0.3), ("moss_panicked", "Full reverse!", 0.3), ("moss_panicked", "Get out of there, now!", 0)]),
    ("compare", "5-lost-signal", [("moss_weary", "I've lost your signal.", 1.0), ("moss_weary", "Pilot?", 1.6), ("moss_weary", "Answer me.", 1.2),
        ("moss_weary", "Please, answer me.", 0)]),
    ("compare", "6-act3-too-calm", [("moss_too_calm", "Come down a little further.", 1.0), ("moss_too_calm", "The buoy is just below you.", 1.3),
        ("moss_too_calm", "Trust me.", 0)]),
    # The story draft's lines (docs/design/story-draft.md).
    ("story", "d0-1-open", [("moss", "Pilot, this is Moss on the Ostrander.", 0.6), ("moss", "Comms check.", 1.0), ("moss", "Good.", 0.5),
        ("moss", "Ease the throttle forward, and hold your depth.", 0.8), ("moss", "You're doing fine.", 0)]),
    ("story", "d0-2-tick", [("moss", "Give it one Tick.", 0.4), ("moss", "Short and quiet.", 0.6), ("moss", "Watch the walls come up.", 1.2),
        ("moss", "That's your world, for about three seconds.", 0.5), ("moss", "Remember it.", 0)]),
    ("story", "d0-3-layer", [("moss", "There's a warm layer under you at three hundred metres.", 0.5), ("moss", "Sound bends off it.", 0.5),
        ("moss", "When you cross it, you'll lose me.", 0.3), ("moss", "Don't go chasing anything down there.", None)]),
    ("story", "d0-4-tern", [("moss", "You'll have heard that.", 0.6), ("moss", "That's the Tern.", 0.9), ("moss", "Not today.", 0)]),
    ("story", "d0-5-call", [("moss", "Next leg.", 0.3), ("moss", "North-east, about two hundred and twenty metres.", 0.3),
        ("moss", "Depth three hundred and forty.", 0)]),
    ("story", "d3-chart", [("moss", "Whatever that is, it's not on my chart.", 0.7), ("moss", "Come up.", 0)]),
    ("story", "d4-strike", [("moss_urgent", "Get out of there.", 0.3), ("moss_urgent", "Now.", 1.8), ("moss_weary", "It's stopped.", 0.8),
        ("moss_weary", "It let you go.", 0.7), ("moss_weary", "Don't make it do that twice.", 0)]),
    ("story", "d5-mimic-wall", [("moss", "Ping it twice.", 0.4), ("moss", "If it moves, it's not rock.", 0)]),
    ("story", "d6-hanne", [("moss_weary", "I trained her.", 0.6), ("moss_weary", "Two years on the Tern.", 0.6),
        ("moss_weary", "She was better than me by the end.", 1.0), ("moss_weary", "I signed her last dive plan.", 1.5),
        ("moss_weary", "That's all.", 0.5), ("moss_weary", "Carry on.", 0)]),
    ("story", "d10-mimic", [("moss_too_calm", "Come down a little further.", 1.0), ("moss_too_calm", "The buoy is just below you.", 1.3),
        ("moss_too_calm", "Trust me.", 0)]),
    ("story", "d10-mimic-enticing", [("moss_enticing", "Come down a little further.", 1.0), ("moss_enticing", "The buoy is just below you.", 1.3),
        ("moss_enticing", "Trust me.", 0)]),
    ("story", "d12-true", [("moss_whisper", "Pilot.", 0.5), ("moss_whisper", "It's me.", 0.4), ("moss_whisper", "Kittiwake.", 1.0),
        ("moss_whisper", "I can't see you.", 0.5), ("moss_whisper", "I can only see where you were.", 0.8), ("moss_whisper", "Come up.", 0)]),
    ("story", "d12-home", [("moss_relieved", "There you are.", 0.8), ("moss_relieved", "Pell, bring her in.", 0)]),
    # Lines for in-game events (the first comms clips in the game, 2026-12-18).
    ("game", "g-recorder", [("moss", "That's one aboard.", 0.5), ("moss", "Good work.", 0)]),
    ("game", "g-link-back", [("moss_relieved", "There you are.", 0.6), ("moss_relieved", "I had nothing but static.", 0)]),
    ("game", "g-latcher", [("moss_urgent", "Something's on your hull.", 0.5), ("moss_urgent", "Go dead still.", 0.6),
        ("moss_urgent", "Let it lose interest.", 0)]),
    ("game", "g-warning", [("moss_whisper", "That's its warning.", 0.6), ("moss_whisper", "Back away, quietly.", 0.5),
        ("moss_whisper", "Don't ping.", 0)]),
    ("game", "g-strike", [("moss_urgent", "Get out of there.", 0.3), ("moss_urgent", "Now.", 0.6),
        ("moss_urgent", "Back the way you came, and keep quiet.", 0)]),
    ("game", "g-extract", [("moss_relieved", "Got you on the line.", 0.6), ("moss_relieved", "Bringing you up.", 0)]),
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
