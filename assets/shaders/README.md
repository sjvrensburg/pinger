# Shaders

- Plain WGSL, **self-contained** (no `#import`), so that
  `crates/pinger_acoustics/tests/wgsl_validate.rs` can validate every file offline with naga 30
  (the version Bevy 0.20.1's wgpu uses).
- Structs shared with Rust: the Rust side is `#[repr(C)]` + `Pod`, with a layout test, and both sides carry a
  `keep in sync with ...` comment.
- The CPU reference in `pinger_acoustics` is canonical. Compute shaders port it operation for operation
  (P1-05), and `gpu_fdtd_matches_cpu` (P1-09) checks parity.
- `smoke.wgsl` only exists so the validation test has something to check. Delete it in P1-05.
