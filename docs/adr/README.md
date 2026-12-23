# Architecture decision records

One file per decision: context, decision, consequences. Status is one of
*Proposed*, *Accepted*, *Superseded by NNNN*. Agents may **propose** an ADR in
a task branch. Only the project lead marks one *Accepted*. Proposed ADRs are
followed as defaults until they are answered.

| ADR | Title | Status |
|-----|-------|--------|
| [0001](0001-workspace-and-pure-core.md) | Cargo workspace with engine-free core crates | Accepted (scaffold) |
| [0002](0002-bevy-020-render-schedule.md) | GPU work as Bevy 0.20 `RenderGraph`-schedule systems | Accepted (scaffold) |
| [0003](0003-toroidal-wave-window.md) | World-anchored toroidal wave window with sponge border | Accepted 2026-12-12 |
| [0004](0004-acoustic-time-scale.md) | Game sound speed instead of real speed of sound | Accepted 2026-12-12 (90 m/s at Courant 0.8 since P1-17, tunable) |
| [0005](0005-trench-storage.md) | 2-byte cells, tiled slices, material palette | Accepted 2026-12-12 |
| [0006](0006-hybrid-acoustic-perception.md) | One emission pipeline; analytic ledger + GPU readback | Accepted 2026-12-12 |
| [0007](0007-audio-stack.md) | bevy_seedling (Firewheel) with built-in HRTF; no bevy_audio | Accepted 2026-12-12 |
| [0008](0008-headless-agent-play.md) | Fully playable headlessly by AI agents (fair/oracle, CPU+GPU backends, JSON-lines + MCP) | Accepted 2026-12-12 |
| [0009](0009-browser-version.md) | Two browser builds (WebGPU and WebGL 2), the page picks one | Accepted 2026-12-23 |
