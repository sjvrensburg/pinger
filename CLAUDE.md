# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

@AGENTS.md

The import above is the binding guide: hard rules, commands, git workflow. Pick work from the status
tables in `docs/plan/phase-*.md`. The notes below cover what you would otherwise have to piece
together from several files.

## Commands not listed in AGENTS.md
```bash
cargo test -p pinger --test determinism            # one integration test file of the game crate
cargo test -p pinger_acoustics fdtd::tests::wave_speed   # one unit test (filter by path)
cargo test --release -p pinger_acoustics -- --ignored perf_ --nocapture   # FDTD throughput
cargo clippy -p pinger --features dev --all-targets -- -D warnings          # dev-only egui code (check.sh runs it)
cargo run -p pinger_agent_protocol --bin schema > docs/agent/protocol.schema.json  # after changing protocol types
cargo run -- --headless cpu --ticks 600 --tunables some/dir   # tunables from another directory
```
Integration tests in `crates/pinger/tests` also start the built binary through `CARGO_BIN_EXE_pinger` (process-level checks).

## How the game crate fits together
- **App construction:** `runtime::build_app(&LaunchOptions)` is the only way an app is built, for humans, tests and agents.
  - `cli.rs` parses the arguments.
  - `HeadlessRunner` / `update_once` pump headless apps.
  - `TimeUpdateStrategy::FixedTimesteps(1)` makes one `update()` exactly one fixed tick. On a fresh app the first update only starts the clock, which `step_fixed` handles.
  - Only add window or render plugins when `RuntimeMode::renders()` says so.
- **Per-tick order:**
  - `FixedFirst`: `SimTick` += 1.
  - `FixedPreUpdate`: the `CommandSystems::Latch` system copies `PendingCommands` (or `ReplayFeed`) into `CurrentCommands`, and appends to `RecordedCommands`.
  - `FixedUpdate`: the rules run, reading only `CurrentCommands`.
  - `FixedLast`: on checkpoint ticks, `DeterminismSystems::{Begin, Contribute, Finish}` run in that order.
- **New gameplay state:** a plugin that owns gameplay state must add a `DeterminismSystems::Contribute` system that calls `StateHash::add` (hash floats by bit pattern, iterate in a stable order). Otherwise replays cannot detect divergence in it.
- **Tunables:**
  - Make a type tunable with `impl Tunable for T` (file stem + `validate`) in `tuning.rs` and register `TunablesPlugin::<T>` in `GameTunablesPlugin`.
  - Read the values as `Res<Tuned<T>>` every frame.
  - The initial load is synchronous (deterministic); hot reload happens only in windowed mode.
  - `TunablesInForce` (the RON text) goes into `.pingrec` headers and into checksums.
- **Campaign** (`campaign/`, Q248): `Campaign` is hashed gameplay state changed only by commands.
  - A campaign dive's sector is `generate(campaign seed, sectors cleared)`; `trench::sector::current_request` decides it.
  - A save reaches the game as `UiCommand::LoadCampaign` on the first tick (`campaign::store`), never as a resource read by a rule.
- **Agent protocol types** live in the pure crate `pinger_agent_protocol`: commands, the RLE `CommandLog`, sessions, the codec and `.pingrec`.
  - Wire format: snake_case names, missing fields take defaults, unknown fields are ignored.
  - Changing a type means regenerating the schema. A test fails while the schema is stale.
- **Wave solver:** `pinger_acoustics::fdtd::WaveGrid` is canonical, and the GPU port must follow the floating-point order written in its module docs.
  - Walls are a rigid mirror plus a calibrated `wall_loss`. They are **not** the `R·p` rule from the GDD and plan (see review A3.1).
  - Sources must be zero-mean.
  - `step` (serial) is canonical. `step_par` (rayon) is bit-identical to it.

## Bevy 0.20 details that differ from older examples
- Observers take `On<Add<Camera>>`, not `On<Add, Camera>`.
- Text sizes are `TextFont { font_size: FontSize::Px(..) }`.
- Buffered events are `Message`s (`MessageReader<AssetEvent<T>>`).
- Do not enable `bevy/dev`; it needs the 3D pipeline. The `dev` feature lists the exact Bevy features it uses instead.

## Environment gotchas
- On Wayland, a hidden or occluded `cargo dev` window stops updating. To watch it run in the background, use `env -u WAYLAND_DISPLAY cargo dev` (X11). Unfocused windows tick at about 1 fps.
- Background-agent worktrees live in `.claude/worktrees/`, which is git-ignored. Rebase their branches onto `main` before fast-forwarding, and regenerate `Cargo.lock` on conflicts.
- Temporary screenshots or other debug code must not be committed. Verify with `git diff` before you commit.
