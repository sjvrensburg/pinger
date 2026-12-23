# Phase 0: Foundation

Goal: a workspace any agent can build, test and extend safely, and the
foundations for headless agent play (ADR 0008): runtime modes, one command
stream, determinism checks and the protocol crate. Most of the tooling was
delivered by the scaffold commit.

**Agent gate:** `pinger --headless cpu --seed 1 --ticks 600` runs to completion without a window and
prints a world checksum, and two runs print the same checksum.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P0-01 | Workspace scaffold (6 crates, game window, headless test) | — | — | done (scaffold) |
| P0-02 | Dev tooling: toolchain pin, profiles, cargo aliases, `check.sh`, typos, `fetch-bevy-ref.sh` | — | — | done (scaffold) |
| P0-03 | Binary asset policy (git-lfs) | — | — | done (decisions commit) |
| P0-04 | CI workflow (when a remote exists) | P0-02 | — | deferred |
| P0-05 | Tunables pipeline (RON assets, hot reload) | P0-01 | D | done (f0c4475) |
| P0-06 | Dev overlay: egui inspector, FPS, debug toggles | P0-01 | A | done (f96d763) |
| P0-07 | Headless test harness helpers | P0-01 | — | done (61ad1b4) |
| P0-08 | Runtime modes + CLI (`windowed`, `headless-cpu`, `headless-gpu`) | P0-07 | G | done (6442f78) |
| P0-09 | Command stream: `PilotCommand` / `UiCommand` + command log | P0-07 | G | done (067d8ee) |
| P0-10 | Determinism checksum + replay-verify harness | P0-09 | G | done (e6e2264) |
| P0-11 | `pinger_agent_protocol` crate: versioned schemas, JSON-lines codec, `.pingrec` | P0-09 | G | done (f8c1453) |

---

### P0-03 · Binary asset policy
- **Depends:** —
- **Paths:** `.gitattributes`, `assets/LICENSES.md`, `AGENTS.md`
- **Goal:** Keep audio and art from bloating git history.
- **Spec (done 2026-12-12):** git-lfs 3.7 is installed. `.gitattributes` routes audio, image, texture,
  source-art and font files under `assets/` through LFS. `assets/maps/` test fixtures are exempt (keep them
  under 256 KB). When a remote is added, the host must support LFS.
- **Acceptance:** `git check-attr filter assets/audio/x.ogg` reports `lfs`, and
  `git check-attr filter assets/maps/x.png` reports `unspecified`. The rule is documented in `AGENTS.md`.
- **Tests:** —

### P0-04 · CI workflow
- **Depends:** P0-02, a remote.
- **Paths:** `.github/workflows/ci.yml` (or the forge's equivalent)
- **Spec:** Ubuntu runner, installs the system packages from `docs/architecture.md`, caches
  `~/.cargo` + `target`, runs `scripts/check.sh`. Add a second job that only builds the
  `x86_64-pc-windows-msvc` target on `windows-latest`. No GPU tests in CI.
- **Acceptance:** green on `main`.

### P0-05 · Tunables pipeline
- **Depends:** P0-01
- **Paths:** `crates/pinger/src/tuning.rs`, `assets/tuning/*.ron`
- **Goal:** Every gameplay number is editable at runtime without recompiling.
- **Spec:**
  - A generic `TunablesPlugin<T>` for any `T: Asset + Resource + Default + Clone + DeserializeOwned`.
    It registers a RON asset loader for `assets/tuning/<name>.ron`, inserts `T::default()`
    at startup, replaces the resource when the asset (re)loads, and logs a warning (not a panic)
    on parse errors.
  - Ship `materials.ron` (`pinger_core::MaterialPalette`) and `wave.ron`
    (`pinger_acoustics::timing::WaveTiming`) first. Later tasks add `vessel.ron`, `fauna.ron` and so on.
  - Pure-crate structs stay Bevy-free. The game crate wraps them in a newtype that derives
    `Asset`/`Resource`, or uses `#[derive(Asset, TypePath)]` on a wrapper.
  - ~~`AppState::Boot` waits until all registered tunables have loaded once (with a 2 s timeout falling back to defaults).~~
    *As built:* the initial values are read synchronously at app build (deterministic); the asset path is used only for hot reload.
  - Consumers read tunables as resources **every frame**. Nothing derived from a tunable is cached at startup.
    This is essential for the sound speed (ADR 0004).
- **Acceptance:** Editing `assets/tuning/wave.ron` while `cargo dev` runs changes the
  resource within 1 s, with a log line, and pings already in flight continue at the new speed. A malformed file keeps the previous values and logs the error.
- **Tests:** A headless test loads a RON string through the loader and gets the expected struct. Every shipped
  `.ron` parses (a pure test in each owning crate that reads the file from `assets/tuning`).

### P0-06 · Dev overlay
- **Depends:** P0-01
- **Paths:** `crates/pinger/src/dev.rs`, `Cargo.toml` (feature `dev` adds `bevy-inspector-egui`, `bevy_egui`)
- **Spec:** `F1` toggles a world inspector. `F2` toggles an FPS/frame-time panel. `F4` opens a
  **playtest tuning panel**: sliders for the sound speed (clamped to `PLAYTEST_RANGE_MPS`) and the other
  top tunables. It has "save to RON" (writes `assets/tuning/*.ron`) and 60 / 90 / 120 m/s preset buttons for A/B tests. `F3` cycles
  debug overlays (registered by other plugins through a `DebugOverlays` resource of named bools).
  Behind `feature = "dev"` only, so release builds do not compile egui.
- **Acceptance:** `cargo dev` shows both panels. A default `cargo build` does not compile egui
  (`cargo tree -p pinger -e normal | grep egui` is empty).
- **Tests:** —

### P0-07 · Headless test harness helpers
- **Depends:** P0-01
- **Paths:** `crates/pinger/src/testing.rs` (`#[cfg(any(test, feature = "testing"))]`), `crates/pinger/tests/`
- **Spec:** `headless_app()` builds the `headless-cpu` runtime mode (P0-08): MinimalPlugins + StatesPlugin + the core plugins with
  `TimeUpdateStrategy::ManualDuration(1/60 s)`. Also `step_fixed(app, n)` and
  `run_until(app, pred, max_frames)`, and a way to inject input actions (after P2-08).
- **Acceptance:** `tests/headless_core.rs` uses the helpers. A test proves that `FixedUpdate` runs exactly `n` times for `n` steps.
- **Tests:** as above.

### P0-08 · Runtime modes + CLI
- **Depends:** P0-07
- **Paths:** `crates/pinger/src/{lib,cli,runtime}.rs`
- **Goal:** One function builds the app for any of the three modes in ADR 0008 R5, so tests, agents and
  humans run the same game.
- **Spec:**
  - `RuntimeMode::{Windowed, HeadlessCpu, HeadlessGpu}` and `build_app(mode, &LaunchOptions) -> App`.
    `HeadlessCpu` adds no render, winit or audio plugins at all. `HeadlessGpu` follows Bevy 0.20's
    `examples/app/externally_driven_headless_renderer.rs` (no winit, `RenderTarget::Image`, the harness pumps
    `update()` and polls the device).
  - CLI (no clap needed; a hand-rolled parser like `trenchgen` is fine): `--headless cpu|gpu`, `--seed N`,
    `--ticks N` (run N fixed ticks, then exit), `--tunables dir`, `--agent stdio|tcp:<port>` (P2-15),
    `--replay file.pingrec` (P0-10), `--sandbox`.
  - Plugins are tagged by the mode they need. A plugin that needs a window must not be added in headless
    modes: add a test that builds each mode.
  - Fixed tick rate `FIXED_TICK_HZ`. In headless modes, `TimeUpdateStrategy::ManualDuration(1/60 s)`, so one
    `update()` is exactly one fixed tick.
- **Acceptance:** `cargo run -- --headless cpu --ticks 600` exits 0 in well under 10 s with no display
  (also under `env -u WAYLAND_DISPLAY -u DISPLAY`). `--headless gpu --ticks 60` exits 0 on the dev box.
- **Tests:** a build-each-mode test (GPU mode `#[ignore]` as `gpu_headless_builds`).

### P0-09 · Command stream
- **Depends:** P0-07
- **Paths:** `crates/pinger/src/command.rs`, types in `crates/pinger_agent_protocol` (P0-11) or
  `pinger_core` until that crate exists
- **Goal:** ADR 0008 R1: rules read only commands.
- **Spec:**
  - `PilotCommand` (per tick: throttle, yaw, trim target, `blow`/`flood` impulses, system toggles, ping kind +
    optional aim, manipulator, decoy) and `UiCommand` (`Select(id)`, `Back`, `SetSetting{key, value}`,
    `Advance`). Use plain `serde` structs with explicit field names (they are part of the agent protocol).
  - A `CommandSource` resource selects Human (filled from BEI, P2-08), Agent (filled by the session, P2-14) or
    Replay (P0-10). The rules read a `CurrentCommands` resource written once per fixed tick, before the rule sets.
  - `CommandLog` records the commands per tick, run-length encoded.
- **Acceptance:** a test shows that no system outside `command.rs`/`input.rs` reads `ButtonInput`,
  `Gamepad` or the BEI action state (grep-based test over `crates/pinger/src`). Exemptions: dev-only tooling
  (`dev.rs`, the sandbox camera pan) behind `feature = "dev"` or the sandbox state, which never affects gameplay.
- **Tests:** RLE round trip. The grep test above.

### P0-10 · Determinism checksum + replay verify
- **Depends:** P0-09
- **Paths:** `crates/pinger/src/determinism.rs`, `crates/pinger/tests/determinism.rs`
- **Spec:** `WorldChecksum`: a stable hash (FNV/xxhash, never `std` hashers) over the gameplay-relevant state
  (vessel state, creature states, RNG positions, wave-field hash on the CPU backend), computed every N
  ticks. `--replay` runs a `.pingrec` and compares the checksums stored in it, failing on the first
  divergence and naming the tick.
- **Acceptance:** the same seed and command log give an identical checksum sequence in two processes and at
  different `RAYON_NUM_THREADS`.
- **Tests:** a two-run comparison in-process, plus a process-level test using the binary.

### P0-11 · `pinger_agent_protocol` crate
- **Depends:** P0-09
- **Paths:** `crates/pinger_agent_protocol/` (pure; `serde`, `serde_json`, `schemars`)
- **Spec:** `PROTOCOL_VERSION`. Request/Response enums (`Hello`, `Reset{seed, tunables, backend, channel}`,
  `Observe`, `Act{commands}`, `Step{ticks}`, `Macro{..}`, `Note{text}`, `SaveReplay{path}`, `Close`).
  `Observation` (filled in over phases 1–6, with every field optional and versioned). Events. The
  JSON-lines codec. `.pingrec` read/write. JSON Schema export (`cargo run -p pinger_agent_protocol
  --bin schema > docs/agent/protocol.schema.json`).
- **Acceptance:** every type round-trips through JSON. The schema file is generated and committed. Unknown
  fields are ignored (forward-compatible), and a version mismatch is a clean error.
- **Tests:** round trip (proptest), golden JSON samples in `docs/agent/examples/`.
