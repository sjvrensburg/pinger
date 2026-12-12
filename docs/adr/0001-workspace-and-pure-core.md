# ADR 0001: Cargo workspace with engine-free core crates

**Status:** Accepted (scaffold, 2026-12-12)

## Context
Most of PINGER's risk sits in simulation rules: wave propagation, buoyancy,
exposure, procgen validity. Bevy crates take minutes to compile, and an ECS
test needs an `App`. Coding agents work best with fast, deterministic unit tests.

## Decision
- `crates/pinger_core`, `pinger_acoustics`, `pinger_trench`, `pinger_vessel` and
  `pinger_procgen` are **pure Rust** and must never depend on `bevy`. They share
  `glam` at the same version as `bevy_math` (0.33), so values cross the boundary
  without conversion.
- `crates/pinger` is the only Bevy crate. It holds plugins that adapt the pure
  models (systems, components, rendering, audio, input).
- New pure crates are allowed when a domain grows (expected: `pinger_fauna`
  in phase 3).

## Consequences
- `cargo test --workspace --exclude pinger` runs in seconds. `scripts/check.sh --quick` uses it.
- Some duplication of plain data types into Bevy `Component` newtypes is expected and accepted.
- The CPU acoustics crate becomes the oracle for the GPU implementation (parity tests).
