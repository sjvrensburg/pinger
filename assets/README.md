# assets/

Bevy loads assets from here (`BEVY_ASSET_ROOT` points at the workspace root when running through cargo).

| Dir | Contents | Phase |
|---|---|---|
| `shaders/` | self-contained WGSL compute and display shaders, validated by `cargo test` | 1 |
| `tuning/` | RON tunables, hot-reloaded in `cargo dev` | P0-05 |
| `maps/` | hand-authored test fixtures (small) | 1–2 |
| `audio/` | sound (git-lfs, P0-03) | 5 |
| `fonts/` | OFL fonts | 2 |
| `text/` | comms lines, contracts | 6 |

Every third-party file needs a row in [`LICENSES.md`](LICENSES.md).
