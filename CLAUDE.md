# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

@AGENTS.md

The import above is the binding guide: hard rules, commands, git workflow. The notes below cover what
you would otherwise have to piece together from several files.

## Where the work is
- Pick work from the status tables in `docs/plan/phase-*.md`. The current queue is the **"Next up"** list
  under the table in `docs/plan/phase-6-vertical-slice.md`; phases 7–12 are still a roadmap.
- Work that comes from a decision of the project lead carries its number from
  `docs/design/open-questions.md` instead of a task ID: commit subject `Q288: …`. Docs-only and plan-only
  commits use `Docs: …` and `Plan: …`.
- `docs/architecture.md` has the per-module table of the game crate (system sets, what each plugin owns).
  Read a module's row there, and the module's own `//!` docs, before changing it.

## Commands not listed in AGENTS.md
```bash
cargo test -p pinger --test determinism            # one integration test file of the game crate
cargo test -p pinger_acoustics fdtd::tests::wave_speed   # one unit test (filter by path)
cargo test --release -p pinger_acoustics -- --ignored perf_ --nocapture   # FDTD throughput
cargo clippy -p pinger --features dev --all-targets -- -D warnings          # dev-only egui code (check.sh runs it)
cargo run -- --headless cpu --ticks 600 --tunables some/dir   # tunables from another directory
cargo build --release -p pinger -p pinger_playtest   # the game + pinger-playtest, pinger-mcp, pinger-soak
target/release/pinger-playtest --help                # bot matrix + report; the tools start the `pinger` binary beside them (or --game PATH)
scripts/replay-video.sh out/run.pingrec out/run.mp4  # a replay as a video (needs a GPU and ffmpeg)
```
Integration tests in `crates/pinger/tests` also start the built binary through `CARGO_BIN_EXE_pinger` (process-level checks).

### Files that tests keep in step with the code
A test fails while one of these is stale. Regenerate it, review the diff and commit it with the change.
```bash
cargo run -p pinger_agent_protocol --bin schema > docs/agent/protocol.schema.json   # protocol types changed
PINGER_BLESS=1 cargo test -p pinger_agent_protocol --test examples    # generated examples in docs/agent/README.md
PINGER_BLESS=1 cargo test -p pinger --test bot_briefing_fixture       # crates/pinger_bots/examples/test_sector_briefing.json
INSTA_UPDATE=always cargo test -p pinger_procgen --test snapshots     # sector hashes, after a deliberate generator change (cargo-insta is not installed)
```
- **Shipped RON equals `Default`.** Tests named `shipped_*` / `*_matches_defaults` compare each
  `assets/tuning/*.ron` with its struct's `Default`. Retuning a value means changing both.
- New wire types also need a sample line in `docs/agent/examples/*.jsonl` (`tests/golden.rs` round-trips them).

## How the game crate fits together
- **App construction:** `runtime::build_app(&LaunchOptions)` is the only way an app is built, for humans, tests and agents.
  - `cli.rs` parses the arguments.
  - `HeadlessRunner` / `update_once` pump headless apps.
  - `TimeUpdateStrategy::FixedTimesteps(1)` makes one `update()` exactly one fixed tick. On a fresh app the first update only starts the clock, which `step_fixed` handles.
  - Only add window or render plugins when `RuntimeMode::renders()` says so.
- **Per-tick order:**
  - `FixedFirst`: `SimTick` += 1.
  - `FixedPreUpdate`: the `CommandSystems::Latch` system copies `PendingCommands` (or `ReplayFeed`) into `CurrentCommands`, and appends to `RecordedCommands`.
  - `FixedUpdate`: the rules run, reading only `CurrentCommands`. Their order comes from named sets, never
    from registration order: `VesselSystems::Step` → `AiSystems::{Move, Emit}` → `AcousticsSystems::Record` →
    `AiSystems::Think`; the chained `WaveSystems::{Commands, Window, Clock, Emit, Backend}` after the vessel
    step; `PerceptionSystems::*` after what they read. Order a new system against these sets. `pinger::order`
    makes the order total, and `tests/schedule_order.rs` fails when two systems share data with no order between
    them (run it with `--features bevy/debug` to see their names).
  - `FixedLast`: on checkpoint ticks, `DeterminismSystems::{Begin, Contribute, Finish}` run in that order.
- **Menus hold the clock** (`flow::menu`): while a `MenuOverlay` is open no fixed tick runs, and menu
  commands are handled in `PreUpdate` without being latched or recorded. `step_fixed(app, n)` and agent
  `step`s then return with fewer ticks than asked, so a test that opens a menu must close it before it
  counts ticks.
- **Something the player perceives** takes four steps: a resource in `perception/` written in `FixedUpdate`
  (hashed, unless it follows entirely from hashed state), a field of the fair `Observation` filled in
  `agent::observe` from `&World`, the regenerated schema, and a renderer that only draws the resource.
  Hidden state goes into `OracleObservation` (`agent::oracle`), a separate type that fair bots cannot name.
- **Presentation never feeds back.** Audio, the console and the replay viewer are added only in
  the modes that present them (see `audio_enabled`, `RuntimeMode::renders()`), and nothing in them is
  hashed. What they show still exists headless as perception data (`HeardCue`s, `HudState`, `MossComms`),
  and that is what tests assert on.
- **New gameplay state:** a plugin that owns gameplay state must add a `DeterminismSystems::Contribute` system that calls `StateHash::add` (hash floats by bit pattern, iterate in a stable order). Otherwise replays cannot detect divergence in it.
- **Files:** the game also runs in a browser (`docs/web.md`), which has no file system. Read shipped files through
  `crate::files`, not `std::fs`, and take time from `bevy::platform::time::Instant`.
- **Tunables:**
  - Make a type tunable with `impl Tunable for T` (file stem + `validate`) in `tuning.rs` and register `TunablesPlugin::<T>` in `GameTunablesPlugin`.
  - Read the values as `Res<Tuned<T>>` every frame.
  - The initial load is synchronous (deterministic); hot reload happens only in windowed mode.
  - `TunablesInForce` (the RON text) goes into `.pingrec` headers and into checksums. So a retune changes
    every checksum, and a replay runs with the tunables it recorded, not the files on disk.
  - Only presentation that no rule or observation reads may set `Tunable::HASHED = false` (the palette).
  - Player settings (`assets/settings/`, `--settings`) are not tunables: never in replays or checksums.
- **Checksums are bit-exact on the CPU wave backend only**, because they include the CPU wave field.
  `--replay` picks the wave backend the `.pingrec` header names; forcing another one with `--wave-backend`
  only warns, and the checksums then diverge.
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
- **Sound and Moss's lines are baked files.** `assets/audio/<name>.wav` replaces the synthesised placeholder
  of that name; Moss's voiced lines and clips are listed in `assets/text/moss_lines.ron`. They are made
  offline with local models (`scripts/moss/README.md`, `scripts/sfx/`); nothing generates sound at game time.

## Bevy 0.20 details that differ from older examples
- Observers take `On<Add<Camera>>`, not `On<Add, Camera>`.
- Text sizes are `TextFont { font_size: FontSize::Px(..) }`.
- Buffered events are `Message`s (`MessageReader<AssetEvent<T>>`).
- Do not enable `bevy/dev`; it needs the 3D pipeline. The `dev` feature lists the exact Bevy features it uses instead.

## Environment gotchas
- On Wayland, a hidden or occluded `cargo dev` window stops updating. To watch it run in the background, use `env -u WAYLAND_DISPLAY cargo dev` (X11). Unfocused windows tick at about 1 fps.
- Background-agent worktrees live in `.claude/worktrees/`, which is git-ignored. Rebase their branches onto `main` before fast-forwarding, and regenerate `Cargo.lock` on conflicts.
- Temporary screenshots or other debug code must not be committed. Verify with `git diff` before you commit.
- Fonts, audio and Moss's clips are git-lfs files. If an asset turns out to be a pointer file
  (`scripts/package-windows.sh` refuses those), run `git lfs checkout`.
- `out/`, `playtest_logs/` and `dist/` are git-ignored tool output. Put recordings, videos and reports
  there; a report that should be kept goes into `docs/playtests/`.
- `PINGER_GPU_TESTS=1` needs a GPU and `--headless gpu` needs one too. `--headless cpu` never touches it,
  so use it for anything that only checks rules.
