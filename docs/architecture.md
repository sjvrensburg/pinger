# Architecture

How the code is organised and which conventions every crate follows. *Why*
each choice was made is in [`docs/adr/`](adr/). *What* the game is lives in the
[GDD](design/pinger_game_design_document_v0_2.md), with corrections in the
[review](design/gdd-review.md).

## Crate map

```
crates/
├── pinger_core        pure   units, coordinates, Cell/MaterialId/MaterialPalette, Seed
├── pinger_acoustics   pure   WaveTiming; CPU FDTD reference; waveforms; phosphor ref; passive ambient sweep; acoustic ledger (received level, arrival time, masking)
│                             + tests/wgsl_validate.rs (naga validation of assets/shaders)
├── pinger_trench      pure   TrenchSectorVolume, slice windows, ghost slices, fathometer column, thermoclines, the charted wireframe (`survey`)
├── pinger_vessel      pure   submersible motion, ballast, resources, noise signature
├── pinger_procgen     pure   generation pipeline + `trenchgen` CLI
├── pinger_agent_protocol pure  commands, RLE CommandLog, Request/Response/Observation, JSON-lines codec, .pingrec, schema (docs/agent/)
├── pinger_fauna       pure   creature brains: Heard estimates (P3-03 math), memory/interest, brain FSM, nav graph (test_sector graph), fauna.ron
└── pinger             Bevy   the game: plugins adapting the pure crates; runtime modes; agent session
```

Planned (ADR 0008, headless agent play):

```
├── pinger_bots            pure   scripted policies over the protocol: waypoint_pilot, cautious, reckless, completionist
└── pinger_playtest        pure   bins `pinger-playtest` (batch matrix + reports) and `pinger-mcp` (MCP server)
```

Dependency direction (no cycles, and no `bevy` below the line):

```
                pinger (Bevy)
   ┌──────────┬─────┴──────┬─────────────┐
pinger_procgen │            │             │
   ├────► pinger_trench  pinger_vessel  pinger_acoustics
   └──────────────┴────────────┴─────────────┴──► pinger_core
```

`pinger_acoustics` also depends on `pinger_trench`: the acoustic ledger (P3-01) reads the sector's
thermoclines and samples its volume for occlusion.

`pinger_fauna` (pure creature brains, P3-04) depends on `pinger_acoustics` (it turns ledger receptions into
`Heard` estimates) and `pinger_trench` (the `test_sector` navigation graph). Brains read only `Heard`s, time and
their own state; `BrainInputs` has no field for the sub's position.

`pinger_procgen` also depends on `pinger_fauna` (P4-06): it converts its generated `SectorNav` into the creatures'
`NavGraph` (open question Q86). It depends on `pinger_vessel` for the hull's depth rating (`ResourceTuning`), which the
recorders stay above (P4-12, Q160).

## Game crate plugin layout (target)

| Module / plugin | Phase | Responsibility |
|---|---|---|
| `state` (`PingerCorePlugin`) | 0 | `AppState`, headless-safe rules |
| `runtime`, `cli` | P0-08 | `RuntimeMode` (windowed / headless-cpu / headless-gpu), `build_app(&LaunchOptions)`, `HeadlessRunner`. Add window/render plugins only when `RuntimeMode::renders()` |
| `window` | Q338 | the desktop window: a first size that fits the screen, full screen (setting `video.fullscreen`, `F11`), the icon. Presentation only |
| `files`, `web` | Q329 | `files`: every synchronous file read and the player's saves, from disk or (in a browser) from what the page fetched and `localStorage`; use it instead of `std::fs`. `web` (`wasm32` only): what the page hands the game, and the sector worker. See [`web.md`](web.md) |
| `sim` | P0-07 | `SimTick` and the 60 Hz fixed clock |
| `determinism` | P0-10 | `WorldChecksum` every 60 ticks in `FixedLast`; **plugins owning gameplay state add a `DeterminismSystems::Contribute` system** (`StateHash::add`); `.pingrec` record/replay verify |
| `order` | Q350 | `SimOrderPlugin`: one order for the `FixedUpdate` sets that share a tick's data (who writes sounds or hurts the hull, then who reads it, then the brains); `tests/schedule_order.rs` fails while two conflicting systems have none |
| `command` | P0-09 | `PendingCommands` (human/agent write) → latched in `FixedPreUpdate` (`CommandSystems::Latch`) → `CurrentCommands` (rules read) + `RecordedCommands` (RLE log); `CommandSource` Human/Agent/Replay. Types live in `pinger_agent_protocol::command` |
| `perception` | 1–6 | Everything the player perceives, as data: scope, fathometer, HUD, `HeardCue`s, `UiScreen`, the briefing's `BriefingMap` |
| `agent` | 2–6 | `AgentSession`, JSON-lines transport, oracle channel, replays |
| `presentation` | 0 | cameras, placeholder screens |
| `tuning` | P0-05 | `impl Tunable for T` (file name + `validate`) + `TunablesPlugin::<T>` → `Res<Tuned<T>>`. Read synchronously at build (deterministic; tick 1 has final values), hot-reload in windowed mode; `TunablesInForce` text goes into replays and checksums |
| `wave` | 1 | `WavePlugin` (part of the core plugin, every mode): in `FixedUpdate`, chained `WaveSystems::{Commands, Window, Clock, Emit, Backend}` turn `PingRequest` messages (from `PilotAction::Ping` outside a dive, from the vessel's in-slice ping emissions in one) into `PingSchedule`s, move the toroidal `WaveWindow` with the `WaveFocus` entity, advance the `WaveClock` (N substeps per tick) and build the per-tick `WaveTickInput` (`Res<WaveTick>`): **the backend seam**, consumed in `WaveSystems::Backend` by exactly one backend, the `WaveBackend` resource (`headless-cpu` → `Cpu`, other modes → `Gpu`, `--wave-backend` overrides): the GPU backend (`wave::render`, render modes only: render-world buffers, uploads, `RenderGraph` dispatch, display texture `WavePhosphorImage`) or the CPU backend (`wave::cpu`, P1-12: `WaveGrid` + `PhosphorGrid` in the main world, rayon per `--wave-threads`, hashed into checksums). **Consumers read the backend-agnostic outputs** `PhosphorField` (persistence) and `ListenerSamples` (p at the listener per substep; synchronous on CPU, `GPU_READBACK_LAG_TICKS` late on GPU), never a backend's internals. `WaveListener` entities get a `WaveHearing` (peak envelope at the listener per readback window, both backends; `wave::listeners`, P3-02), which is **diagnostic only** (overlays, presentation, ledger calibration; never gameplay or checksums, Q30). The envelope and phosphor run once per fixed tick, never per rendered frame |
| `crt` | 1 | phosphor persistence, CRT post-process, screen composition |
| `trench` | 2 | current sector (made when the briefing opens, for its map and the dive, Q324), slice-window streaming to the GPU, ghost slices |
| `vessel` | 2 | P2-08: entering `AppState::Dive` (`--dive`, `Select { id: "dive" }`), the sub (`Vessel` + `WaveFocus`); `VesselSystems::Step` runs the `pinger_vessel` model from `CurrentCommands` in `FixedUpdate` before `WaveSystems::Commands`, writes `SoundEmitted` and `ResourceAlarm` messages |
| `input` | 2 | P2-08: `bevy_enhanced_input` contexts (`TitleControls`, `DiveControls`) → `PendingCommands`, windowed only; the only place BEI actions become commands (`docs/controls.md`). `input::touch` (Q332): fingers, and the mouse in menus, → the same commands |
| `touch` | Q332 | `TouchControls` (shown or not, which page, what the fingers hold), `layout` (pure: where the stick and buttons sit on a tablet, a phone on its side and a phone upright), `draw` (the buttons and their lamps). Presentation and input only: nothing is hashed. What a phone shows of the console is `console::phone` |
| `fathometer`, `hud`, `waterfall`, `scope_marks`, `guidance` | 2–6 | the fathometer strip, the gauges' texts and tones (`hud::panel_lines`), the bearing-time display, the scope's lettering, Moss's rim mark; each draws into its console slot (or the full-screen layout off the console). `hud` also draws the menu cards, and on the briefing and the pause screen the map of the sector (`hud::briefing_map`, Q324, Q357): lines projected and drawn on the CPU from `perception::BriefingMap` |
| `console`, `palette` | Q270 | the cockpit console (windowed and replay exports only): `console::layout` (pure, tested) gives every panel, screen and readout rect for a target size and `ConsoleView`; `ConsoleScreen` eases between views (`PilotAction::Focus`, latched as `perception::ConsoleFocus`); a backdrop `Material2d` (camera order -3) draws panels, bezels, screws and plates; `console::wrap` (Q336) folds the finished console view round the pilot in one pass after the UI, on screens without touch controls (everything still places itself on the flat layout; pointers go through `ConsoleScreen::flat`); the CRT camera draws into the sonar screen's viewport (no clear); the fathometer, BTR and slow-scan comms picture are UI materials at their slots; `console::readouts` (pure) turn `HudState` into lamps, bars and texts drawn by a node pool. Colours: `palette.ron` (`Palette`, not hashed), passed to every shader as uniforms |
| `emission` | 2–3 | the single `Emission` stream (ADR 0006): `SoundEmitted` messages, written in `FixedUpdate` by the vessel and creatures (`AiSystems::Emit`), read by the wave (in-slice pings), the ledger and audio |
| `acoustics` | 3 | P3-10: `SoundsInFlight` keeps every `SoundEmitted` (`AcousticsSystems::Record`, after the producers) until its front passes its reach; each listener's `Ear` gets each sound once, on the tick its front arrives (`t + r/c`), through the acoustic ledger (`acoustic_env`: sector volume + thermoclines, open water outside a dive). Shared by the sub's hydrophone (`perception::hearing`, `HeardCue`s) and creatures (P3-03) |
| `ai` | 3 | P3-03 glue + P3-05: `AiPlugin`. On entering a dive, `creatures.ron` (`CreatureTuning`: `spawn` on/off, the spawn list, bodies, Latcher rules, the debug-deterrent gate) spawns one `Creature` entity per `SpawnPoint` (stable `CreatureId` = list order; species, kinematic `Body`, `pinger_fauna::CreatureBrain`, an `Ear`, an optional `Attachment`) plus the `CreatureNav` graph; they despawn on leaving it. Per tick, in id order: `AiSystems::Emit` (after `VesselSystems::Step`, before `AcousticsSystems::Record`) writes creature sounds (the attached Latcher's `LatcherScrape`, a creature `EmissionKind`, so the hydrophone hears it as a world cue, not `self`); `AiSystems::Think` (after `Record`) hears through `SoundsInFlight::hear` + `perceive` (`ai::perception`), decides `Touch` (contact only while investigating or hunting; Latcher detach rules in `ai::latcher`), ticks the brain (`fauna.ron`), acts (`CreatureEvent`: attached / released / struck) and steers (kinematic, accel-limited, never through rock, straight at the goal across open water). Every creature is hashed in id order. The spectator map draws them; nothing fair does (Q40–Q44). P6-12 adds the Chatterer swarms (`ai::prey`, `Prey` entities; brain `pinger_fauna::prey`), the Listener's prey: heard like any contact, caught by a Listener hunting them (`PreyCaught`, the `feed` state, a `listener.kill` cue), hashed after the creatures (Q210–Q216). Q356 adds the Siltback (`ai::siltback`): attaches like the Latcher and drains the hull; lying on its bed it is solid silt in the wave window; after one grip, or past its leash, it goes home and hears nothing until it is there |
| `death_scene` | Q351 | what the 10 s after the end of a dive look and sound like, as data: a `Script` per kind of death (`death_scene.ron`, not hashed) and the `Moment` of it that is on; also the red light while the air is critical (`AlarmLight`, from the HUD's own alarms). `console::wrap` draws lamps, red light and eyes over the whole picture; `console::flood`, the pass after it, plays the film of simulated water (`assets/art/flood/flood.bin`, made by `scripts/flood/`), which bends the live picture behind it; `audio::death` plays its take and hushes the hydrophone, the foley fades the breath, and `audio::fade` lets go of what was still sounding when the dive ended. `flow::DeathSequence` is the clock |
| `audio` | 5, Q345 | seedling buses, hull foley, hydrophone spatialisation; `audio::music`: a loop on the title and one on the briefing, which sinks as the dive begins. Dives have no music |
| `dive` | 6 | dive flow, recorders, extraction, failure |
| `recorders`, `drone` | P6-02, Q326 | the contract: the arm, the beacons, the buoy (hidden until every recorder is aboard, `exit_in_recorders`) and the dock. `drone` is the one bottle of air: `Drone` (off, ready, coming, waiting, spent), its way through the sector's nav graph and its motor; hashed with the recorders' state |
| `telemetry` | P6-05 | playtest telemetry: the windowed game's opt-in `.pingrec` (`--record-dir`, `telemetry::record`), and `--summary` (`telemetry::summary`): a replay re-run with the read-only `TelemetryPlugin` (oracle data; only summary runs add it, never observed or hashed) into a `pinger_agent_protocol::telemetry::TelemetrySummary`; `trenchgen --heatmap` draws it (`docs/playtests/telemetry.md`) |
| `dev` (feature `dev`, windowed only) | P0-06 | F1 inspector, F2 frame time, F3 cycles `DebugOverlays` (register yours behind `cfg(feature = "dev")`), F4 playtest tuning panel with save-to-RON |

### Frame / schedule outline

```
FixedUpdate (60 Hz)          commands (human BEI | agent | replay) → vessel model → collisions → emissions
                             → wave window → slice-window streaming (P2-09) → wave clock (substeps; CPU backend
                             steps here) → ledger → AI brains → perception
Update                       renderers/audio draw perception data (windowed only)
Render world:
  Render/Prepare             upload emitters, material window strips (whole window on a depth resample), listener positions
  Render/PrepareBindGroups   bind groups
  RenderGraph (before camera_driver)
      (fdtd substep → listener sampling) ×N  →  per-frame envelope  →  phosphor persistence
  Readback of the listener bank (2 frames late) → ReadbackComplete observer → WaveHearing (diagnostic only, Q30; not AI)
Camera pass                  console backdrop (order -3) → CRT composite into the sonar screen's viewport (-1)
                             → UI (0): fathometer strip, BTR, slow-scan comms picture, readouts (Q270)
  headless-gpu: Readback of OffscreenTarget on request → LatestScreenshot (frame of tick T after update T+2, P1-14)
```

## Conventions

**Units and axes.** SI throughout: metres, seconds, kilograms. `x` grows east
and `y` north (screen up). **`z` is depth in metres, positive downward.**
Horizontal cells are 1 m. Slices are 5 m apart. Constants live in
`pinger_core::units`. Acoustic levels are dB relative to an arbitrary
reference that is fixed for the whole project (`0 dB` = the quietest sound a
default hydrophone resolves).

**Trench storage (ADR 0005).** `pinger_trench::TrenchSectorVolume` addresses cells as signed `(x, y, slice)`, slice 0
at the sector's `z_origin`. Every read outside the sector returns solid rock, so neighbour lookups need no bounds
checks. Write large regions with `fill_box`, then call `compact()` before handing a sector to the game.

**Terrain queries (P2-03).** Movement code sees terrain as `pinger_core::DensityField`: density in `[0, 1]`
(solid at or above `SOLID_DENSITY_THRESHOLD`) and its gradient in 1/m, `(x east, y north, z down)`. **The gradient
points into rock**, so `-gradient` pushes out of a wall. The volume's field interpolates trilinearly between cell
centres `(x + 0.5, y + 0.5)` and slice depths, and is closed (rock outside the sector). The fathometer's
`pinger_trench::column` profile is open instead: no crossing within the stored slices means `None`.

**Bevy transforms.** A `Transform` is for drawing only. Authoritative position
is a `TrenchPos` component (or `pinger_vessel` state). Screen-space is a
projection that the presentation code owns.

**Agent parity (ADR 0008).** The rules read only `CurrentCommands`. Everything perceivable is produced as data in
`perception`, and presentation/audio only render it. Each feature is playable headlessly through the same path.
Fair observations never include hidden state, and the oracle is a separate, flagged channel.

**Time.** Simulation rules run in `FixedUpdate`, and that includes the wave clock. Anything about acoustic arrival
time uses `pinger_acoustics::timing::WaveTiming` (ADR 0004). The game sound speed
(default 90 m/s at Courant 0.8 since P1-17) is a **playtest dial**: read the resource every frame and never cache
anything derived from it. Express ranges in metres or cells, and loudness in dB.

**Determinism.** All randomness derives from `pinger_core::Seed` through labelled
sub-streams (`derive("sector/3/carve")`), fed into `rand_chacha::ChaCha8Rng`.
`thread_rng`/`rand::rng()`, `HashMap` iteration order and wall-clock time never
influence generated content. Rayon parallelism must give the same output for
every thread count (seed per work item; collect in index order).
Checksums include the CPU wave field, so they are bit-exact on the CPU wave
backend only and differ between backends: replay on the backend a `.pingrec`
names (its `backend` field, e.g. `headless-gpu+cpu-wave`).

**GPU ↔ CPU layouts.** Every struct shared with WGSL is `#[repr(C)]` + `Pod`, has a
size/offset test, and has a comment naming the WGSL struct it mirrors. WGSL files
are self-contained (no `#import`) so naga validates them offline.

**Tunables.** Gameplay numbers do not live in code as magic constants. They live
in a `serde` struct with a `Default` and, from P0-05, a RON file under
`assets/tuning/`.

**Errors.** Pure crates return `Result` with `thiserror` enums for recoverable
errors and `debug_assert!` for internal invariants. There is no `unwrap()` outside
tests (clippy warns). Use `expect("why this cannot fail")` when it truly cannot.

**Logging.** Use `tracing` macros through Bevy (`info!`, `warn!`). Pure crates do not log.
They return data.

## Testing strategy

| Layer | Tool | Where | Runs in |
|---|---|---|---|
| Unit | `#[test]`, `approx` | each pure crate | `check.sh --quick` |
| Invariants | `proptest` | pure crates (coords, storage, procgen) | `check.sh --quick` |
| Shader validity | naga 30 | `pinger_acoustics/tests/wgsl_validate.rs` | `check.sh --quick` |
| Determinism and snapshots | `insta` hashes of generated sectors | `pinger_procgen/tests` | `check.sh --quick` |
| Headless ECS scenarios | `pinger::testing::{headless_app, step_fixed, run_until}`: one `update()` = one fixed tick (`SimTick`) | `crates/pinger/tests` | `check.sh` |
| GPU parity | raw `wgpu` 30, same WGSL, compared with the CPU reference | `#[ignore]`d tests named `gpu_*` | `PINGER_GPU_TESTS=1 scripts/check.sh` |
| Determinism | checksum sequence over replays, 2 processes, varied thread counts | `crates/pinger/tests/determinism.rs` | `check.sh` |
| Agent scenarios | bots via session API / stdio, headless-cpu | `#[ignore]`d `agent_*` tests | `PINGER_AGENT_TESTS=1 scripts/check.sh` |
| Agent playtests | `pinger-playtest` matrix + MCP LLM runs | `playtest_logs/` | phase gates, nightly later |
| Manual | playtest checklists in `docs/playtests/` | — | phase gates |

## Performance budgets

**Minimum spec (decided 2026-12-12):** a mid-range integrated GPU (Radeon 780M / Intel Arc
iGPU class, 2023+) at 1080p60. The budgets below are for the **minimum spec**. The dev box
(Radeon 8060S) is roughly 2× faster, so on the dev box aim for about **half** of each GPU
figure. Re-measure on real minimum-spec hardware (or a Steam Deck-class device) when one is available;
P6-07 measured whole dives on the dev box (`docs/perf.md`, `scripts/perf-dive.sh`).

| Item | Budget |
|---|---|
| FDTD 512², up to 8 substeps + envelope | ≤ 2.0 ms GPU |
| Phosphor + CRT composite at 1600×900 | ≤ 1.0 ms GPU |
| Listener sampling + readback (≤ 64) | ≤ 0.2 ms GPU, ≤ 1 frame latency |
| FixedUpdate (vessel + AI + ledger) | ≤ 1.0 ms CPU |
| Sector generation incl. readability check | ≤ 10 s (background task) |
| Sector memory | ≤ 100 MB |
| Headless-cpu speed (dev box, 1 process) | ≥ 5× real time with a ping in flight; ≥ 50× quiet |
| Max FDTD substeps per frame | 16 (`MAX_SUBSTEPS_PER_FRAME`) |

## Dev environment

- Toolchain pinned in `rust-toolchain.toml` (1.99.1, plus the `x86_64-pc-windows-gnu` target).
- Linker: rust-lld is the default on x86_64 Linux, so nothing to configure.
- Linux system packages (Fedora): `alsa-lib-devel libxkbcommon-devel
  wayland-devel vulkan-loader-devel` (all present on the dev box).
  Debian/Ubuntu: `libasound2-dev libxkbcommon-dev libwayland-dev`.
- `cargo dev`: run with dynamic linking, asset hot-reload and frame diagnostics.
- `cargo lint`, `scripts/check.sh [--quick]`, `cargo trenchgen --seed N`.
- `BEVY_ASSET_ROOT` is set in `.cargo/config.toml`, so every crate uses the
  workspace-level `assets/`.
- Bevy API reference for the pinned version: `scripts/fetch-bevy-ref.sh` → `target/bevy-ref/`.
- Windows cross-builds: `mingw64-gcc` (installed on the dev box) and `scripts/package-windows.sh`;
  see [`windows.md`](windows.md) (P6-07).
