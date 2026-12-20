# assets/

Bevy loads assets from here (`BEVY_ASSET_ROOT` points at the workspace root when running through cargo).

| Dir | Contents | Phase |
|---|---|---|
| `shaders/` | self-contained WGSL compute and display shaders, validated by `cargo test` | 1 |
| `tuning/` | RON tunables, hot-reloaded in `cargo dev` | P0-05 |
| `maps/` | hand-authored test fixtures (small) | 1–2 |
| `settings/` | player settings defaults (RON; not tunables, never in replays or checksums) | P5-01 |
| `audio/` | sound (git-lfs): `<name>.wav` replaces the synthesised placeholder of that name (`crates/pinger/src/audio/synth.rs`); `comms/` holds Moss's voiced lines, listed in `text/moss_lines.ron` | 5–6 |
| `art/` | Moss's portrait and talking-head clips for the comms screen (git-lfs) | 6 |
| `fonts/` | OFL fonts | 2 |
| `text/` | briefing, debrief, credits, comms texts and Moss's lines | 6 |

Every third-party file needs a row in [`LICENSES.md`](LICENSES.md).
