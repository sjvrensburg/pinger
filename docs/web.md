# The browser version (Q329)

Two builds of the game and a page that picks one: [ADR 0009](adr/0009-browser-version.md). The result is a
folder of static files. Nothing publishes it yet.

## Build, run and test
```bash
rustup target add wasm32-unknown-unknown     # already listed in rust-toolchain.toml
cargo install wasm-bindgen-cli --version …   # the version of wasm-bindgen in Cargo.lock; the script checks it
scripts/build-web.sh                         # → dist/web/ (a few minutes)
python3 -m http.server -d dist/web 8123      # then open http://127.0.0.1:8123
node scripts/web-smoke.mjs                   # both builds in a headless Chrome, up to the first ping
```
`?build=webgl2` or `?build=webgpu` in the address picks a build by hand. Launch options go there too, one `a`
for each argument: `?a=--sector&a=test`.

## How it works
| Part | What it does |
|---|---|
| `web/index.html`, `web/boot.js` | pick the build, fetch the files with a progress bar, wait for a click (without one a browser plays no sound), start the game, show what went wrong |
| `web/worker.js` | a second copy of the program that generates sectors, so the page does not freeze for seconds |
| `crates/pinger/src/web.rs` | the game's side of both |
| `crates/pinger/src/files.rs` | tunables, texts, sounds and Moss's clips from the files the page fetched; settings and the campaign in `localStorage` |
| `scripts/build-web.sh` | both programs, the assets, `files.json` (what to fetch first) and a version in every address, so that a browser never mixes two releases |

Bevy's own asset server fetches shaders, the font and Moss's portrait.

What differs from the desktop: no EXIT TO DESKTOP and no SANDBOX on the title, a longer sound buffer (0.04 s a
block with WebGPU, 0.09 s with WebGL 2), and a frame catches up on at most 0.05 s of game time. Below 20 frames
a second the game therefore slows down.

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

**Not tested yet:** Safari, Windows, macOS, phones, and a whole dive to the end in a browser. There are no touch
controls (Q332).

The layout was checked in Chrome at 1280×664 (density 2), 1024×712 (a tablet) and 844×334 (a phone on its side,
density 3). The first two are fine. On the phone the life-support and comms panels overlap their frames and the
title menu runs off the screen.
