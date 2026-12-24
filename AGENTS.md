# AGENTS.md: working on PINGER

PINGER is a 2.5D top-down sonar horror game written in Rust with **Bevy 0.20.1**. It must also be **fully
playable headlessly by AI agents** for automated playtesting (ADR 0008).
The screen is a CRT sonar display, and what the player sees comes from a GPU wave
simulation. Every ping that reveals the world also tells creatures where you are.

## Read before you write code
1. `docs/plan/README.md`: the phased plan, the task format and the definition of done. **Pick a task from there.**
2. `docs/architecture.md`: crate map, conventions (units, **z = depth, positive down**), testing, budgets.
3. `docs/design/gdd-review.md`: where the implementation departs from the GDD, and why.
4. `docs/adr/`: decisions. Follow *Proposed* ADRs as defaults.
5. The GDD (`docs/design/pinger_game_design_document_v0_2.md`) is for intent. **Do not implement its
   section 10 shader code literally**: it has known bugs (review section A3/A4).

## Commands
```bash
scripts/check.sh            # THE gate: fmt + clippy -D warnings + all tests + typos
scripts/check.sh --quick    # pure crates only (seconds); use while iterating
cargo dev                   # run the game (dynamic linking, hot reload, diagnostics)
cargo run                   # run the game (normal build)
cargo test -p pinger_acoustics      # one crate
cargo trenchgen --seed 42           # procgen CLI
scripts/fetch-bevy-ref.sh   # Bevy examples at the pinned version → target/bevy-ref/
PINGER_GPU_TESTS=1 scripts/check.sh # also run #[ignore]d gpu_* tests (needs a GPU)
PINGER_AGENT_TESTS=1 scripts/check.sh # also run #[ignore]d agent_* bot tests (slower)
cargo run -- --headless cpu --seed 1 --ticks 600   # headless, no GPU (also: --headless gpu)
cargo run -- --headless cpu --seed 1 --ticks 600 --record out/run.pingrec   # prints checksum=…, writes a replay
cargo run -- --headless cpu --replay out/run.pingrec  # re-runs it; exit 1 + tick on divergence
cargo run -- --help                 # all launch options
cargo run -- --headless cpu --seed 1 --agent stdio   # serve the agent protocol (docs/agent/README.md)
scripts/build-web.sh && node scripts/web-smoke.mjs   # the browser version (docs/web.md): build, then try it in Chrome
scripts/watch-bot.sh 16           # demo: waypoint_pilot flies the test sector, then watch the replay (--video OUT.mp4 for a video)
```

## Hard rules
- **Pure crates never depend on `bevy`.** That means `pinger_core`, `pinger_acoustics`, `pinger_trench`,
  `pinger_vessel`, `pinger_procgen`, `pinger_agent_protocol`, `pinger_fauna`, `pinger_bots`, `pinger_playtest`. Only `crates/pinger` uses Bevy.
- **Bevy 0.20 APIs only.** Render/compute passes are systems in the `RenderGraph` *schedule*, and GPU→CPU readback
  is the `Readback` component (ADR 0002). Do not copy older tutorials (the `Node` trait, `RenderLabel`,
  `add_render_graph_node`, manual `map_async`). When unsure, read `target/bevy-ref/examples/`.
  Do not change pinned crate versions without an ADR.
- **Determinism:** all randomness goes through `pinger_core::Seed` → `ChaCha8Rng`. No `thread_rng`, no wall-clock
  time, and no `HashMap` iteration order in generated content.
- **Shaders:** plain, self-contained `.wgsl` in `assets/shaders/` (no `#import`). Each Rust struct shared with
  WGSL is `#[repr(C)]` + `Pod`, with a layout test. The CPU reference in `pinger_acoustics` is canonical, and the GPU must match it.
- **Agent parity (ADR 0008).** The rules read only `PilotCommand`/`UiCommand` (never keyboard or mouse state).
  Everything the player can perceive is produced as data in `perception`, and renderers/audio only draw it.
  Gameplay runs in `FixedUpdate` (including the wave clock) and must be deterministic for a given seed and
  command log. Fair observations never leak hidden state, and oracle data is a separate type. Every
  feature ships with a headless test that drives it through commands.
- **Tunables, not magic numbers:** gameplay values live in serde structs with `Default`, loaded from
  `assets/tuning/*.ron` (P0-05).
- **Tests come with the code.** Every task lists the tests it needs. Untested work is not done.
- **No `unwrap()` outside tests.** Use `expect("reason")` for true invariants, and `Result` otherwise.
- **Stay in scope.** Touch the paths your task names. Put design questions in `docs/design/open-questions.md` with a
  default, implement the default, and move on. Do not edit the GDD.
- **Binary assets:** audio, image, font and source-art files under `assets/` go through git-lfs automatically
  (`.gitattributes`). Keep `assets/maps/` test fixtures small (under 256 KB, not in LFS).
- **Licensing:** the code is MIT or Apache-2.0, everything else CC0 (Q341, `README.md`). Third-party assets must be
  **CC0, public domain, CC-BY or OFL only**. Never add CC-BY-SA, CC-BY-NC, GPL-licensed or "free for use"-without-a-licence assets. Every third-party
  file gets a row in `assets/LICENSES.md` **in the same commit**. Rust dependencies must be permissively licensed
  (MIT, Apache-2.0, BSD, Zlib, ISC, CC0, Unicode). Ask before adding anything copyleft. After a change of
  dependencies run `scripts/third-party.sh`: it lists their licences in `packaging/THIRD-PARTY.txt`, and the gate checks it.
- **The sound speed is a playtest dial** (ADR 0004): never cache values derived from `WaveTiming`, and express
  ranges in metres/cells and loudness in dB.

## Git workflow
- `main` is always green. Push only when the project lead asks.
- Commits carry the no-reply address GitHub gives the lead's account, not a personal one (`git config user.email`).
- One branch per task: `p<phase>/<ID>-<slug>`, for example `p1/P1-02-cpu-fdtd`. When agents run in parallel,
  use separate git worktrees.
- Commit message subject: `P1-02: CPU reference FDTD solver`. The body says what, why, and any departures.
- Update your task's row in the phase status table (and only that row) in the same branch.
- Run `scripts/check.sh` before every commit you intend to merge.

## Repository map
```
assets/            shaders/, tuning/ (RON), maps/, audio/ (later), LICENSES.md
crates/            pinger_core, pinger_acoustics, pinger_trench, pinger_vessel, pinger_procgen, pinger_fauna, pinger (Bevy)
docs/design/       GDD, review, open questions
docs/adr/          architecture decision records
docs/plan/         phased plan (phase-*.md) + roadmap
docs/playtests/    playtest protocols and reports (from phase 1)
scripts/           check.sh, fetch-bevy-ref.sh
```
