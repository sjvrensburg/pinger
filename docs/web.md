# The browser version (Q329)

Two builds of the game and a page that picks one: [ADR 0009](adr/0009-browser-version.md). The result is a
folder of static files. Nothing publishes it yet.

## Build, run and test
```bash
rustup target add wasm32-unknown-unknown     # already listed in rust-toolchain.toml
cargo install wasm-bindgen-cli --version …   # the version of wasm-bindgen in Cargo.lock; the script checks it
scripts/build-web.sh                         # → dist/web/ (a few minutes)
python3 -m http.server -d dist/web 8123      # then open http://127.0.0.1:8123
node scripts/web-smoke.mjs                   # both builds, taps on a phone's screen, and itch.io's kind of frame, up to the first ping
```
`?build=webgl2` or `?build=webgpu` in the address picks a build by hand. Launch options go there too, one `a`
for each argument: `?a=--sector&a=test`. `?touch=1` starts with the touch controls and `?touch=0` without them;
otherwise a phone or tablet starts with them ([`controls.md`](controls.md#touch-q332)).

## How it works
| Part | What it does |
|---|---|
| `web/index.html`, `web/boot.js` | pick the build, fetch the files with a progress bar, wait for a click (without one a browser plays no sound), start the game, show what went wrong |
| `web/worker.js` | a second copy of the program that generates sectors, so the page does not freeze for seconds |
| `crates/pinger/src/web.rs` | the game's side of both |
| `crates/pinger/src/files.rs` | tunables, texts, sounds and Moss's clips from the files the page fetched; settings and the campaign in `localStorage` |
| `scripts/build-web.sh` | both programs, the assets, `files.json` (what to fetch first) and a version in every address, so that a browser never mixes two releases |

Bevy's own asset server fetches shaders, the font and Moss's portrait.

**The browser gets the first dive** (Q338): the page starts the game with `--demo`. The title offers only the campaign,
the first dive can be tried again until its contract is fulfilled, and its debrief then points to the download of
the full game. `?full=1` in the address plays the whole game (for tests).

What else differs from the desktop: no EXIT TO DESKTOP on the title, no full-screen setting, a longer sound buffer (0.04 s a
block with WebGPU, 0.09 s with WebGL 2), and a frame catches up on at most 0.05 s of game time. Below 20 frames
a second the game therefore slows down.

## Serve it over https
Safari's engine, which every browser on an iPad or iPhone uses, runs a page that came over plain `http` without
its fast compilers ([`EnhancedSecurityTracking.cpp`](https://github.com/WebKit/WebKit/blob/main/Source/WebKit/UIProcess/EnhancedSecurityTracking.cpp)).
`localhost` and `127.0.0.1` are exempt, so it never shows on the machine that serves the page. On the lead's iPad
the game then took 23 s to start, minutes to make a cave, and drew 15 frames a second. The page says so on its first screen.
WebGPU needs `https` too. To see the effect on Linux, start WebKitGTK with `JSC_useBBQJIT=0 JSC_useOMGJIT=0`.

Safari's engine also lets sound start only just after a tap. `boot.js` therefore asks again at every tap and key.

## itch.io
The lead means to publish there (2026-12-24); nothing is uploaded yet. Upload `dist/web` as a ZIP with `index.html`
at its top (a release has it as `pinger-web-demo.zip`, [release.md](release.md)), and tick "This file will be played in the browser". itch.io allows
([its page](https://itch.io/docs/creators/html5)) 1,000 files, 500 MB unpacked and 200 MB for one file; the game has
191 files, 145 MB and at most 61 MB. It shows the game in a frame of another site, from a subfolder, over https:
`node scripts/web-smoke.mjs embedded` plays it that way.

## What it needs
A download of 32 MB of sounds and pictures and one program (8 MB with Brotli, 12 MB with gzip). A web server
should compress the `.wasm` file; its content type does not matter.

Measured on 2026-12-23 on the development machine (Ryzen AI Max+ 395), in the first dive with pings:

| Browser | Build | Frames per second | Late sound blocks |
|---|---|---|---|
| Chrome | WebGPU | 60 | none |
| Chrome | WebGL 2 | 60 | none |
| Chrome, processor at 1/2 speed | WebGL 2 | 60 | none |
| Chrome, processor at 1/4 speed | WebGL 2 | 20 (the game a little slowed) | none |
| Firefox (Linux) | WebGL 2 | 58 | none |
| Safari on the lead's iPad (1366×867, density 2), over `https`, 2026-12-24 | WebGPU | 60 | sound plays |

**Not tested yet:** Safari on a Mac, Windows, and a whole dive to the end in a browser.

## Phones and tablets (Q332)
The [touch controls](controls.md#touch-q332) come by themselves on a device whose pointer is a finger. Start also
goes fullscreen on Android. Not on an iPad or iPhone: Firefox there throws an exception on the call.

Checked with real touch events in headless Chrome, with both builds at 844×334 (a phone on its side, density 3),
500×664 (upright) and 1024×690 (a tablet): every menu, the briefing's map, a dive with one finger on the stick and
another on PING. 60 frames per second on the development machine; it also runs on the lead's phone,
where the console is a little cramped.
The layouts are tested for sixteen screens from 360×620 to 1366×950 (`touch::layout`).
