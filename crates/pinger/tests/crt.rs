//! P1-07: the CRT composite. The uniform matches its WGSL twin (naga), the
//! material binds where the 2D pipeline expects it, `headless-cpu` builds
//! without any of it, and (`gpu_`, needs an adapter) a rendered frame keeps
//! the fathometer strip dark and lights the scope after a ping.

use std::mem::{offset_of, size_of};
use std::path::Path;

use bevy::prelude::*;
use naga::{AddressSpace, TypeInner};
use pinger::LaunchOptions;
use pinger::crt::{BearingParams, CrtCamera, CrtParams, CrtScreen, CrtTuning, PassiveParams};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, step_fixed};
use pinger::tuning::Tuned;

fn shader() -> naga::Module {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/shaders/crt_composite.wgsl");
    let src = std::fs::read_to_string(&path).expect("crt_composite.wgsl");
    naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)))
}

#[test]
fn crt_params_match_the_wgsl_struct() {
    let module = shader();
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("CrtParams"))
        .expect("struct CrtParams");
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("CrtParams is not a struct");
    };
    assert_eq!(
        *span as usize,
        size_of::<CrtParams>(),
        "struct size mismatch"
    );
    let rust: &[(&str, usize)] = &[
        ("green", offset_of!(CrtParams, green)),
        ("amber", offset_of!(CrtParams, amber)),
        ("contact", offset_of!(CrtParams, contact)),
        ("face", offset_of!(CrtParams, face)),
        ("origin_wrapped", offset_of!(CrtParams, origin_wrapped)),
        ("grid_size", offset_of!(CrtParams, grid_size)),
        ("frame", offset_of!(CrtParams, frame)),
        ("view_centre", offset_of!(CrtParams, view_centre)),
        ("view_cells", offset_of!(CrtParams, view_cells)),
        ("rotation", offset_of!(CrtParams, rotation)),
        ("resolution", offset_of!(CrtParams, resolution)),
        ("scope_fraction", offset_of!(CrtParams, scope_fraction)),
        ("ppi_radius", offset_of!(CrtParams, ppi_radius)),
        ("green_gain", offset_of!(CrtParams, green_gain)),
        ("amber_gain", offset_of!(CrtParams, amber_gain)),
        ("contact_gain", offset_of!(CrtParams, contact_gain)),
        ("curvature", offset_of!(CrtParams, curvature)),
        (
            "scanline_intensity",
            offset_of!(CrtParams, scanline_intensity),
        ),
        (
            "scanline_period_px",
            offset_of!(CrtParams, scanline_period_px),
        ),
        (
            "vignette_intensity",
            offset_of!(CrtParams, vignette_intensity),
        ),
        ("glow_intensity", offset_of!(CrtParams, glow_intensity)),
        ("glow_threshold", offset_of!(CrtParams, glow_threshold)),
        (
            "glow_radius_cells",
            offset_of!(CrtParams, glow_radius_cells),
        ),
        ("noise_intensity", offset_of!(CrtParams, noise_intensity)),
        (
            "flicker_intensity",
            offset_of!(CrtParams, flicker_intensity),
        ),
        (
            "graticule_intensity",
            offset_of!(CrtParams, graticule_intensity),
        ),
        (
            "ring_spacing_cells",
            offset_of!(CrtParams, ring_spacing_cells),
        ),
        ("seed", offset_of!(CrtParams, seed)),
        ("overlay_alpha", offset_of!(CrtParams, overlay_alpha)),
        ("sub_forward", offset_of!(CrtParams, sub_forward)),
        (
            "sub_half_length_cells",
            offset_of!(CrtParams, sub_half_length_cells),
        ),
        (
            "sub_half_beam_cells",
            offset_of!(CrtParams, sub_half_beam_cells),
        ),
        ("sub_intensity", offset_of!(CrtParams, sub_intensity)),
        ("tick_step_deg", offset_of!(CrtParams, tick_step_deg)),
        ("tick_major_deg", offset_of!(CrtParams, tick_major_deg)),
        ("tick_length", offset_of!(CrtParams, tick_length)),
        (
            "condensation_strength",
            offset_of!(CrtParams, condensation_strength),
        ),
        (
            "condensation_noise_scale",
            offset_of!(CrtParams, condensation_noise_scale),
        ),
        (
            "condensation_reach",
            offset_of!(CrtParams, condensation_reach),
        ),
        ("_pad_crt", offset_of!(CrtParams, _pad_crt)),
    ];
    assert_eq!(members.len(), rust.len(), "member count");
    for (m, (name, offset)) in members.iter().zip(rust) {
        assert_eq!(m.name.as_deref(), Some(*name), "member order");
        assert_eq!(m.offset as usize, *offset, "CrtParams.{name} offset");
    }
}

#[test]
fn passive_params_match_the_wgsl_struct() {
    let module = shader();
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("PassiveParams"))
        .expect("struct PassiveParams");
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("PassiveParams is not a struct");
    };
    assert_eq!(*span as usize, size_of::<PassiveParams>());
    let rust: &[(&str, usize)] = &[
        ("bearing", offset_of!(PassiveParams, bearing)),
        ("range_cells", offset_of!(PassiveParams, range_cells)),
        ("line", offset_of!(PassiveParams, line)),
        ("texel_cells", offset_of!(PassiveParams, texel_cells)),
        ("half", offset_of!(PassiveParams, half)),
        ("_pad0", offset_of!(PassiveParams, _pad0)),
        ("_pad1", offset_of!(PassiveParams, _pad1)),
        ("_pad2", offset_of!(PassiveParams, _pad2)),
    ];
    assert_eq!(members.len(), rust.len(), "member count");
    for (m, (name, offset)) in members.iter().zip(rust) {
        assert_eq!(m.name.as_deref(), Some(*name), "member order");
        assert_eq!(m.offset as usize, *offset, "PassiveParams.{name} offset");
    }
}

#[test]
fn bearing_params_match_the_wgsl_struct() {
    let module = shader();
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("BearingParams"))
        .expect("struct BearingParams");
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("BearingParams is not a struct");
    };
    assert_eq!(*span as usize, size_of::<BearingParams>());
    let rust: &[(&str, usize)] = &[
        ("sectors", offset_of!(BearingParams, sectors)),
        ("smears", offset_of!(BearingParams, smears)),
        ("sector_count", offset_of!(BearingParams, sector_count)),
        ("smear_count", offset_of!(BearingParams, smear_count)),
        ("ring_radius", offset_of!(BearingParams, ring_radius)),
        ("ring_width_px", offset_of!(BearingParams, ring_width_px)),
        ("arc_fill", offset_of!(BearingParams, arc_fill)),
        ("track", offset_of!(BearingParams, track)),
        ("_pad0", offset_of!(BearingParams, _pad0)),
        ("_pad1", offset_of!(BearingParams, _pad1)),
        ("layer_tint", offset_of!(BearingParams, layer_tint)),
    ];
    assert_eq!(members.len(), rust.len(), "member count");
    for (m, (name, offset)) in members.iter().zip(rust) {
        assert_eq!(m.name.as_deref(), Some(*name), "member order");
        assert_eq!(m.offset as usize, *offset, "BearingParams.{name} offset");
    }
    // The arrays are as long as the Rust ones.
    for (name, len) in [
        ("sectors", pinger::crt::bearing::RING_VEC4S),
        ("smears", pinger::perception::bearing::MAX_SMEAR_STREAKS),
    ] {
        let m = members
            .iter()
            .find(|m| m.name.as_deref() == Some(name))
            .expect("member");
        let TypeInner::Array { size, .. } = module.types[m.ty].inner else {
            panic!("{name} is not an array");
        };
        assert_eq!(
            size,
            naga::ArraySize::Constant(std::num::NonZeroU32::new(len as u32).expect("non-zero")),
            "{name}"
        );
    }
}

#[test]
fn crt_bindings_are_the_material_group() {
    let module = shader();
    let group = bevy::sprite_render::MATERIAL_2D_BIND_GROUP_INDEX as u32;
    let mut found = Vec::new();
    for (_, var) in module.global_variables.iter() {
        let b = var.binding.as_ref().expect("every global is bound");
        assert_eq!(b.group, group, "{:?} not in the material group", var.name);
        found.push((b.binding, var.name.clone().expect("named"), var.space));
    }
    found.sort_by_key(|f| f.0);
    assert_eq!(found.len(), 6);
    assert_eq!((found[0].0, found[0].1.as_str()), (0, "params"));
    assert_eq!(found[0].2, AddressSpace::Uniform);
    assert_eq!((found[1].0, found[1].1.as_str()), (1, "phosphor"));
    assert_eq!((found[2].0, found[2].1.as_str()), (2, "overlay"));
    // P2-18: the passive ambient sweep.
    assert_eq!((found[3].0, found[3].1.as_str()), (3, "passive"));
    assert_eq!(found[3].2, AddressSpace::Uniform);
    assert_eq!((found[4].0, found[4].1.as_str()), (4, "passive_dots"));
    // P5-06: the bearing ring and sweep smear.
    assert_eq!((found[5].0, found[5].1.as_str()), (5, "bearings"));
    assert_eq!(found[5].2, AddressSpace::Uniform);
    let ep: Vec<_> = module
        .entry_points
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(ep, ["fragment"]);
}

#[test]
fn headless_cpu_runs_without_the_crt() {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    });
    step_fixed(&mut app, 60);
    let world = app.world_mut();
    // The tunable is loaded in every mode (it is recorded in replays) ...
    assert_eq!(world.resource::<Tuned<CrtTuning>>().0, CrtTuning::default());
    // ... but nothing draws.
    assert_eq!(world.query::<&CrtCamera>().iter(world).count(), 0);
    assert_eq!(world.query::<&CrtScreen>().iter(world).count(), 0);
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh)
// ---------------------------------------------------------------------------

#[derive(Default, Clone)]
struct Sink(std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>);

/// Read the offscreen target back (`Rgba8UnormSrgb`), stepping until it arrives.
fn read_target(app: &mut App, image: Handle<Image>, size: UVec2) -> Vec<[u8; 4]> {
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    let sink = Sink::default();
    let slot = sink.0.clone();
    let reader = app
        .world_mut()
        .spawn(Readback::texture(image))
        .observe(move |event: On<ReadbackComplete>| {
            *slot.lock().expect("lock") = Some(event.data.clone());
        })
        .id();
    for _ in 0..20 {
        step_fixed(app, 1);
        if let Some(bytes) = sink.0.lock().expect("lock").take() {
            app.world_mut().despawn(reader);
            let row = bytes.len() / size.y as usize;
            return (0..size.y as usize)
                .flat_map(|y| {
                    bytes[y * row..y * row + size.x as usize * 4]
                        .as_chunks::<4>()
                        .0
                        .to_vec()
                })
                .collect();
        }
    }
    panic!("offscreen readback never completed");
}

/// A `headless-gpu` frame: the right 12 % is black, the scope shows a
/// phosphor-green PPI that lights up after a ping.
#[test]
#[ignore = "needs a GPU"]
fn gpu_crt_scope_lights_after_a_ping() {
    use pinger::command::PendingCommands;
    use pinger::runtime::{OffscreenTarget, WINDOW_SIZE};
    use pinger::wave::WaveFocus;
    use pinger_acoustics::fixtures::TestCavern;
    use pinger_agent_protocol::{PilotAction, PingKind};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            screen_size: Some(WINDOW_SIZE),
            ..Default::default()
        })
    }));
    let mut app = match built {
        Ok(app)
            if app
                .world()
                .contains_resource::<bevy::render::renderer::RenderDevice>() =>
        {
            app
        }
        _ => {
            eprintln!("gpu_crt_scope_lights_after_a_ping: no GPU adapter; skipped");
            return;
        }
    };
    let target = app.world().resource::<OffscreenTarget>().image.clone();
    // Noise and flicker off so "lit" means phosphor; the layout is unchanged.
    let clean = CrtTuning {
        noise_intensity: 0.0,
        flicker_intensity: 0.0,
        graticule_intensity: 0.0,
        ..CrtTuning::default()
    };
    app.world_mut().insert_resource(Tuned(clean));
    app.world_mut()
        .spawn(WaveFocus::at(TestCavern::START.center()));
    step_fixed(&mut app, 5);
    // P6-01: the title draws an opaque menu card over the scope; hide it so
    // only the CRT composite is measured.
    let cards: Vec<Entity> = app
        .world_mut()
        .query_filtered::<Entity, With<pinger::hud::MenuCard>>()
        .iter(app.world())
        .collect();
    assert!(!cards.is_empty(), "the title has a menu card");
    for card in cards {
        app.world_mut().entity_mut(card).insert(Visibility::Hidden);
    }
    let size = WINDOW_SIZE;
    let before = read_target(&mut app, target.clone(), size);

    // The long omni survey wavelet as the Tick (the Pulse until Q258):
    // scenario setup only, to light the whole scope.
    app.world_mut()
        .resource_mut::<pinger::tuning::Tuned<pinger_acoustics::waveform::PingTuning>>()
        .0
        .tick = pinger_acoustics::waveform::PingSpec::SURVEY;
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind: PingKind::Tick,
            aim_deg: None,
        });
    step_fixed(&mut app, 40);
    let after = read_target(&mut app, target, size);
    assert_eq!(after.len(), (size.x * size.y) as usize);
    // The default view publishes its layout for picking (physical pixels).
    let layout = *app.world().resource::<pinger::crt::CrtLayout>();
    assert_eq!(layout.viewport, size.as_vec2());
    assert_eq!(
        layout.scope_rect().max.x,
        size.x as f32 * clean.scope_fraction
    );

    let strip = (size.x as f32 * clean.scope_fraction).ceil() as u32 + 1;
    let lit = |img: &[[u8; 4]]| {
        let mut scope = 0usize;
        let mut strip_max = 0u8;
        for y in 0..size.y {
            for x in 0..size.x {
                let [r, g, b, _] = img[(y * size.x + x) as usize];
                if x >= strip {
                    strip_max = strip_max.max(r).max(g).max(b);
                } else if g > 60 && u16::from(g) > 2 * u16::from(r) {
                    // Lit trace: cyan-teal (Q270), green well above red.
                    scope += 1;
                }
            }
        }
        (scope, strip_max)
    };
    let (lit_before, strip_before) = lit(&before);
    let (lit_after, strip_after) = lit(&after);
    eprintln!("lit scope pixels: {lit_before} before the ping, {lit_after} after");
    assert_eq!(strip_before, 0, "fathometer strip must be dark");
    assert_eq!(strip_after, 0, "fathometer strip must be dark");
    assert!(
        lit_after > lit_before + 5_000,
        "a ping should light the scope: {lit_before} -> {lit_after}"
    );
}
