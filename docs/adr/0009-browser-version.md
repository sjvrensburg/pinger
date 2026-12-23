# ADR 0009: Two browser builds, and the page picks one

**Status:** Accepted (2026-12-23, project lead: "ship both builds")

## Context
A browser version lets people play without installing anything. The water is simulated in compute shaders,
which a browser only has through **WebGPU**. Current Chrome, Edge and Safari have it; Firefox has it on some
systems, and older browsers do not. **WebGL 2** is in about 97 % of browsers but has no compute shaders. Bevy
picks one of the two when it is compiled, not when it runs.

## Decision
1. **Two programs from one source**, by a feature of the `pinger` crate: `webgpu` and `webgl2`. A browser build
   sets exactly one; a desktop build sets neither.
2. **The page chooses** (`web/boot.js`): WebGPU where there is an adapter that is not a software one, else
   WebGL 2, else a message that says what is missing.
3. **On WebGL 2 the CPU wave backend simulates**, the canonical solver that headless runs use, and only the
   finished picture goes to the graphics card. No second simulation is written for WebGL.
4. **No threads.** They need response headers that simple static hosts (GitHub Pages) do not send, and a nightly
   standard library. The one slow job, generating a sector, runs in a web worker as a second copy of the program.
5. **The rules do not know about the browser.** What differs is files, saves, the sound buffer and how much time
   one frame catches up on. A seed gives the same caves everywhere.

## Consequences
- A release holds two programs of about 60 MB (8 MB with Brotli); a player downloads one.
- WebGL 2 needs a faster processor. A slow one runs the game slower, not with gaps.
- Code that reads a file while the game starts goes through `crate::files`. Clocks are
  `bevy::platform::time::Instant`: `std`'s panics in a browser.
- WGSL must also satisfy a browser's stricter compiler, for example brackets in `(a * b) ^ c`.
