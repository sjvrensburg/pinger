# Phase 0: Foundation

Goal: a workspace any agent can build, test and extend safely. Most of it was
delivered by the scaffold commit.

| ID | Task | Depends | Lane | Status |
|---|---|---|---|---|
| P0-01 | Workspace scaffold (6 crates, game window, headless test) | — | — | done (scaffold) |
| P0-02 | Dev tooling: toolchain pin, profiles, cargo aliases, `check.sh`, typos, `fetch-bevy-ref.sh` | — | — | done (scaffold) |
| P0-03 | Binary asset policy (git-lfs) | — | — | todo (owner action) |
| P0-04 | CI workflow (when a remote exists) | P0-02 | — | deferred |
| P0-05 | Tunables pipeline (RON assets, hot reload) | P0-01 | D | todo |
| P0-06 | Dev overlay: egui inspector, FPS, debug toggles | P0-01 | A | todo |
| P0-07 | Headless test harness helpers | P0-01 | — | todo |

---

### P0-03 · Binary asset policy
- **Depends:** —
- **Paths:** `.gitattributes`, `assets/LICENSES.md`, `AGENTS.md`
- **Goal:** Keep audio and art from bloating git history.
- **Spec:** The project lead installs `git-lfs` (`sudo dnf install git-lfs && git lfs install`).
  Then add `.gitattributes` tracking `*.wav *.ogg *.flac *.png *.ktx2 *.psd` under
  `assets/` with LFS, except `assets/maps/*.png` test fixtures under 256 KB. Do this **before**
  the first binary asset over 1 MB is committed.
- **Acceptance:** `git lfs ls-files` lists the first audio asset. The rule is documented in `AGENTS.md`.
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
  - `AppState::Boot` waits until all registered tunables have loaded once (with a 2 s timeout falling back to defaults).
- **Acceptance:** Editing `assets/tuning/wave.ron` while `cargo dev` runs changes the
  resource within 1 s, with a log line. A malformed file keeps the previous values and logs the error.
- **Tests:** A headless test loads a RON string through the loader and gets the expected struct. Every shipped
  `.ron` parses (a pure test in each owning crate that reads the file from `assets/tuning`).

### P0-06 · Dev overlay
- **Depends:** P0-01
- **Paths:** `crates/pinger/src/dev.rs`, `Cargo.toml` (feature `dev` adds `bevy-inspector-egui`, `bevy_egui`)
- **Spec:** `F1` toggles a world inspector. `F2` toggles an FPS/frame-time panel. `F3` cycles
  debug overlays (registered by other plugins through a `DebugOverlays` resource of named bools).
  Behind `feature = "dev"` only, so release builds do not compile egui.
- **Acceptance:** `cargo dev` shows both panels. A default `cargo build` does not compile egui
  (`cargo tree -p pinger -e normal | grep egui` is empty).
- **Tests:** —

### P0-07 · Headless test harness helpers
- **Depends:** P0-01
- **Paths:** `crates/pinger/src/testing.rs` (`#[cfg(any(test, feature = "testing"))]`), `crates/pinger/tests/`
- **Spec:** `headless_app()` builds MinimalPlugins + StatesPlugin + the core plugins with
  `TimeUpdateStrategy::ManualDuration(1/60 s)`. Also `step_fixed(app, n)` and
  `run_until(app, pred, max_frames)`, and a way to inject input actions (after P2-08).
- **Acceptance:** `tests/headless_core.rs` uses the helpers. A test proves that `FixedUpdate` runs exactly `n` times for `n` steps.
- **Tests:** as above.
