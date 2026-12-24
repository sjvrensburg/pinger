//! Layout and interface checks of the compute shaders, without a GPU.
//!
//! `wgsl_validate.rs` only proves the shaders compile. This test parses them
//! with naga and pins what the host (P1-06) and the CPU reference rely on:
//!
//! * every struct shared with Rust has the size and field offsets of its
//!   `#[repr(C)]` twin (naga computes the WGSL layout),
//! * the storage array strides match the Rust element types,
//! * the bindings (group, binding, address space) and which entry point uses
//!   which binding match `assets/shaders/README.md`,
//! * the entry points exist with workgroup size 16 x 16 x 1,
//! * the shared toroidal block is byte-identical in both shaders,
//! * shader constants match their Rust sources.

use std::collections::BTreeMap;
use std::mem::{offset_of, size_of};
use std::path::Path;

use naga::valid::{Capabilities, GlobalUse, ModuleInfo, ValidationFlags, Validator};
use naga::{AddressSpace, Module, StorageAccess, TypeInner};
use pinger_acoustics::gpu::{
    ClearRect, GpuEmitter, GpuMaterial, GpuPalette, PALETTE_SLOTS, SimParams,
};
use pinger_acoustics::phosphor::{
    MIN_RETURN, PHOSPHOR_PINGS, PhosphorParams, PhosphorPing, PhosphorSlot, PhosphorTexel,
};

const FDTD: &str = "fdtd_wave_step.wgsl";
const PHOSPHOR: &str = "phosphor_display.wgsl";

fn source(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/shaders")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn load(name: &str) -> (Module, ModuleInfo) {
    let src = source(name);
    let module = naga::front::wgsl::parse_str(&src)
        .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(&src)));
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(&src)));
    (module, info)
}

/// Size and member offsets (by WGSL name) of struct `name`.
fn struct_layout(module: &Module, name: &str) -> (u32, BTreeMap<String, u32>) {
    let ty = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("struct {name} not found"))
        .1;
    match &ty.inner {
        TypeInner::Struct { members, span } => (
            *span,
            members
                .iter()
                .map(|m| (m.name.clone().expect("named member"), m.offset))
                .collect(),
        ),
        other => panic!("{name} is not a struct: {other:?}"),
    }
}

/// Assert a WGSL struct matches its Rust twin: total size and the offset of
/// every listed (non-padding) member.
fn assert_struct(module: &Module, name: &str, rust_size: usize, members: &[(&str, usize)]) {
    let (size, offsets) = struct_layout(module, name);
    assert_eq!(
        size as usize, rust_size,
        "{name}: WGSL size vs Rust size_of"
    );
    for (member, rust_offset) in members {
        let wgsl = offsets
            .get(*member)
            .unwrap_or_else(|| panic!("{name}.{member} missing in WGSL"));
        assert_eq!(*wgsl as usize, *rust_offset, "{name}.{member} offset");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Space {
    Uniform,
    StorageRead,
    StorageReadWrite,
    StorageTexture,
}

/// Every bound global: (group, binding) -> (name, space).
fn bindings(module: &Module) -> BTreeMap<(u32, u32), (String, Space)> {
    module
        .global_variables
        .iter()
        .filter_map(|(_, g)| {
            let b = g.binding.as_ref()?;
            let space = match g.space {
                AddressSpace::Uniform => Space::Uniform,
                AddressSpace::Storage { access } if access.contains(StorageAccess::STORE) => {
                    Space::StorageReadWrite
                }
                AddressSpace::Storage { .. } => Space::StorageRead,
                AddressSpace::Handle => Space::StorageTexture,
                other => panic!("unexpected address space {other:?}"),
            };
            Some((
                (b.group, b.binding),
                (g.name.clone().expect("named global"), space),
            ))
        })
        .collect()
}

/// Names of the globals entry point `ep` actually touches, sorted.
fn used_globals(module: &Module, info: &ModuleInfo, ep: &str) -> Vec<String> {
    let index = module
        .entry_points
        .iter()
        .position(|e| e.name == ep)
        .unwrap_or_else(|| panic!("entry point {ep} not found"));
    let fi = info.get_entry_point(index);
    let mut out: Vec<String> = module
        .global_variables
        .iter()
        .filter(|(h, g)| g.binding.is_some() && !fi[*h].is_empty())
        .map(|(_, g)| g.name.clone().expect("named global"))
        .collect();
    out.sort();
    out
}

/// Element stride of the runtime-sized storage array bound as `name`.
fn array_stride(module: &Module, name: &str) -> u32 {
    let g = module
        .global_variables
        .iter()
        .find(|(_, g)| g.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("global {name} not found"))
        .1;
    match module.types[g.ty].inner {
        TypeInner::Array { stride, .. } => stride,
        ref other => panic!("{name} is not an array: {other:?}"),
    }
}

fn assert_entry_points(module: &Module, expected: &[&str]) {
    let mut names: Vec<&str> = module
        .entry_points
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    names.sort_unstable();
    let mut want = expected.to_vec();
    want.sort_unstable();
    assert_eq!(names, want, "entry points");
    for ep in &module.entry_points {
        assert_eq!(ep.stage, naga::ShaderStage::Compute, "{}", ep.name);
        assert_eq!(ep.workgroup_size, [16, 16, 1], "{} workgroup size", ep.name);
    }
}

fn f32_constant(module: &Module, name: &str) -> f32 {
    let c = module
        .constants
        .iter()
        .find(|(_, c)| c.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("const {name} not found"))
        .1;
    match module.global_expressions[c.init] {
        naga::Expression::Literal(naga::Literal::F32(v)) => v,
        ref other => panic!("{name} is not an f32 literal: {other:?}"),
    }
}

fn u32_constant(module: &Module, name: &str) -> u32 {
    let c = module
        .constants
        .iter()
        .find(|(_, c)| c.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("const {name} not found"))
        .1;
    match module.global_expressions[c.init] {
        naga::Expression::Literal(naga::Literal::U32(v)) => v,
        ref other => panic!("{name} is not a u32 literal: {other:?}"),
    }
}

fn clear_rect_members() -> [(&'static str, usize); 3] {
    [
        ("origin", offset_of!(ClearRect, origin)),
        ("size", offset_of!(ClearRect, size)),
        ("grid_size", offset_of!(ClearRect, grid_size)),
    ]
}

#[test]
fn fdtd_structs_match_rust_twins() {
    let (m, _) = load(FDTD);
    assert_struct(
        &m,
        "SimParams",
        size_of::<SimParams>(),
        &[
            ("window_origin", offset_of!(SimParams, window_origin)),
            ("grid_size", offset_of!(SimParams, grid_size)),
            ("courant_sq", offset_of!(SimParams, courant_sq)),
            ("sponge_width", offset_of!(SimParams, sponge_width)),
            ("sponge_max", offset_of!(SimParams, sponge_max)),
            (
                "solid_density_min",
                offset_of!(SimParams, solid_density_min),
            ),
            ("emitter_count", offset_of!(SimParams, emitter_count)),
            ("frame", offset_of!(SimParams, frame)),
            ("substep", offset_of!(SimParams, substep)),
            ("_pad0", offset_of!(SimParams, _pad)),
        ],
    );
    assert_struct(
        &m,
        "GpuMaterial",
        size_of::<GpuMaterial>(),
        &[
            ("absorption", offset_of!(GpuMaterial, absorption)),
            ("wall_loss", offset_of!(GpuMaterial, wall_loss)),
            ("reflection", offset_of!(GpuMaterial, reflection)),
            ("ambient_noise", offset_of!(GpuMaterial, ambient_noise)),
            ("phosphor_hold", offset_of!(GpuMaterial, phosphor_hold)),
            ("_pad0", offset_of!(GpuMaterial, _pad)),
        ],
    );
    assert_struct(
        &m,
        "GpuPalette",
        size_of::<GpuPalette>(),
        &[("materials", offset_of!(GpuPalette, materials))],
    );
    assert_eq!(
        size_of::<GpuPalette>(),
        PALETTE_SLOTS * size_of::<GpuMaterial>()
    );
    assert_struct(
        &m,
        "GpuEmitter",
        size_of::<GpuEmitter>(),
        &[
            ("pos", offset_of!(GpuEmitter, pos)),
            ("amplitude", offset_of!(GpuEmitter, amplitude)),
            ("radius", offset_of!(GpuEmitter, radius)),
        ],
    );
    assert_struct(
        &m,
        "ClearRect",
        size_of::<ClearRect>(),
        &clear_rect_members(),
    );

    // Storage element strides.
    assert_eq!(array_stride(&m, "state_in") as usize, 2 * size_of::<f32>());
    assert_eq!(array_stride(&m, "state_out") as usize, 2 * size_of::<f32>());
    assert_eq!(array_stride(&m, "material") as usize, size_of::<u32>());
    assert_eq!(array_stride(&m, "envelope") as usize, size_of::<f32>());
    assert_eq!(
        array_stride(&m, "emitters") as usize,
        size_of::<GpuEmitter>()
    );
}

#[test]
fn phosphor_structs_match_rust_twins() {
    let (m, _) = load(PHOSPHOR);
    assert_struct(
        &m,
        "PhosphorSlot",
        size_of::<PhosphorSlot>(),
        &[
            ("reflection", offset_of!(PhosphorSlot, reflection)),
            ("lifetime", offset_of!(PhosphorSlot, lifetime)),
            ("inv_lifetime", offset_of!(PhosphorSlot, inv_lifetime)),
            ("body", offset_of!(PhosphorSlot, body)),
        ],
    );
    assert_struct(
        &m,
        "PhosphorPing",
        size_of::<PhosphorPing>(),
        &[
            ("cell", offset_of!(PhosphorPing, cell)),
            ("reach_sq", offset_of!(PhosphorPing, reach_sq)),
            ("id", offset_of!(PhosphorPing, id)),
        ],
    );
    assert_struct(
        &m,
        "PhosphorParams",
        size_of::<PhosphorParams>(),
        &[
            ("slots", offset_of!(PhosphorParams, slots)),
            ("pings", offset_of!(PhosphorParams, pings)),
            ("listener_pos", offset_of!(PhosphorParams, listener_pos)),
            ("window_origin", offset_of!(PhosphorParams, window_origin)),
            ("grid_size", offset_of!(PhosphorParams, grid_size)),
            (
                "solid_density_min",
                offset_of!(PhosphorParams, solid_density_min),
            ),
            ("water_gain", offset_of!(PhosphorParams, water_gain)),
            ("edge_gain", offset_of!(PhosphorParams, edge_gain)),
            (
                "amber_intensity",
                offset_of!(PhosphorParams, amber_intensity),
            ),
            ("dt", offset_of!(PhosphorParams, dt)),
            (
                "sound_speed_mps",
                offset_of!(PhosphorParams, sound_speed_mps),
            ),
            (
                "echo_delayed_reveal",
                offset_of!(PhosphorParams, echo_delayed_reveal),
            ),
            ("ping_count", offset_of!(PhosphorParams, ping_count)),
            ("lock_fraction", offset_of!(PhosphorParams, lock_fraction)),
            ("lock_after_m", offset_of!(PhosphorParams, lock_after_m)),
            ("lock_min_peak", offset_of!(PhosphorParams, lock_min_peak)),
            ("frame_travel_m", offset_of!(PhosphorParams, frame_travel_m)),
            ("ghost_size", offset_of!(PhosphorParams, ghost_size)),
            ("ghost_origin", offset_of!(PhosphorParams, ghost_origin)),
            (
                "ghost_threshold",
                offset_of!(PhosphorParams, ghost_threshold),
            ),
            ("amber_step", offset_of!(PhosphorParams, amber_step)),
            ("dash_above", offset_of!(PhosphorParams, dash_above)),
            ("dash_below", offset_of!(PhosphorParams, dash_below)),
            ("body_echo", offset_of!(PhosphorParams, body_echo)),
            ("body_trail", offset_of!(PhosphorParams, body_trail)),
        ],
    );
    assert_struct(
        &m,
        "PhosphorTexel",
        size_of::<PhosphorTexel>(),
        &[
            ("green", offset_of!(PhosphorTexel, green)),
            ("amber", offset_of!(PhosphorTexel, amber)),
            ("peak", offset_of!(PhosphorTexel, peak)),
            ("age", offset_of!(PhosphorTexel, age)),
            ("arm_peak", offset_of!(PhosphorTexel, arm_peak)),
            ("ping", offset_of!(PhosphorTexel, ping)),
            ("quiet_m", offset_of!(PhosphorTexel, quiet_m)),
            ("locked", offset_of!(PhosphorTexel, locked)),
            ("body", offset_of!(PhosphorTexel, body)),
        ],
    );
    assert_struct(
        &m,
        "ClearRect",
        size_of::<ClearRect>(),
        &clear_rect_members(),
    );

    // The state is one PhosphorTexel (9 words) per cell.
    assert_eq!(
        array_stride(&m, "state") as usize,
        size_of::<PhosphorTexel>()
    );
    assert_eq!(size_of::<PhosphorTexel>(), 9 * size_of::<f32>());
    assert_eq!(array_stride(&m, "envelope") as usize, size_of::<f32>());
    assert_eq!(array_stride(&m, "material") as usize, size_of::<u32>());
    // One packed ghost cell (`ghost::pack_ghost`) per u32.
    assert_eq!(array_stride(&m, "ghost") as usize, size_of::<u32>());
}

#[test]
fn fdtd_bindings_and_entry_points() {
    let (m, info) = load(FDTD);
    assert_entry_points(&m, &["wave_step", "clear_rect", "zero_solid"]);
    let want: BTreeMap<(u32, u32), (String, Space)> = [
        ((0, 0), ("params", Space::Uniform)),
        ((0, 1), ("palette", Space::Uniform)),
        ((0, 2), ("state_in", Space::StorageRead)),
        ((0, 3), ("state_out", Space::StorageReadWrite)),
        ((0, 4), ("material", Space::StorageRead)),
        ((0, 5), ("envelope", Space::StorageReadWrite)),
        ((0, 6), ("emitters", Space::StorageRead)),
        ((1, 0), ("clear", Space::Uniform)),
    ]
    .into_iter()
    .map(|(k, (n, s))| (k, (n.to_owned(), s)))
    .collect();
    assert_eq!(bindings(&m), want);
    assert_eq!(
        used_globals(&m, &info, "wave_step"),
        [
            "emitters",
            "envelope",
            "material",
            "palette",
            "params",
            "state_in",
            "state_out"
        ]
    );
    assert_eq!(
        used_globals(&m, &info, "clear_rect"),
        ["clear", "envelope", "state_out"]
    );
    assert_eq!(
        used_globals(&m, &info, "zero_solid"),
        ["envelope", "material", "params", "state_out"]
    );
}

#[test]
fn phosphor_bindings_and_entry_points() {
    let (m, info) = load(PHOSPHOR);
    assert_entry_points(&m, &["phosphor_update", "clear_rect"]);
    let want: BTreeMap<(u32, u32), (String, Space)> = [
        ((0, 0), ("params", Space::Uniform)),
        ((0, 1), ("envelope", Space::StorageRead)),
        ((0, 2), ("material", Space::StorageRead)),
        ((0, 3), ("ghost", Space::StorageRead)),
        ((0, 4), ("state", Space::StorageReadWrite)),
        ((0, 5), ("display", Space::StorageTexture)),
        ((1, 0), ("clear", Space::Uniform)),
    ]
    .into_iter()
    .map(|(k, (n, s))| (k, (n.to_owned(), s)))
    .collect();
    assert_eq!(bindings(&m), want);
    // The display texture is a write-only rgba16float storage texture.
    let display = m
        .global_variables
        .iter()
        .find(|(_, g)| g.name.as_deref() == Some("display"))
        .expect("display")
        .1;
    match m.types[display.ty].inner {
        TypeInner::Image {
            dim: naga::ImageDimension::D2,
            arrayed: false,
            class: naga::ImageClass::Storage { format, access },
        } => {
            assert_eq!(format, naga::StorageFormat::Rgba16Float);
            assert_eq!(access, StorageAccess::STORE);
        }
        ref other => panic!("display is not a 2D storage texture: {other:?}"),
    }
    assert_eq!(
        used_globals(&m, &info, "phosphor_update"),
        [
            "display", "envelope", "ghost", "material", "params", "state"
        ]
    );
    assert_eq!(
        used_globals(&m, &info, "clear_rect"),
        ["clear", "display", "state"]
    );
    // The state is read and written in place.
    let index = m
        .entry_points
        .iter()
        .position(|e| e.name == "phosphor_update")
        .expect("phosphor_update");
    let (state, _) = m
        .global_variables
        .iter()
        .find(|(_, g)| g.name.as_deref() == Some("state"))
        .expect("state");
    assert!(info.get_entry_point(index)[state].contains(GlobalUse::READ | GlobalUse::WRITE));
}

/// The toroidal helpers are one block, copied verbatim into both shaders.
#[test]
fn shared_toroidal_block_is_identical() {
    fn block(src: &str) -> &str {
        let begin = src
            .find("// ---- BEGIN SHARED toroidal")
            .expect("BEGIN SHARED toroidal marker");
        let end = src
            .find("// ---- END SHARED toroidal")
            .expect("END SHARED toroidal marker");
        assert!(begin < end);
        &src[begin..end]
    }
    let fdtd = source(FDTD);
    let phosphor = source(PHOSPHOR);
    assert_eq!(block(&fdtd), block(&phosphor));
}

#[test]
fn shader_constants_match_rust() {
    for name in [FDTD, PHOSPHOR] {
        let (m, _) = load(name);
        assert_eq!(
            f32_constant(&m, "CELL_SIZE_M"),
            pinger_core::units::CELL_SIZE_M,
            "{name}"
        );
    }
    // The 9-point Laplacian's divisor (P1-15): same f32 bits on both sides.
    let (m, _) = load(FDTD);
    assert_eq!(
        f32_constant(&m, "ONE_SIXTH").to_bits(),
        pinger_acoustics::fdtd::ONE_SIXTH.to_bits()
    );
    // The palette arrays have PALETTE_SLOTS entries (`material & 7u` relies on it).
    assert_eq!(PALETTE_SLOTS, 8);
    let (m, _) = load(FDTD);
    let (size, _) = struct_layout(&m, "GpuPalette");
    assert_eq!(size as usize, PALETTE_SLOTS * size_of::<GpuMaterial>());
    let (m, _) = load(PHOSPHOR);
    let (_, offsets) = struct_layout(&m, "PhosphorParams");
    assert_eq!(
        offsets["pings"] as usize,
        PALETTE_SLOTS * size_of::<PhosphorSlot>()
    );
    // The ping array has PHOSPHOR_PINGS entries, and the kernel loops over as many.
    assert_eq!(
        (offsets["listener_pos"] - offsets["pings"]) as usize,
        PHOSPHOR_PINGS * size_of::<PhosphorPing>()
    );
    assert_eq!(u32_constant(&m, "PHOSPHOR_PINGS") as usize, PHOSPHOR_PINGS);
    assert_eq!(
        f32_constant(&m, "MIN_RETURN").to_bits(),
        MIN_RETURN.to_bits()
    );
    // Ghost layer bits (P2-10).
    assert_eq!(
        u32_constant(&m, "GHOST_ABOVE") as usize,
        pinger_acoustics::ghost::GHOST_ABOVE
    );
    assert_eq!(
        u32_constant(&m, "GHOST_BELOW") as usize,
        pinger_acoustics::ghost::GHOST_BELOW
    );
    // The shader halves world cells with `>> 1`: ghost cells are 2 x 2.
    assert_eq!(pinger_acoustics::ghost::GHOST_SCALE, 2);
}

/// The FDTD stencil (neighbour set, walls, Laplacian; the 9-point one since
/// P1-15) stays in one delimited block, outside the shared toroidal block.
#[test]
fn fdtd_stencil_is_one_block() {
    let src = source(FDTD);
    let begin = src
        .find("// ---- BEGIN STENCIL")
        .expect("BEGIN STENCIL marker");
    let end = src.find("// ---- END STENCIL").expect("END STENCIL marker");
    assert!(begin < end);
    let block = &src[begin..end];
    for f in [
        "fn stencil_walls(",
        "fn laplacian(",
        "fn diagonal_indices(",
        "fn diagonal_cuts(",
        "const ONE_SIXTH",
    ] {
        assert!(block.contains(f), "{f} must live in the STENCIL block");
        assert_eq!(src.matches(f).count(), 1, "{f} defined once");
    }
    // Outside the block nothing reads the neighbours' pressure.
    let outside = format!("{}{}", &src[..begin], &src[end..]);
    for gather in ["state_in[nb", "state_in[dg", "diagonal_indices("] {
        assert!(
            !outside.contains(gather),
            "neighbour gather outside STENCIL: {gather}"
        );
    }
}

const LISTENERS: &str = "sample_listeners.wgsl";

/// `sample_listeners.wgsl` (P3-02): the four structs match their Rust twins,
/// the bindings and the one 64-thread entry point are as documented.
#[test]
fn listener_structs_bindings_and_entry_point() {
    use pinger_acoustics::listener::{
        GpuListener, ListenerBank, ListenerSlot, ListenerStep, MAX_LISTENERS,
    };
    let (m, info) = load(LISTENERS);
    assert_struct(
        &m,
        "GpuListener",
        size_of::<GpuListener>(),
        &[
            ("cells", offset_of!(GpuListener, cells)),
            ("frac", offset_of!(GpuListener, frac)),
            ("id", offset_of!(GpuListener, id)),
            ("enabled", offset_of!(GpuListener, enabled)),
        ],
    );
    assert_struct(
        &m,
        "ListenerStep",
        size_of::<ListenerStep>(),
        &[
            ("first", offset_of!(ListenerStep, first)),
            ("count", offset_of!(ListenerStep, count)),
            ("substep_lo", offset_of!(ListenerStep, substep_lo)),
            ("substep_hi", offset_of!(ListenerStep, substep_hi)),
            ("tick_lo", offset_of!(ListenerStep, tick_lo)),
            ("tick_hi", offset_of!(ListenerStep, tick_hi)),
            ("_pad0", offset_of!(ListenerStep, _pad)),
        ],
    );
    assert_struct(
        &m,
        "ListenerSlot",
        size_of::<ListenerSlot>(),
        &[
            ("max_env", offset_of!(ListenerSlot, max_env)),
            ("id", offset_of!(ListenerSlot, id)),
            ("max_substep_lo", offset_of!(ListenerSlot, max_substep_lo)),
            ("max_substep_hi", offset_of!(ListenerSlot, max_substep_hi)),
            ("grad_at_max", offset_of!(ListenerSlot, grad_at_max)),
            ("samples", offset_of!(ListenerSlot, samples)),
            ("_pad0", offset_of!(ListenerSlot, _pad)),
        ],
    );
    assert_struct(
        &m,
        "ListenerBank",
        size_of::<ListenerBank>(),
        &[
            ("first_tick_lo", offset_of!(ListenerBank, first_tick_lo)),
            ("first_tick_hi", offset_of!(ListenerBank, first_tick_hi)),
            ("tick_lo", offset_of!(ListenerBank, tick_lo)),
            ("tick_hi", offset_of!(ListenerBank, tick_hi)),
            (
                "first_substep_lo",
                offset_of!(ListenerBank, first_substep_lo),
            ),
            (
                "first_substep_hi",
                offset_of!(ListenerBank, first_substep_hi),
            ),
            ("substeps", offset_of!(ListenerBank, substeps)),
            ("count", offset_of!(ListenerBank, count)),
            ("slots", offset_of!(ListenerBank, slots)),
        ],
    );
    assert_eq!(
        size_of::<ListenerBank>() - offset_of!(ListenerBank, slots),
        MAX_LISTENERS * size_of::<ListenerSlot>()
    );
    assert_eq!(array_stride(&m, "field") as usize, 2 * size_of::<f32>());
    assert_eq!(
        array_stride(&m, "listeners") as usize,
        size_of::<GpuListener>()
    );

    let want: BTreeMap<(u32, u32), (String, Space)> = [
        ((0, 0), ("params", Space::Uniform)),
        ((0, 1), ("field", Space::StorageRead)),
        ((0, 2), ("listeners", Space::StorageRead)),
        ((0, 3), ("bank", Space::StorageReadWrite)),
    ]
    .into_iter()
    .map(|(k, (n, s))| (k, (n.to_owned(), s)))
    .collect();
    assert_eq!(bindings(&m), want);
    let names: Vec<&str> = m.entry_points.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["sample_listeners"]);
    let ep = &m.entry_points[0];
    assert_eq!(ep.stage, naga::ShaderStage::Compute);
    // One workgroup covers every listener slot.
    assert_eq!(ep.workgroup_size, [MAX_LISTENERS as u32, 1, 1]);
    assert_eq!(
        used_globals(&m, &info, "sample_listeners"),
        ["bank", "field", "listeners", "params"]
    );
    assert_eq!(
        f32_constant(&m, "CELL_SIZE_M"),
        pinger_core::units::CELL_SIZE_M
    );
}
