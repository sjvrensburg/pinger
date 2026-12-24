use super::*;
use crate::fdtd::FdtdParams;
use crate::fixtures::{self, TestCavern};
use crate::gpu::GpuEmitter;
use crate::waveform::{PingKind, PingSchedule, PingSpec, PingTuning};
use approx::assert_relative_eq;
use pinger_core::MaterialId;
use std::mem::{offset_of, size_of};

fn tuning() -> PhosphorTuning {
    PhosphorTuning::default()
}

fn delayed() -> PhosphorTuning {
    PhosphorTuning {
        echo_delayed_reveal: true,
        ..Default::default()
    }
}

/// A ping (id `id`) whose front has passed every cell of any test window.
fn everywhere(id: u32) -> PingFront {
    PingFront {
        id,
        origin: Vec2::ZERO,
        front_m: 1.0e6,
    }
}

/// Parameters for a frame of `dt` seconds over 2 substeps at the default
/// palette, with `pings` (newest first).
fn params_with(
    grid: &PhosphorGrid,
    tuning: &PhosphorTuning,
    timing: &WaveTiming,
    dt: f32,
    listener: Vec2,
    pings: &[PingFront],
) -> PhosphorParams {
    PhosphorParams::build(
        tuning,
        &MaterialPalette::default(),
        timing,
        &PhosphorFrame {
            dt,
            substeps: 2,
            listener_pos: listener,
            window_origin: grid.origin(),
            grid_size: grid.n(),
            pings,
            ghost: None,
        },
    )
}

/// [`params_with`] armed by ping 1 everywhere.
fn params_for(
    grid: &PhosphorGrid,
    tuning: &PhosphorTuning,
    timing: &WaveTiming,
    dt: f32,
    listener: Vec2,
) -> PhosphorParams {
    params_with(grid, tuning, timing, dt, listener, &[everywhere(1)])
}

/// The window's cells from `world`, in toroidal storage order.
fn materials(grid: &PhosphorGrid, world: &impl Fn(CellCoord) -> Cell) -> Vec<Cell> {
    let n = grid.n() as i32;
    let o = grid.origin().0;
    let mut out = vec![Cell::WATER; (n * n) as usize];
    for ly in 0..n {
        for lx in 0..n {
            let at = CellCoord::new(o.x + lx, o.y + ly);
            out[at.toroidal_index(grid.n())] = world(at);
        }
    }
    out
}

/// Run one frame with the same envelope value `env` on every cell.
fn frame(grid: &mut PhosphorGrid, mat: &[Cell], env: f32, params: &PhosphorParams) {
    let envelope = vec![env; mat.len()];
    grid.update(
        PhosphorInput {
            envelope: &envelope,
            material: mat,
            ghost: None,
        },
        params,
    );
}

fn block(cells: &[(i32, i32, MaterialId)]) -> impl Fn(CellCoord) -> Cell + '_ {
    move |c| {
        cells
            .iter()
            .find(|(x, y, _)| c.0.x == *x && c.0.y == *y)
            .map_or(Cell::WATER, |(_, _, m)| Cell::solid(*m))
    }
}

fn texel(g: &PhosphorGrid, x: i32, y: i32) -> PhosphorTexel {
    g.texel_at(CellCoord::new(x, y)).expect("inside the window")
}

// ---------------------------------------------------------------------------
// Layouts and tunables
// ---------------------------------------------------------------------------

#[test]
fn phosphor_layouts_match_wgsl() {
    assert_eq!(size_of::<PhosphorSlot>(), 16);
    assert_eq!(offset_of!(PhosphorSlot, reflection), 0);
    assert_eq!(offset_of!(PhosphorSlot, lifetime), 4);
    assert_eq!(offset_of!(PhosphorSlot, inv_lifetime), 8);
    assert_eq!(offset_of!(PhosphorSlot, body), 12);

    assert_eq!(size_of::<PhosphorPing>(), 16);
    assert_eq!(offset_of!(PhosphorPing, cell), 0);
    assert_eq!(offset_of!(PhosphorPing, reach_sq), 8);
    assert_eq!(offset_of!(PhosphorPing, id), 12);

    assert_eq!(size_of::<PhosphorParams>(), 368);
    assert_eq!(size_of::<PhosphorParams>() % 16, 0);
    assert_eq!(offset_of!(PhosphorParams, slots), 0);
    assert_eq!(offset_of!(PhosphorParams, pings), 128);
    assert_eq!(offset_of!(PhosphorParams, listener_pos), 256);
    assert_eq!(offset_of!(PhosphorParams, window_origin), 264);
    assert_eq!(offset_of!(PhosphorParams, grid_size), 272);
    assert_eq!(offset_of!(PhosphorParams, solid_density_min), 276);
    assert_eq!(offset_of!(PhosphorParams, water_gain), 280);
    assert_eq!(offset_of!(PhosphorParams, edge_gain), 284);
    assert_eq!(offset_of!(PhosphorParams, amber_intensity), 288);
    assert_eq!(offset_of!(PhosphorParams, dt), 292);
    assert_eq!(offset_of!(PhosphorParams, sound_speed_mps), 296);
    assert_eq!(offset_of!(PhosphorParams, echo_delayed_reveal), 300);
    assert_eq!(offset_of!(PhosphorParams, ping_count), 304);
    assert_eq!(offset_of!(PhosphorParams, lock_fraction), 308);
    assert_eq!(offset_of!(PhosphorParams, lock_after_m), 312);
    assert_eq!(offset_of!(PhosphorParams, lock_min_peak), 316);
    assert_eq!(offset_of!(PhosphorParams, frame_travel_m), 320);
    assert_eq!(offset_of!(PhosphorParams, ghost_size), 324);
    assert_eq!(offset_of!(PhosphorParams, ghost_origin), 328);
    assert_eq!(offset_of!(PhosphorParams, ghost_threshold), 336);
    assert_eq!(offset_of!(PhosphorParams, amber_step), 340);
    assert_eq!(offset_of!(PhosphorParams, dash_above), 344);
    assert_eq!(offset_of!(PhosphorParams, dash_below), 352);
    assert_eq!(offset_of!(PhosphorParams, body_echo), 360);
    assert_eq!(offset_of!(PhosphorParams, body_trail), 364);

    assert_eq!(size_of::<PhosphorTexel>(), 36);
    assert_eq!(offset_of!(PhosphorTexel, green), 0);
    assert_eq!(offset_of!(PhosphorTexel, amber), 4);
    assert_eq!(offset_of!(PhosphorTexel, peak), 8);
    assert_eq!(offset_of!(PhosphorTexel, age), 12);
    assert_eq!(offset_of!(PhosphorTexel, arm_peak), 16);
    assert_eq!(offset_of!(PhosphorTexel, ping), 20);
    assert_eq!(offset_of!(PhosphorTexel, quiet_m), 24);
    assert_eq!(offset_of!(PhosphorTexel, locked), 28);
    assert_eq!(offset_of!(PhosphorTexel, body), 32);
}

#[test]
fn tuning_defaults_validate_and_round_trip() {
    let t = PhosphorTuning::default();
    assert_eq!(t.validate(), Ok(()));
    let text = ron::to_string(&t).expect("serialise");
    let back: PhosphorTuning = ron::from_str(&text).expect("parse");
    assert_eq!(back, t);
    // Missing fields take defaults.
    let partial: PhosphorTuning = ron::from_str("(echo_delayed_reveal: true)").expect("parse");
    assert_eq!(partial, delayed());
}

#[test]
fn tuning_rejects_bad_values() {
    let bad = [
        PhosphorTuning {
            water_gain: -0.1,
            ..tuning()
        },
        PhosphorTuning {
            edge_gain: f32::NAN,
            ..tuning()
        },
        PhosphorTuning {
            ghost: GhostTuning {
                threshold: 0.0,
                ..Default::default()
            },
            ..tuning()
        },
        PhosphorTuning {
            glow_lifetime_s: -1.0,
            ..tuning()
        },
        PhosphorTuning {
            arm_lead_m: f32::NAN,
            ..tuning()
        },
        PhosphorTuning {
            lock_fraction: 1.5,
            ..tuning()
        },
        PhosphorTuning {
            lock_after_m: -2.0,
            ..tuning()
        },
        PhosphorTuning {
            lock_min_peak: f32::INFINITY,
            ..tuning()
        },
        PhosphorTuning {
            ghost: GhostTuning {
                amber_lifetime_s: -1.0,
                ..Default::default()
            },
            ..tuning()
        },
    ];
    for t in bad {
        assert!(t.validate().is_err(), "{t:?}");
    }
    let edge_cases = PhosphorTuning {
        glow_lifetime_s: 0.0,
        lock_fraction: 1.0,
        arm_lead_m: 0.0,
        ..tuning()
    };
    assert_eq!(edge_cases.validate(), Ok(()));
}

#[test]
fn build_fills_slots_and_pings() {
    let pal = MaterialPalette::default();
    let t = tuning();
    let timing = WaveTiming::default();
    let fronts: Vec<PingFront> = (0..10)
        .map(|k| PingFront {
            id: 10 - k,
            origin: Vec2::new(k as f32 * 3.5, -2.25),
            front_m: 20.0 - 4.0 * k as f32,
        })
        .collect();
    let p = PhosphorParams::build(
        &t,
        &pal,
        &timing,
        &PhosphorFrame {
            dt: 0.25,
            substeps: 3,
            listener_pos: Vec2::new(1.0, 2.0),
            window_origin: CellCoord::new(-5, 7),
            grid_size: 32,
            pings: &fronts,
            ghost: None,
        },
    );
    for id in MaterialId::ALL {
        let s = p.slots[id as usize];
        let m = pal.get(id);
        assert_eq!(s.reflection, m.reflection);
        assert_eq!(s.lifetime, t.glow_lifetime_s * m.phosphor_hold);
        // A hold of 0 never glows: no inverse.
        let inv = if s.lifetime > 0.0 {
            1.0 / s.lifetime
        } else {
            0.0
        };
        assert_eq!(s.inv_lifetime, inv);
        assert_eq!(s.body, u32::from(id.is_body()));
    }
    for slot in MaterialId::COUNT..PALETTE_SLOTS {
        assert_eq!(p.slots[slot], PhosphorSlot::default());
    }
    // The newest PHOSPHOR_PINGS fronts, in the order given.
    assert_eq!(p.ping_count, PHOSPHOR_PINGS as u32);
    for (k, ping) in p.pings.iter().enumerate() {
        assert_eq!(*ping, PhosphorPing::new(&fronts[k], t.arm_lead_m));
        assert_eq!(ping.id, 10 - k as u32);
    }
    assert_eq!(p.window_origin, IVec2::new(-5, 7));
    assert_eq!(p.grid_size, 32);
    assert_eq!(p.solid_density_min, 128);
    assert_eq!(p.sound_speed_mps, timing.sound_speed_mps);
    assert_eq!(p.echo_delayed_reveal, 0);
    assert_eq!(p.edge_gain, t.edge_gain);
    assert_eq!(p.frame_travel_m, 3.0 * timing.courant * CELL_SIZE_M);
    assert_eq!(
        (p.lock_fraction, p.lock_after_m, p.lock_min_peak),
        (t.lock_fraction, t.lock_after_m, t.lock_min_peak)
    );
    assert_eq!(
        (p.amber_intensity, p.ghost_threshold, p.amber_step),
        (
            t.ghost.amber_intensity,
            t.ghost.threshold,
            t.ghost.amber_step(0.25)
        )
    );
    assert_eq!(
        (p.dash_above, p.dash_below),
        (t.ghost.dash_above.gpu(), t.ghost.dash_below.gpu())
    );
    // No ghost window: no contours.
    assert_eq!((p.ghost_size, p.ghost_origin), (0, IVec2::ZERO));
    assert_eq!(bytemuck::bytes_of(&p).len(), 368);
    // No lifetime: every slot is dark at once.
    let none = PhosphorParams::build(
        &PhosphorTuning {
            glow_lifetime_s: 0.0,
            ..t
        },
        &pal,
        &timing,
        &PhosphorFrame {
            dt: 0.25,
            substeps: 0,
            listener_pos: Vec2::ZERO,
            window_origin: CellCoord::new(0, 0),
            grid_size: 32,
            pings: &[],
            ghost: None,
        },
    );
    assert!(
        none.slots
            .iter()
            .all(|s| s.lifetime == 0.0 && s.inv_lifetime == 0.0)
    );
    assert_eq!((none.ping_count, none.frame_travel_m), (0, 0.0));
}

#[test]
fn ping_reach_is_integer_and_speed_independent() {
    let front = |front_m| PingFront {
        id: 3,
        origin: Vec2::new(-0.5, 10.9),
        front_m,
    };
    let p = PhosphorPing::new(&front(10.0), 8.0);
    assert_eq!(p.cell, IVec2::new(-1, 10));
    assert_eq!(p.reach_sq, 324);
    assert_eq!(p.id, 3);
    assert_eq!(PhosphorPing::new(&front(10.5), 0.0).reach_sq, 110);
    assert_eq!(PhosphorPing::new(&front(-9.0), 8.0).reach_sq, -1);
    assert_eq!(PhosphorPing::new(&front(1e9), 8.0).reach_sq, i32::MAX);

    // The front depends on substeps and the Courant number, not the speed.
    let ping = PingSchedule::new(
        &PingTuning::default().with_omni(PingSpec::SURVEY),
        PingKind::Tick,
        Vec2::new(5.0, 5.0),
        Vec2::X,
        100,
    );
    let at = |speed: f32| {
        let timing = WaveTiming {
            sound_speed_mps: speed,
            ..Default::default()
        };
        PingFront::at(7, ping.origin(), ping.centre_substep(&timing), 400, &timing)
    };
    assert_eq!(at(60.0), at(120.0));
    let timing = WaveTiming::default();
    let centre = ping.centre_substep(&timing);
    assert!(centre > 100.0 && centre < 160.0, "{centre}");
    assert_relative_eq!(
        at(60.0).front_m,
        ((400.0 - centre) * f64::from(timing.courant)) as f32
    );
}

#[test]
fn arming_picks_the_newest_ping_that_reached_the_cell() {
    let g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    let fronts = [
        PingFront {
            id: 9,
            origin: Vec2::new(0.5, 0.5),
            front_m: -6.0,
        },
        PingFront {
            id: 8,
            origin: Vec2::new(0.5, 0.5),
            front_m: 20.0,
        },
    ];
    let p = params_with(
        &g,
        &tuning(),
        &WaveTiming::default(),
        0.1,
        Vec2::ZERO,
        &fronts,
    );
    // Ping 9 reaches 2 m (lead 8 m), ping 8 everything within 28 m.
    assert_eq!(arming_ping(&p, CellCoord::new(0, 2)), Some(9));
    assert_eq!(arming_ping(&p, CellCoord::new(1, 2)), Some(8));
    assert_eq!(arming_ping(&p, CellCoord::new(20, 20)), None);
    assert_eq!(arming_ping(&p, CellCoord::new(i32::MIN, i32::MAX)), None);
}

// ---------------------------------------------------------------------------
// Fixed lifetime
// ---------------------------------------------------------------------------

/// Strike one cell per entry of `envs` in the same frame (cells `(2 + 2k, 2)`
/// of a 16² water window), then run dark frames at `fps`. Returns per cell the
/// green right after the strike and the seconds until it was first dark.
fn strike_then_dark(fps: f32, envs: &[f32]) -> Vec<(f32, f32)> {
    let mut g = PhosphorGrid::new(16, CellCoord::new(0, 0));
    let mat = vec![Cell::WATER; 256];
    let dt = 1.0 / fps;
    let p = params_for(&g, &tuning(), &WaveTiming::default(), dt, Vec2::ZERO);
    let mut env = vec![0.0; 256];
    let cells: Vec<CellCoord> = (0..envs.len())
        .map(|k| CellCoord::new(2 + 2 * k as i32, 2))
        .collect();
    for (c, e) in cells.iter().zip(envs) {
        env[c.toroidal_index(16)] = *e;
    }
    let input = |env| PhosphorInput {
        envelope: env,
        material: &mat,
        ghost: None,
    };
    g.update(input(&env), &p);
    let first: Vec<f32> = cells.iter().map(|c| g.green_at(*c)).collect();
    let zero = vec![0.0; 256];
    let mut dark = vec![None; cells.len()];
    for f in 1..=(10.0 * fps) as u32 {
        g.update(input(&zero), &p);
        for (k, c) in cells.iter().enumerate() {
            let v = g.green_at(*c);
            if dark[k].is_none() && v == 0.0 {
                dark[k] = Some(f as f32 * dt);
            }
            if dark[k].is_some() {
                assert_eq!(v, 0.0, "a dark glow stays dark");
            } else {
                // Linear fade from the strike.
                let want = first[k] * (1.0 - f as f32 * dt / tuning().glow_lifetime_s);
                assert_relative_eq!(v, want, max_relative = 1e-4, epsilon = 1e-5 * first[k]);
            }
        }
    }
    first
        .into_iter()
        .zip(dark)
        .map(|(f, d)| (f, d.expect("every glow goes dark")))
        .collect()
}

#[test]
fn glow_goes_dark_exactly_after_its_lifetime_at_any_frame_rate() {
    let life = tuning().glow_lifetime_s;
    for fps in [30.0f32, 60.0, 144.0] {
        let dt = 1.0 / fps;
        let out = strike_then_dark(fps, &[1.0]);
        let (first, dark) = out[0];
        assert_eq!(first, 0.35, "water gain, shown in full on the strike frame");
        // Dark on the first frame at or after the lifetime.
        assert!(
            dark >= life - 1e-4 && dark < life + dt + 1e-4,
            "{fps} fps: dark after {dark} s"
        );
    }
}

#[test]
fn two_strikes_of_different_brightness_go_dark_on_the_same_frame() {
    for fps in [30.0f32, 60.0, 144.0] {
        let out = strike_then_dark(fps, &[2.0, 0.5, 0.06]);
        assert!(out[0].0 > out[1].0 && out[1].0 > out[2].0, "{out:?}");
        assert_eq!(out[0].1, out[1].1, "{fps} fps: {out:?}");
        assert_eq!(out[1].1, out[2].1, "{fps} fps: {out:?}");
    }
}

#[test]
fn metal_outlasts_rock_outlasts_silt() {
    // One solid cell of each material; the edge cell south of each has only
    // that wall as a solid neighbour.
    let world = block(&[
        (4, 12, MaterialId::Metal),
        (12, 12, MaterialId::Rock),
        (20, 12, MaterialId::Silt),
    ]);
    let mut g = PhosphorGrid::new(24, CellCoord::new(0, 0));
    let mat = materials(&g, &world);
    let dt = 1.0 / 60.0;
    let p = params_for(&g, &tuning(), &WaveTiming::default(), dt, Vec2::ZERO);
    let edges = [
        CellCoord::new(4, 11),
        CellCoord::new(12, 11),
        CellCoord::new(20, 11),
    ];
    frame(&mut g, &mat, 1.0, &p);
    let peak = edges.map(|e| g.green_at(e));
    let mut dark_at = [None; 3];
    for f in 1..=(10 * 60) {
        frame(&mut g, &mat, 0.0, &p);
        for (k, e) in edges.iter().enumerate() {
            if dark_at[k].is_none() && g.green_at(*e) == 0.0 {
                dark_at[k] = Some(f as f32 * dt);
            }
        }
    }
    let dark_at = dark_at.map(|d| d.expect("every glow goes dark"));
    let pal = MaterialPalette::default();
    for (k, m) in [MaterialId::Metal, MaterialId::Rock, MaterialId::Silt]
        .into_iter()
        .enumerate()
    {
        let life = tuning().glow_lifetime_s * pal.get(m).phosphor_hold;
        assert!(
            dark_at[k] >= life - 1e-4 && dark_at[k] < life + dt + 1e-4,
            "{m:?}: dark after {} s, lifetime {life} s",
            dark_at[k]
        );
    }
    assert!(dark_at[0] > dark_at[1] && dark_at[1] > dark_at[2]);
    // Metal and rock edges are bright, silt dim.
    assert!(peak[0] > peak[1] && peak[1] > peak[2], "{peak:?}");
}

#[test]
fn near_wall_uses_the_strongest_reflector() {
    // Edge cell (8, 8): silt to the W, rock to the E, metal to the N.
    let low_rock = Cell {
        material: MaterialId::Rock as u8,
        density: 60,
    };
    let world = move |c: CellCoord| match (c.0.x, c.0.y) {
        (7, 8) => Cell::solid(MaterialId::Silt),
        (9, 8) => Cell::solid(MaterialId::Rock),
        (8, 9) => Cell::solid(MaterialId::Metal),
        (3, 3) => low_rock,
        _ => Cell::WATER,
    };
    let mut g = PhosphorGrid::new(16, CellCoord::new(0, 0));
    let mat = materials(&g, &world);
    let dt = 0.1;
    let p = params_for(&g, &tuning(), &WaveTiming::default(), dt, Vec2::ZERO);
    let env = 0.5f32;
    frame(&mut g, &mat, env, &p);

    let metal = p.slots[MaterialId::Metal as usize];
    let edge = CellCoord::new(8, 8);
    let shown = |peak: f32, s: &PhosphorSlot| peak * (s.lifetime * s.inv_lifetime);
    assert_eq!(texel(&g, 8, 8).peak, env * (3.0 * 0.98));
    assert_eq!(g.green_at(edge), shown(env * (3.0 * 0.98), &metal));
    // Open water far from walls, and a sub-threshold rock cell: water gain.
    let far = CellCoord::new(2, 12);
    assert_eq!(texel(&g, 2, 12).peak, env * 0.35);
    assert_eq!(texel(&g, 3, 3).peak, env * 0.35);
    // Solid cells show nothing.
    for c in [(7, 8), (9, 8), (8, 9)] {
        assert_eq!(texel(&g, c.0, c.1), PhosphorTexel::DARK);
    }

    // The lifetime follows the same choice: metal at the edge, water far
    // away, rock's hold for the low-density rock cell.
    frame(&mut g, &mat, 0.0, &p);
    let aged = |peak: f32, s: &PhosphorSlot| peak * ((s.lifetime - dt) * s.inv_lifetime);
    assert_eq!(g.green_at(edge), aged(env * (3.0 * 0.98), &metal));
    assert_eq!(
        g.green_at(far),
        aged(env * 0.35, &p.slots[MaterialId::Water as usize])
    );
    assert_eq!(
        g.green_at(CellCoord::new(3, 3)),
        aged(env * 0.35, &p.slots[MaterialId::Rock as usize])
    );

    // Ties go to the first neighbour in W, E, S, N order; padding slots never win.
    let rock = Cell::solid(MaterialId::Rock);
    let silt = Cell::solid(MaterialId::Silt);
    assert_eq!(edge_slot(&p, [silt, rock, rock, Cell::WATER]), Some(1));
    assert_eq!(edge_slot(&p, [Cell::WATER; 4]), None);
    let junk = Cell {
        material: 7,
        density: 255,
    };
    assert_eq!(
        edge_slot(&p, [junk, Cell::WATER, Cell::WATER, Cell::WATER]),
        Some(7)
    );
    assert_eq!(
        edge_slot(&p, [junk, silt, Cell::WATER, Cell::WATER]),
        Some(2)
    );
}

#[test]
fn a_cell_that_turns_solid_goes_dark() {
    let mut g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    let water = vec![Cell::WATER; 64];
    let p = params_for(&g, &tuning(), &WaveTiming::default(), 0.1, Vec2::ZERO);
    frame(&mut g, &water, 1.0, &p);
    assert!(g.green_at(CellCoord::new(4, 4)) > 0.0);
    let mut mat = water.clone();
    mat[CellCoord::new(4, 4).toroidal_index(8)] = Cell::solid(MaterialId::Rock);
    frame(&mut g, &mat, 0.0, &p);
    assert_eq!(texel(&g, 4, 4), PhosphorTexel::DARK);
}

/// A creature's body (Q253) is not solid, but the scope outlines it: the body
/// cell is dark, the water around it lights with the body material's
/// reflection and hold, and the water a moving body uncovers stays dark until
/// the next ping.
#[test]
fn a_ping_outlines_a_body_and_its_wake_stays_dark() {
    let body = |m: MaterialId| Cell {
        material: m as u8,
        density: 0,
    };
    let mut g = PhosphorGrid::new(16, CellCoord::new(0, 0));
    let dt = 0.1;
    let p = params_for(&g, &tuning(), &WaveTiming::default(), dt, Vec2::ZERO);
    let at = |x: i32, y: i32| CellCoord::new(x, y).toroidal_index(16);
    let mut mat = vec![Cell::WATER; 256];
    mat[at(4, 4)] = body(MaterialId::Absorber);
    mat[at(10, 10)] = body(MaterialId::Shoal);
    let env = 0.5;
    frame(&mut g, &mat, env, &p);
    let pal = MaterialPalette::default();
    let flesh = pal.get(MaterialId::Absorber).reflection;
    let fish = pal.get(MaterialId::Shoal).reflection;
    // The bodies are dark and locked for the ping; their four neighbours
    // show an edge return, brighter than the open water's.
    for (x, y, r) in [(4, 4, flesh), (10, 10, fish)] {
        let t = texel(&g, x, y);
        assert_eq!((t.green, t.peak, t.ping, t.locked), (0.0, 0.0, 1, 1));
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            assert_eq!(texel(&g, x + dx, y + dy).peak, env * (3.0 * r));
        }
    }
    assert_eq!(texel(&g, 7, 7).peak, env * 0.35);
    assert!(3.0 * fish > 0.35 * 2.0, "a fish stands out from the water");
    // The outline is a contact, not a wall (Q303): the display shows its
    // glow apart from the water's.
    let edge = texel(&g, 5, 4);
    assert_eq!(edge.body, 1);
    assert_eq!(edge.display(), [0.0, 0.0, edge.green]);
    assert_eq!(g.contact_at(CellCoord::new(5, 4)), edge.green);
    let water = texel(&g, 7, 7);
    assert_eq!((water.body, water.contact()), (0, 0.0));
    assert_eq!(water.display(), [water.green, 0.0, 0.0]);
    // The edge fades like the body's material: a fish's speck is brief.
    let hold = |m: MaterialId| p.slots[m as usize].lifetime;
    assert!(hold(MaterialId::Shoal) < hold(MaterialId::Absorber));

    // The flesh moves one cell east. Loud reverberation follows, but the
    // cell it uncovered is locked for ping 1 and stays dark; its new edge
    // cells were locked or keep their glow, never a brighter one.
    let before = texel(&g, 6, 4).peak;
    mat[at(4, 4)] = Cell::WATER;
    mat[at(5, 4)] = body(MaterialId::Absorber);
    frame(&mut g, &mat, 0.0, &p);
    // The outline it left behind keeps its colour while it glows.
    let left = texel(&g, 3, 4);
    assert!(left.green > 0.0 && left.body == 1, "{left:?}");
    for _ in 0..40 {
        frame(&mut g, &mat, 0.0, &p);
    }
    frame(&mut g, &mat, 2.0, &p);
    assert_eq!(g.green_at(CellCoord::new(4, 4)), 0.0);
    assert_eq!(g.green_at(CellCoord::new(5, 4)), 0.0);
    assert!(texel(&g, 6, 4).peak <= before);
    // Once that glow has died, the flag is gone with it.
    assert_eq!(texel(&g, 3, 4).body, 0);

    // The next ping outlines the body where it is now, and lights the
    // uncovered cell as its west edge.
    let p2 = params_with(
        &g,
        &tuning(),
        &WaveTiming::default(),
        dt,
        Vec2::ZERO,
        &[everywhere(2), everywhere(1)],
    );
    frame(&mut g, &mat, env, &p2);
    assert_eq!(texel(&g, 4, 4).peak, env * (3.0 * flesh));
    assert_eq!(texel(&g, 6, 4).peak, env * (3.0 * flesh));
    assert_eq!(texel(&g, 5, 4).green, 0.0);
}

/// A live body (Q334) shows the echo its density byte carries, whatever the
/// envelope does; the water beside it is plain water; and where it was or has
/// stopped answering, a dim afterglow fades out.
#[test]
fn a_live_body_shows_its_own_echo_and_leaves_an_afterglow() {
    let live = |e: u8| Cell {
        material: MaterialId::Absorber as u8,
        density: body_echo_density(e),
    };
    let mut g = PhosphorGrid::new(16, CellCoord::new(0, 0));
    let t = tuning();
    let p = params_for(&g, &t, &WaveTiming::default(), 0.1, Vec2::ZERO);
    let at = |x: i32, y: i32| CellCoord::new(x, y).toroidal_index(16);
    let mut mat = vec![Cell::WATER; 256];
    mat[at(4, 4)] = live(BODY_ECHO_MAX);
    mat[at(5, 4)] = live(0);
    mat[at(10, 10)] = live(63);
    frame(&mut g, &mat, 0.5, &p);
    let full = f32::from(BODY_ECHO_MAX) * p.body_echo;
    assert!((full - t.body_echo_gain).abs() < 1e-5);
    let lit = texel(&g, 4, 4);
    assert_eq!((lit.contact(), lit.locked, lit.ping), (full, 1, 1));
    assert_eq!(texel(&g, 5, 4).contact(), 0.0, "skin that does not answer");
    assert_eq!(texel(&g, 10, 10).contact(), 63.0 * p.body_echo);
    // No still outline: the water beside it lights as open water does.
    for (x, y) in [(3, 4), (4, 5), (10, 9)] {
        let w = texel(&g, x, y);
        assert_eq!((w.peak, w.body), (0.5 * t.water_gain, 0));
    }
    // It swims on a cell west and dims there; the cell it left glows dimly.
    mat[at(4, 4)] = Cell::WATER;
    mat[at(3, 4)] = live(100);
    mat[at(10, 10)] = live(0);
    frame(&mut g, &mat, 0.0, &p);
    assert_eq!(texel(&g, 3, 4).contact(), 100.0 * p.body_echo);
    for (x, y, was) in [(4, 4, full), (10, 10, 63.0 * p.body_echo)] {
        let c = texel(&g, x, y).contact();
        assert!(c > 0.0 && c < t.body_trail * was, "({x}, {y}): {c}");
    }
    assert!(!g.is_idle());
    // The afterglow ends, and loud reverberation does not bring it back.
    mat[at(3, 4)] = live(0);
    for _ in 0..40 {
        frame(&mut g, &mat, 0.0, &p);
    }
    frame(&mut g, &mat, 2.0, &p);
    for (x, y) in [(3, 4), (4, 4), (10, 10)] {
        assert_eq!(texel(&g, x, y).contact(), 0.0, "({x}, {y})");
    }
}

/// Ghost slices of `size` ghost cells at ghost `origin`, solid where
/// `above` / `below` say (ghost coordinates).
pub(super) fn ghost_slices(
    origin: IVec2,
    size: u32,
    above: impl Fn(IVec2) -> bool,
    below: impl Fn(IVec2) -> bool,
) -> (Vec<Cell>, Vec<Cell>) {
    let mut a = vec![Cell::WATER; (size * size) as usize];
    let mut b = a.clone();
    for y in 0..size as i32 {
        for x in 0..size as i32 {
            let g = origin + IVec2::new(x, y);
            let i = CellCoord(g).toroidal_index(size);
            if above(g) {
                a[i] = Cell::solid(MaterialId::Rock);
            }
            if below(g) {
                b[i] = Cell::solid(MaterialId::Metal);
            }
        }
    }
    (a, b)
}

/// A 16² water window with a ghost shelf above (ghost rows `>= 4`, world rows
/// `>= 8`) and a ghost wall below (ghost columns `>= 6`, world columns `>= 12`).
struct GhostScene {
    grid: PhosphorGrid,
    mat: Vec<Cell>,
    above: Vec<Cell>,
    below: Vec<Cell>,
}

impl GhostScene {
    fn new() -> Self {
        let grid = PhosphorGrid::new(16, CellCoord::new(0, 0));
        let (above, below) = ghost_slices(IVec2::ZERO, 8, |g| g.y >= 4, |g| g.x >= 6);
        Self {
            grid,
            mat: vec![Cell::WATER; 256],
            above,
            below,
        }
    }

    fn params(&self, pings: &[PingFront]) -> PhosphorParams {
        PhosphorParams::build(
            &tuning(),
            &MaterialPalette::default(),
            &WaveTiming::default(),
            &PhosphorFrame {
                dt: 1.0 / 60.0,
                substeps: 2,
                listener_pos: Vec2::ZERO,
                window_origin: self.grid.origin(),
                grid_size: 16,
                pings,
                ghost: Some(GhostWindow {
                    origin: CellCoord::new(0, 0),
                    size: 8,
                }),
            },
        )
    }

    fn frame(&mut self, env: f32, p: &PhosphorParams) {
        let envelope = vec![env; 256];
        self.grid.update(
            PhosphorInput {
                envelope: &envelope,
                material: &self.mat,
                ghost: Some(GhostInput {
                    above: &self.above,
                    below: &self.below,
                }),
            },
            p,
        );
    }

    fn amber(&self, x: i32, y: i32) -> f32 {
        self.grid.amber_at(CellCoord::new(x, y))
    }
}

/// Nothing is amber before a ping or below the threshold; a ping's front
/// lights the dashed contour cells (and only those) at `amber_intensity`.
#[test]
fn ghost_contours_light_only_when_a_ping_front_passes() {
    let t = tuning().ghost;
    let mut s = GhostScene::new();
    let unarmed = s.params(&[]);
    s.frame(1.0, &unarmed);
    assert!(
        s.grid.texels().iter().all(|x| x.amber == 0.0),
        "no ping yet"
    );
    let p = s.params(&[everywhere(1)]);
    s.frame(0.5 * t.threshold, &p);
    assert!(
        s.grid.texels().iter().all(|x| x.amber == 0.0),
        "below the threshold"
    );
    s.frame(t.threshold, &p);
    let a = t.amber_intensity;
    // Above: world rows 8, 9, dashed along x (6 on, 4 off) up to the wall
    // below's corner; the shelf's inside (row 10) and the water (row 7) stay dark.
    for x in 0..12 {
        let want = if x % 10 < 6 { a } else { 0.0 };
        assert_eq!((s.amber(x, 8), s.amber(x, 9)), (want, want), "x {x}");
        assert_eq!((s.amber(x, 7), s.amber(x, 10)), (0.0, 0.0), "x {x}");
    }
    // Below: world columns 12, 13 dashed along y (2 on, 4 off), rows the
    // shelf above does not light.
    for y in 0..8 {
        let want = if y % 6 < 2 { a } else { 0.0 };
        assert_eq!((s.amber(12, y), s.amber(13, y)), (want, want), "y {y}");
        assert_eq!((s.amber(11, y), s.amber(14, y)), (0.0, 0.0), "y {y}");
    }
    // Different patterns: a long dash above at x 2..6, dots below at y 0..2.
    assert!(s.amber(4, 8) > 0.0 && s.amber(12, 3) == 0.0);
}

/// The amber fades linearly to dark over `amber_lifetime_s`, a ping's
/// reverberation cannot relight a locked contour, and a newer ping can.
#[test]
fn ghost_amber_fades_over_its_lifetime_and_rearms_per_ping() {
    let t = tuning().ghost;
    let mut s = GhostScene::new();
    let p = s.params(&[everywhere(1)]);
    s.frame(1.0, &p);
    assert_eq!(s.amber(2, 8), t.amber_intensity);
    let frames = (t.amber_lifetime_s * 60.0).round() as usize;
    for _ in 0..frames / 2 {
        s.frame(0.0, &p);
    }
    assert_relative_eq!(s.amber(2, 8), 0.5 * t.amber_intensity, max_relative = 1e-4);
    assert!(s.texel_locked(2, 8), "the quiet frames lock the cell");
    // Reverb of the same ping: no relight.
    s.frame(1.0, &p);
    assert!(s.amber(2, 8) < 0.5 * t.amber_intensity);
    for _ in 0..frames {
        s.frame(0.0, &p);
    }
    assert_eq!(s.amber(2, 8), 0.0);
    assert!(s.grid.is_idle());
    // A newer ping re-arms and relights it.
    let p2 = s.params(&[everywhere(2), everywhere(1)]);
    s.frame(1.0, &p2);
    assert_eq!(s.amber(2, 8), t.amber_intensity);
}

/// Solid cells of the active slice show no contour (as no green), and the
/// update insists on ghost slices when the parameters name a ghost window.
#[test]
fn ghost_amber_is_not_drawn_over_rock_and_needs_its_slices() {
    let mut s = GhostScene::new();
    s.mat[CellCoord::new(2, 8).toroidal_index(16)] = Cell::solid(MaterialId::Rock);
    let p = s.params(&[everywhere(1)]);
    s.frame(1.0, &p);
    assert_eq!(texel(&s.grid, 2, 8), PhosphorTexel::DARK);
    assert!(s.amber(3, 8) > 0.0);
    let mut g = s.grid.clone();
    let mat = s.mat.clone();
    let r = std::panic::catch_unwind(move || frame(&mut g, &mat, 1.0, &p));
    assert!(r.is_err(), "ghost window without ghost slices");
}

impl GhostScene {
    fn texel_locked(&self, x: i32, y: i32) -> bool {
        texel(&self.grid, x, y).locked == 1
    }
}

// ---------------------------------------------------------------------------
// First arrival per ping
// ---------------------------------------------------------------------------

/// Feed `envs` (one per frame, 2 substeps at Courant 0.5 = 1 m of travel
/// each) to every cell of a water window, armed by `pings`; returns the texel at (3, 3).
fn feed(g: &mut PhosphorGrid, envs: &[f32], pings: &[PingFront]) -> PhosphorTexel {
    let mat = vec![Cell::WATER; (g.n() * g.n()) as usize];
    let p = params_with(
        g,
        &tuning(),
        &WaveTiming {
            courant: 0.5,
            ..WaveTiming::default()
        },
        1.0 / 60.0,
        Vec2::ZERO,
        pings,
    );
    for &e in envs {
        frame(g, &mat, e, &p);
    }
    texel(g, 3, 3)
}

#[test]
fn the_first_arrival_locks_and_reverb_cannot_relight() {
    let t = tuning();
    let mut g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    let ping = [everywhere(1)];
    // Rising first arrival: every frame a strike.
    let s = feed(&mut g, &[0.2, 0.6, 1.0], &ping);
    assert_eq!((s.peak, s.age, s.arm_peak, s.locked), (0.35, 0.0, 0.35, 0));
    // Falling, but above half the peak: no lock, no strike, no quiet distance.
    let s = feed(&mut g, &[0.8, 0.6], &ping);
    assert_eq!((s.peak, s.quiet_m, s.locked), (0.35, 0.0, 0));
    assert!(s.green < 0.35);
    // Below half for lock_after_m (6 m at 1 m per frame): locks on the 6th.
    let s = feed(&mut g, &[0.3; 5], &ping);
    assert_eq!((s.quiet_m, s.locked), (5.0, 0));
    // A dip that recovers resets the distance.
    let s = feed(&mut g, &[0.5], &ping);
    assert_eq!((s.quiet_m, s.locked), (0.0, 0));
    let s = feed(&mut g, &[0.1; 6], &ping);
    assert_eq!((s.quiet_m, s.locked), (t.lock_after_m, 1));
    // Locked: a reverb stronger than the first arrival changes nothing.
    let before = s;
    let s = feed(&mut g, &[3.0], &ping);
    assert_eq!((s.peak, s.arm_peak, s.locked), (before.peak, 0.35, 1));
    assert!(s.green < before.green);
    // A new ping re-arms; a strike dimmer than the glow still shown only
    // raises `arm_peak`, a brighter one restarts the glow.
    let new = [everywhere(2), everywhere(1)];
    let s = feed(&mut g, &[0.1], &new);
    assert_eq!((s.ping, s.locked, s.arm_peak), (2, 0, 0.1 * 0.35));
    assert_eq!(
        s.peak, before.peak,
        "the dim strike did not replace the glow"
    );
    let s = feed(&mut g, &[2.0], &new);
    assert_eq!((s.peak, s.age, s.green), (0.7, 0.0, 0.7));
}

#[test]
fn a_weak_first_arrival_keeps_waiting_for_a_visible_one() {
    let mut g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    let ping = [everywhere(1)];
    // 0.05 * 0.35 = 0.0175 < lock_min_peak: never locks, however long.
    let s = feed(&mut g, &[0.05], &ping);
    assert_eq!(s.peak, 0.05 * 0.35);
    let s = feed(&mut g, &[0.0; 100], &ping);
    assert_eq!((s.locked, s.green), (0, 0.0));
    // A later, visible return (a wall lit only by a reflection) shows.
    let s = feed(&mut g, &[1.0], &ping);
    assert_eq!((s.peak, s.green), (0.35, 0.35));
}

#[test]
fn unarmed_cells_ignore_their_input() {
    let mut g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    let s = feed(&mut g, &[1.0, 2.0], &[]);
    assert_eq!(s, PhosphorTexel::DARK);
    assert!(g.is_idle());
    // A ping armed only the cells its front reached: within 2 m of (0, 0).
    let near = [PingFront {
        id: 4,
        origin: Vec2::new(0.5, 0.5),
        front_m: 2.0 - tuning().arm_lead_m,
    }];
    feed(&mut g, &[1.0], &near);
    assert_eq!(g.green_at(CellCoord::new(2, 0)), 0.35);
    assert_eq!(g.green_at(CellCoord::new(1, 1)), 0.35);
    assert_eq!(g.green_at(CellCoord::new(2, 1)), 0.0);
    assert_eq!(texel(&g, 3, 3), PhosphorTexel::DARK);
}

#[test]
fn a_new_ping_rearms_only_where_its_front_passed() {
    let mut g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    // Ping 1 struck and locked every cell.
    let s = feed(
        &mut g,
        &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        &[everywhere(1)],
    );
    assert_eq!(s.locked, 1);
    // Ping 2 fired at (0.5, 0.5); its front is still short of (3, 3).
    let front = |front_m| PingFront {
        id: 2,
        origin: Vec2::new(0.5, 0.5),
        front_m,
    };
    let lead = tuning().arm_lead_m;
    let s = feed(&mut g, &[5.0], &[front(1.0 - lead), everywhere(1)]);
    assert_eq!((s.ping, s.locked, s.peak), (1, 1, 0.35));
    assert_eq!(
        texel(&g, 0, 0).ping,
        2,
        "cells the front passed are re-armed"
    );
    // Once it passes (3, 3) (distance sqrt(18) < 5), the cell takes the strike.
    let s = feed(&mut g, &[5.0], &[front(5.0 - lead), everywhere(1)]);
    assert_eq!((s.ping, s.locked, s.peak), (2, 0, 5.0 * 0.35));
}

#[test]
fn frames_without_substeps_never_lock() {
    let mut g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    let mat = vec![Cell::WATER; 64];
    let ping = [everywhere(1)];
    let timing = WaveTiming::default();
    let paused = PhosphorParams::build(
        &tuning(),
        &MaterialPalette::default(),
        &timing,
        &PhosphorFrame {
            dt: 0.0,
            substeps: 0,
            listener_pos: Vec2::ZERO,
            window_origin: g.origin(),
            grid_size: 8,
            pings: &ping,
            ghost: None,
        },
    );
    let running = params_for(&g, &tuning(), &timing, 0.1, Vec2::ZERO);
    frame(&mut g, &mat, 1.0, &running);
    for _ in 0..100 {
        frame(&mut g, &mat, 0.0, &paused);
    }
    let s = texel(&g, 3, 3);
    assert_eq!((s.locked, s.quiet_m, s.peak, s.age), (0, 0.0, 0.35, 0.0));
    assert!(!g.is_idle(), "a cell may still lock");
}

// ---------------------------------------------------------------------------
// The test cavern: one survey ping (acceptance)
// ---------------------------------------------------------------------------

/// Cells ever lit (green above [`LIT`]) by one survey ping from `TestCavern::START`
/// in the pre-P1-16 model (exponential decay, every return relit the glow),
/// measured once at 60 / 90 / 120 m/s and at 30 / 60 / 144 fps (the same at
/// each). Its last glow went out after 13.37 / 8.93 / 6.73 s at 60 / 90 /
/// 120 m/s. Measured in the P1-16 field: Courant 0.5, survey ping amplitude 0.75
/// per substep (see [`p1_16_field`]).
const OLD_MODEL_LIT_CELLS: usize = 28_965;
/// Of those, water cells next to a wall.
const OLD_MODEL_LIT_EDGE_CELLS: usize = 1_450;
/// Cells lit by the same survey ping in the current model at the P1-17 defaults
/// (the same numbers read at Courant 0.8: (0.5 / 0.8)^2 of the field, the
/// shorter look the project lead chose), the same at 60 / 90 / 120 m/s.
const P1_17_LIT_CELLS: usize = 24_738;
/// Of those, water cells next to a wall.
const P1_17_LIT_EDGE_CELLS: usize = 1_254;

/// The field the old model was measured in (P1-16): Courant 0.5 with the
/// pre-P1-17 numbers (the same values as today's defaults) applied per substep
/// there. Specified at the reference Courant number, that is the survey ping
/// amplitude divided by `source_scale` and the absorption and sponge divided
/// by `damping_per_substep`'s factor 0.625.
fn p1_16_field(speed: f32) -> Field {
    let timing = WaveTiming {
        sound_speed_mps: speed,
        courant: 0.5,
    };
    let scale = 0.5 / crate::timing::REFERENCE_COURANT;
    let mut pings = PingTuning::default().with_omni(PingSpec::SURVEY);
    pings.tick.amplitude = (0.75 / crate::waveform::source_scale(&timing)) as f32;
    let mut palette = MaterialPalette::default();
    for (m, old) in palette
        .entries
        .iter_mut()
        .zip([0.002, 0.01, 0.15, 0.005, 0.15])
    {
        m.absorption = old / scale;
    }
    let fdtd = FdtdParams {
        sponge_max: 0.2 / scale,
        ..FdtdParams::default()
    };
    Field {
        timing,
        pings,
        palette,
        fdtd,
    }
}

/// "Lit": visible glow, as in the P1-11 measurements.
const LIT: f32 = 0.02;

/// What one survey ping in the cavern did to the phosphor.
#[derive(Debug)]
struct PulseRun {
    /// Cells whose green ever exceeded [`LIT`].
    lit: usize,
    /// Of those, cells with a solid 4-neighbour.
    lit_edges: usize,
    /// Per cell, the highest green shown.
    max_green: Vec<f32>,
    /// Seconds at the end of the last frame with a visible strike (a strike
    /// above `lock_min_peak`: the last first arrival).
    last_strike: f32,
    /// Seconds at the end of the last frame in which a visibly struck texel
    /// still glowed (green > 0).
    last_glow: f32,
    /// Seconds at the end of the last frame with a visible glow (green above
    /// [`LIT`]; the P1-11 measure).
    last_visible: f32,
}

/// One survey ping from `TestCavern::START` in the 512² cavern window at `speed`
/// m/s (default Courant number and pings), displayed at `fps` for `seconds`.
/// Checks on every frame that no texel glows `lifetime` or more after its last strike.
fn cavern_pulse(speed: f32, fps: f32, seconds: f32) -> PulseRun {
    let timing = WaveTiming {
        sound_speed_mps: speed,
        ..Default::default()
    };
    let field = Field {
        timing,
        pings: PingTuning::default().with_omni(PingSpec::SURVEY),
        palette: MaterialPalette::default(),
        fdtd: FdtdParams::default(),
    };
    cavern_pulse_in(&field, fps, seconds)
}

/// Everything that sets the wave field a survey ping makes.
struct Field {
    timing: WaveTiming,
    pings: PingTuning,
    palette: MaterialPalette,
    fdtd: FdtdParams,
}

/// [`cavern_pulse`] in the field `field`.
fn cavern_pulse_in(field: &Field, fps: f32, seconds: f32) -> PulseRun {
    let world = fixtures::test_cavern();
    let palette = field.palette.clone();
    let timing = field.timing;
    let pings = &field.pings;
    let t = tuning();
    let mut wave =
        WaveGrid::with_world(512, TestCavern::WINDOW_ORIGIN, &palette, field.fdtd, &world);
    let mut phos = PhosphorGrid::for_wave(&wave);
    let start = TestCavern::START.center();
    // The survey wavelet, fired as the tuning's omni ping.
    let ping = PingSchedule::new(pings, PingKind::Tick, start, Vec2::X, 0);
    let len = 512 * 512;
    let mut max_green = vec![0.0f32; len];
    let mut struck_at = vec![f32::NEG_INFINITY; len];
    let mut lifetime = vec![0.0f32; len];
    let (mut last_strike, mut last_glow, mut last_visible) = (0.0f32, 0.0f32, 0.0f32);
    let dt = 1.0 / fps;
    let mut acc = 0.0f32;
    let mut substep = 0u64;
    for f in 1..=(seconds * fps).round() as u32 {
        let now = f as f32 * dt;
        let substeps = timing.substeps_for_frame(dt, &mut acc);
        wave.begin_frame();
        for _ in 0..substeps {
            wave.step_par(&timing, &ping.emitters_at(substep, &timing));
            substep += 1;
        }
        let fronts = [PingFront::at(
            1,
            start,
            ping.centre_substep(&timing),
            substep,
            &timing,
        )];
        let params = PhosphorParams::build(
            &t,
            &palette,
            &timing,
            &PhosphorFrame {
                dt,
                substeps,
                listener_pos: start,
                window_origin: wave.origin(),
                grid_size: 512,
                pings: &fronts,
                ghost: None,
            },
        );
        phos.update_from_wave_par(&wave, None, &params);
        for (i, x) in phos.texels().iter().enumerate() {
            if x.peak > 0.0 && x.age == 0.0 {
                // Struck this frame: remember when, and its lifetime.
                struck_at[i] = now;
                lifetime[i] = lifetime_of(&params, &wave, i);
                if x.peak > t.lock_min_peak {
                    last_strike = now;
                }
            }
            if x.green > 0.0 {
                assert!(
                    now - struck_at[i] < lifetime[i] + 1e-4,
                    "texel {:?} still glows {} s after its strike (lifetime {} s)",
                    wave.world_of(i).0,
                    now - struck_at[i],
                    lifetime[i]
                );
                if x.peak > t.lock_min_peak {
                    last_glow = now;
                }
                if x.green > LIT {
                    last_visible = now;
                }
            }
            max_green[i] = max_green[i].max(x.green);
        }
    }
    let mat = wave.material();
    let solid = |c: Cell| c.density >= 128;
    let (mut lit, mut lit_edges) = (0, 0);
    for (i, g) in max_green.iter().enumerate() {
        if *g > LIT {
            lit += 1;
            let (x, y) = (i % 512, i / 512);
            let nb = [
                y * 512 + (x + 511) % 512,
                y * 512 + (x + 1) % 512,
                ((y + 511) % 512) * 512 + x,
                ((y + 1) % 512) * 512 + x,
            ];
            if nb.iter().any(|&j| solid(mat[j])) {
                lit_edges += 1;
            }
        }
    }
    PulseRun {
        lit,
        lit_edges,
        max_green,
        last_strike,
        last_glow,
        last_visible,
    }
}

/// The green lifetime of storage cell `i` of `wave` under `params`.
fn lifetime_of(params: &PhosphorParams, wave: &WaveGrid, i: usize) -> f32 {
    let n = wave.n() as usize;
    let (x, y) = (i % n, i / n);
    let mat = wave.material();
    let nb = [
        mat[y * n + (x + n - 1) % n],
        mat[y * n + (x + 1) % n],
        mat[((y + n - 1) % n) * n + x],
        mat[((y + 1) % n) * n + x],
    ];
    let slot = edge_slot(params, nb).unwrap_or(palette_slot(mat[i].material));
    params.slots[slot].lifetime
}

/// The P1-16 acceptance: after one survey ping, the glow outlives the last first
/// arrival by the same time at 60, 90 and 120 m/s (within 10 %), no texel
/// glows longer than its lifetime after its last strike, and the same cells
/// light up as in the old model (at least 99 %, in the field it was measured
/// in; at the defaults, at least 99 % of the P1-17 measurement).
#[test]
fn pulse_glow_out_is_independent_of_the_sound_speed() {
    let old_field = cavern_pulse_in(&p1_16_field(60.0), 60.0, 6.6 + 3.0);
    println!(
        "P1-16 field, 60 m/s: lit {} ({} edge) vs old {OLD_MODEL_LIT_CELLS} \
         ({OLD_MODEL_LIT_EDGE_CELLS}); last visible glow {:.3} s",
        old_field.lit, old_field.lit_edges, old_field.last_visible
    );
    assert!(
        old_field.lit as f64 >= 0.99 * OLD_MODEL_LIT_CELLS as f64,
        "lit {} cells, old model {OLD_MODEL_LIT_CELLS}",
        old_field.lit
    );
    assert!(
        old_field.lit_edges as f64 >= 0.99 * OLD_MODEL_LIT_EDGE_CELLS as f64,
        "lit {} edge cells, old model {OLD_MODEL_LIT_EDGE_CELLS}",
        old_field.lit_edges
    );
    assert!(old_field.last_visible < 0.6 * 13.37);

    let runs: Vec<(f32, PulseRun)> = [60.0f32, 90.0, 120.0]
        .into_iter()
        .map(|c| (c, cavern_pulse(c, 60.0, 6.6 * 60.0 / c + 3.0)))
        .collect();
    let tail = |r: &PulseRun| r.last_glow - r.last_strike;
    let base = tail(&runs[0].1);
    let life = tuning().glow_lifetime_s;
    for (c, r) in &runs {
        println!(
            "{c} m/s: last first arrival {:.3} s, last glow {:.3} s (+{:.3} s), last \
             visible glow {:.3} s; lit {} ({} edge) vs P1-17 {P1_17_LIT_CELLS} \
             ({P1_17_LIT_EDGE_CELLS})",
            r.last_strike,
            r.last_glow,
            tail(r),
            r.last_visible,
            r.lit,
            r.lit_edges
        );
        assert!(r.last_glow > 0.0, "{c} m/s: nothing glowed");
        assert!(
            (tail(r) - base).abs() <= 0.1 * base,
            "{c} m/s: glow outlived the last first arrival by {} s, {} s at 60 m/s",
            tail(r),
            base
        );
        // A glow ends at most its (hold-scaled) lifetime after the strike.
        assert!(tail(r) <= 1.8 * life + 1.0 / 60.0, "{c} m/s: {}", tail(r));
        assert!(
            r.lit as f64 >= 0.99 * P1_17_LIT_CELLS as f64,
            "{c} m/s: lit {} cells, P1-17 {P1_17_LIT_CELLS}",
            r.lit
        );
        assert!(
            r.lit_edges as f64 >= 0.99 * P1_17_LIT_EDGE_CELLS as f64,
            "{c} m/s: lit {} edge cells, P1-17 {P1_17_LIT_EDGE_CELLS}",
            r.lit_edges
        );
    }
    // The old model's last visible glow went out after 13.4 s at 60 m/s
    // (8.9 s at 90, 6.7 s at 120): reverb kept relighting it.
    for ((_, r), old) in runs.iter().zip([13.37f32, 8.93, 6.73]) {
        assert!(
            r.last_visible < 0.6 * old,
            "{} s vs {old} s",
            r.last_visible
        );
    }
}

/// Frame-rate independence in the cavern: at 30 and 144 fps the same cells
/// light up, about as bright, and the last glow ends within a frame.
#[test]
fn pulse_glow_is_frame_rate_independent() {
    let slow = cavern_pulse(60.0, 30.0, 8.0);
    let fast = cavern_pulse(60.0, 144.0, 8.0);
    assert!(
        slow.lit.abs_diff(fast.lit) * 1000 <= slow.lit,
        "{} vs {}",
        slow.lit,
        fast.lit
    );
    assert!(
        (slow.last_glow - fast.last_glow).abs() <= 1.0 / 30.0 + 1e-4,
        "{} vs {} s",
        slow.last_glow,
        fast.last_glow
    );
    let mut off = 0;
    for (a, b) in slow.max_green.iter().zip(&fast.max_green) {
        if a.max(*b) > LIT && (a - b).abs() > 0.1 * a.max(*b) {
            off += 1;
        }
    }
    // A handful of dim cells lock a frame earlier or later.
    assert!(
        off * 100 < slow.lit,
        "{off} of {} cells differ by > 10 %",
        slow.lit
    );
}

// ---------------------------------------------------------------------------
// echo_delayed_reveal
// ---------------------------------------------------------------------------

/// Strike every water cell of a rock wall scene once, then run dark frames.
/// Returns `(elapsed_s, green at the edge cell, green in open water)` per frame
/// after the strike frame, plus the expected echo delay.
fn delayed_strike(t: &PhosphorTuning, speed: f32) -> (Vec<(f32, f32, f32)>, f32) {
    let mut g = PhosphorGrid::new(64, CellCoord::new(0, 0));
    let mat = materials(&g, &fixtures::straight_wall(40, MaterialId::Rock));
    let timing = WaveTiming {
        sound_speed_mps: speed,
        ..Default::default()
    };
    let listener = CellCoord::new(10, 32).center();
    let edge = CellCoord::new(39, 32);
    let open = CellCoord::new(20, 32);
    let expected = (edge.center() - listener).length() / speed;
    let dt = 1.0 / 60.0;
    // Built every frame, as the game must.
    let p = |g: &PhosphorGrid| params_for(g, t, &timing, dt, listener);
    let first = p(&g);
    frame(&mut g, &mat, 1.0, &first);
    let mut out = vec![(0.0, g.green_at(edge), g.green_at(open))];
    let mut elapsed = 0.0f32;
    for _ in 0..120 {
        let params = p(&g);
        frame(&mut g, &mat, 0.0, &params);
        elapsed += dt;
        out.push((elapsed, g.green_at(edge), g.green_at(open)));
    }
    (out, expected)
}

#[test]
fn echo_delayed_reveal_waits_for_the_echo() {
    for speed in [90.0f32, 180.0] {
        let (series, delay) = delayed_strike(&delayed(), speed);
        assert_relative_eq!(delay, 29.0 / speed, max_relative = 1e-5);
        let dt = 1.0 / 60.0;
        let mut revealed = None;
        for &(elapsed, edge, open) in &series {
            // The outgoing wavefront in open water is never delayed.
            if elapsed < 1.4 {
                assert!(open > 0.0, "open water lit at {elapsed}");
            }
            if elapsed < delay - 1e-4 {
                assert_eq!(edge, 0.0, "edge dark before the echo ({elapsed} < {delay})");
            }
            if elapsed >= delay + dt && elapsed < delay + 1.0 {
                assert!(edge > 0.0, "edge lit after the echo ({elapsed} >= {delay})");
            }
            if revealed.is_none() && edge > 0.0 {
                revealed = Some((elapsed, edge));
            }
        }
        // The echo shows at (almost) full strength when it arrives, then fades.
        let (when, bright) = revealed.expect("revealed");
        assert!(
            when >= delay - 1e-4 && when < delay + dt,
            "{when} vs {delay}"
        );
        assert_relative_eq!(bright, 3.0 * 0.92, max_relative = 2.0 * dt / 1.5);
    }
}

#[test]
fn without_the_flag_walls_light_at_once() {
    let (series, _) = delayed_strike(&tuning(), 90.0);
    assert_eq!(series[0].1, 3.0 * 0.92);
    // ... and are dark after the lifetime (1.5 s; the series covers 2 s).
    assert!(series.iter().all(|s| (s.1 > 0.0) == (s.0 < 1.5)));
}

#[test]
fn a_rising_strike_restarts_the_wait_and_turning_off_shows_it() {
    let mut g = PhosphorGrid::new(16, CellCoord::new(0, 0));
    let mat = materials(&g, &fixtures::straight_wall(10, MaterialId::Rock));
    let edge = CellCoord::new(9, 4);
    let listener = Vec2::new(0.0, 4.5);
    let timing = WaveTiming::default();
    let dt = 0.05;
    let on = params_for(&g, &delayed(), &timing, dt, listener);
    let delay = echo_delay(&on, edge);
    let gain = on.edge_gain * on.slots[1].reflection;
    frame(&mut g, &mat, 0.2, &on);
    let t0 = texel(&g, 9, 4);
    assert_eq!((t0.green, t0.peak, t0.age), (0.0, 0.2 * gain, -delay));
    frame(&mut g, &mat, 0.0, &on);
    assert_eq!(texel(&g, 9, 4).age, -delay + dt);
    // A stronger (rising) strike raises the peak and restarts the wait.
    frame(&mut g, &mat, 0.5, &on);
    let t2 = texel(&g, 9, 4);
    assert_eq!((t2.peak, t2.age), (0.5 * gain, -delay));
    // A weaker one does not.
    frame(&mut g, &mat, 0.3, &on);
    let t3 = texel(&g, 9, 4);
    assert_eq!((t3.peak, t3.age), (t2.peak, -delay + dt));
    // Flag off: the waiting strike shows at once, at its full peak.
    let off = params_for(&g, &tuning(), &timing, dt, listener);
    frame(&mut g, &mat, 0.0, &off);
    let t4 = texel(&g, 9, 4);
    assert_eq!((t4.age, t4.peak), (0.0, t2.peak));
    assert_eq!(t4.green, glow(t2.peak, 0.0, &off.slots[1]));
}

// ---------------------------------------------------------------------------
// Solver-driven runs, scrolling and determinism
// ---------------------------------------------------------------------------

/// A Ricker ping in a rock box with a metal block and a silt patch, displayed
/// at `fps` for `seconds`; returns the phosphor (optionally with ghost slices
/// and the echo experiment on).
fn solver_run(fps: f32, seconds: f32, tuning: &PhosphorTuning, ghost: bool) -> PhosphorGrid {
    let box_world = fixtures::closed_box(
        CellCoord::new(-22, -18),
        CellCoord::new(22, 18),
        MaterialId::Rock,
    );
    let world = move |c: CellCoord| {
        let (x, y) = (c.0.x, c.0.y);
        if (8..12).contains(&x) && (-4..4).contains(&y) {
            Cell::solid(MaterialId::Metal)
        } else if (-14..-8).contains(&x) && (6..10).contains(&y) {
            Cell::solid(MaterialId::Silt)
        } else {
            box_world(c)
        }
    };
    let params = FdtdParams {
        sponge_width: 4,
        ..Default::default()
    };
    let palette = MaterialPalette::default();
    let mut wave = WaveGrid::with_world(64, CellCoord::new(-32, -32), &palette, params, &world);
    let mut phos = PhosphorGrid::for_wave(&wave);
    let timing = WaveTiming::default();
    let src = CellCoord::new(-6, -3);
    let listener = CellCoord::new(-4, 0).center();
    let lambda = 10.0;
    let fp = timing.courant / lambda;
    let delay = 1.5 / fp;
    let dur = (2.0 * delay).ceil() as u32;
    // Ghost slices: a disc above the source, a wall below on the east side.
    let ghost_window = GhostWindow {
        origin: CellCoord::new(-16, -16),
        size: 32,
    };
    let (above, below) = ghost_slices(
        ghost_window.origin.0,
        32,
        |g| (g - IVec2::new(-3, 1)).length_squared() <= 9,
        |g| g.x >= 3,
    );
    let dt = 1.0 / fps;
    let mut acc = 0.0;
    let mut substep = 0u32;
    for _ in 0..(seconds * fps).round() as u32 {
        wave.begin_frame();
        let substeps = timing.substeps_for_frame(dt, &mut acc);
        for _ in 0..substeps {
            let em = if substep < dur {
                vec![GpuEmitter {
                    pos: src.center(),
                    amplitude: ricker(substep as f32, fp, delay),
                    radius: 1.5,
                }]
            } else {
                vec![]
            };
            wave.step(&timing, &em);
            substep += 1;
        }
        let fronts = [PingFront::at(
            1,
            src.center(),
            f64::from(delay),
            u64::from(substep),
            &timing,
        )];
        let p = PhosphorParams::build(
            tuning,
            &palette,
            &timing,
            &PhosphorFrame {
                dt,
                substeps,
                listener_pos: listener,
                window_origin: wave.origin(),
                grid_size: wave.n(),
                pings: &fronts,
                ghost: ghost.then_some(ghost_window),
            },
        );
        let g = ghost.then_some(GhostInput {
            above: &above,
            below: &below,
        });
        phos.update_from_wave(&wave, g, &p);
    }
    phos
}

fn ricker(t: f32, fp: f32, delay: f32) -> f32 {
    let a = (std::f32::consts::PI * fp * (t - delay)).powi(2);
    (1.0 - 2.0 * a) * (-a).exp()
}

#[test]
fn walls_glow_brighter_than_open_water() {
    let g = solver_run(60.0, 0.6, &tuning(), false);
    let wall_edge = texel(&g, -21, 0).peak;
    let open = texel(&g, 0, 12).peak;
    assert!(open > 0.0 && wall_edge > open, "{wall_edge} vs {open}");
}

#[test]
fn scroll_keeps_staying_cells_and_darkens_new_ones() {
    let mut g = PhosphorGrid::new(16, CellCoord::new(0, 0));
    let mat = vec![Cell::WATER; 256];
    let p = params_for(&g, &tuning(), &WaveTiming::default(), 0.1, Vec2::ZERO);
    // Give every cell a distinct glow.
    let env: Vec<f32> = (0..256).map(|i| 1.0 + i as f32).collect();
    g.update(
        PhosphorInput {
            envelope: &env,
            material: &mat,
            ghost: None,
        },
        &p,
    );
    let before = g.clone();
    g.scroll_to(CellCoord::new(3, -2));
    assert_eq!(g.origin(), CellCoord::new(3, -2));
    for y in -2..14 {
        for x in 3..19 {
            let at = CellCoord::new(x, y);
            let stayed = (0..16).contains(&x) && (0..16).contains(&y);
            let want = if stayed {
                before.texel_at(at).expect("was inside")
            } else {
                PhosphorTexel::DARK
            };
            assert_eq!(g.texel_at(at), Some(want), "{at:?}");
        }
    }
    assert_eq!(g.texel_at(CellCoord::new(0, 0)), None);
    g.scroll_to(CellCoord::new(100, 0));
    assert!(g.texels().iter().all(|t| *t == PhosphorTexel::DARK));
}

#[test]
fn identical_inputs_give_bit_identical_outputs() {
    let t = PhosphorTuning {
        echo_delayed_reveal: true,
        ..tuning()
    };
    let a = solver_run(60.0, 1.0, &t, true);
    let b = solver_run(60.0, 1.0, &t, true);
    let bits = |g: &PhosphorGrid| -> Vec<u32> {
        bytemuck::cast_slice::<PhosphorTexel, u32>(g.texels()).to_vec()
    };
    assert_eq!(bits(&a), bits(&b));
    // The run exercised every channel.
    assert!(a.texels().iter().any(|t| t.green > 0.0));
    assert!(a.texels().iter().any(|t| t.amber > 0.0));
    assert!(a.texels().iter().any(|t| t.locked == 1));
}

/// The grid's shortcut for cells with nothing to do (`resting_cell`) changes
/// no bit against [`phosphor_cell`] on every cell: strikes, quiet frames,
/// new pings, creatures' bodies and a window whose storage wraps.
#[test]
fn resting_cells_match_the_full_update() {
    for t in [tuning(), delayed()] {
        let n = 72u32;
        let rocks = scattered_world();
        let world = |c: CellCoord| {
            if (c.0 - IVec2::new(4, 40)).length_squared() < 30 {
                Cell {
                    material: MaterialId::Absorber as u8,
                    density: 0,
                }
            } else {
                rocks(c)
            }
        };
        let mut grid = PhosphorGrid::new(n, CellCoord::new(-30, 11));
        let mat = materials(&grid, &world);
        let mut full = grid.texels().to_vec();
        let mut resting = 0;
        for f in 0..90u32 {
            let front = |id, start: u32| PingFront {
                id,
                origin: Vec2::new(4.0, 30.0),
                front_m: f.saturating_sub(start) as f32 * 1.5,
            };
            let fronts = [front(2, 45), front(1, 0)];
            let p = PhosphorParams::build(
                &t,
                &MaterialPalette::default(),
                &WaveTiming::default(),
                &PhosphorFrame {
                    dt: 1.0 / 10.0,
                    substeps: 2,
                    listener_pos: Vec2::new(3.0, 40.0),
                    window_origin: grid.origin(),
                    grid_size: n,
                    pings: &fronts,
                    ghost: None,
                },
            );
            let env: Vec<f32> = (0..n * n)
                .map(|i| ((i.wrapping_mul(2_654_435_761) ^ f.wrapping_mul(97)) % 1000) as f32)
                .map(|v| if f % 5 == 0 { v * 1e-3 } else { 0.0 })
                .collect();
            let o = grid.origin().0;
            let ni = n as i32;
            let m = |x: i32, y: i32| mat[(y.rem_euclid(ni) * ni + x.rem_euclid(ni)) as usize];
            for (i, texel) in full.iter_mut().enumerate() {
                let (x, y) = (i as i32 % ni, i as i32 / ni);
                let at = CellCoord::new(
                    o.x + (x - o.x).rem_euclid(ni),
                    o.y + (y - o.y).rem_euclid(ni),
                );
                resting += usize::from(resting_cell(&p, mat[i], at, texel).is_some());
                let neighbours = [m(x - 1, y), m(x + 1, y), m(x, y - 1), m(x, y + 1)];
                *texel = phosphor_cell(&p, mat[i], neighbours, at, env[i], None, *texel);
            }
            let input = PhosphorInput {
                envelope: &env,
                material: &mat,
                ghost: None,
            };
            grid.update(input, &p);
            assert_eq!(
                bytemuck::cast_slice::<PhosphorTexel, u32>(grid.texels()),
                bytemuck::cast_slice::<PhosphorTexel, u32>(&full),
                "frame {f}"
            );
            let peak = |f: fn(&PhosphorTexel) -> f32| full.iter().map(f).fold(0.0, f32::max);
            let peak = peak(|t| t.green)
                .max(peak(|t| t.amber))
                .max(peak(|t| t.peak));
            assert_eq!(grid.peak().to_bits(), peak.to_bits());
        }
        let all = 90 * (n * n) as usize;
        assert!(
            resting > all / 10 && resting < all * 9 / 10,
            "{resting} of {all}"
        );
    }
}

/// `peak` is the exact max of green, amber and the strike brightness after
/// every update, `is_idle` says when a zero-envelope update can be skipped,
/// and an idle grid stays bit-for-bit unchanged under a zero envelope.
#[test]
fn peak_and_idle_track_the_texels() {
    for t in [tuning(), delayed()] {
        let with_amber = solver_run(60.0, 1.0, &t, true);
        let max = with_amber
            .texels()
            .iter()
            .fold(0.0f32, |m, x| m.max(x.green).max(x.amber).max(x.peak));
        assert!(max > 0.0);
        assert_eq!(with_amber.peak().to_bits(), max.to_bits());
        assert!(!with_amber.is_idle());
        let mut g = solver_run(60.0, 1.0, &t, false);
        // Run it out: once everything faded and locked, the grid is idle.
        let mat = g.texels().iter().map(|_| Cell::WATER).collect::<Vec<_>>();
        let p = params_with(
            &g,
            &t,
            &WaveTiming::default(),
            1.0 / 60.0,
            Vec2::ZERO,
            &[everywhere(1)],
        );
        for _ in 0..(4 * 60) {
            frame(&mut g, &mat, 0.0, &p);
        }
        assert!(g.is_idle(), "peak {}", g.peak());
        assert!(g.texels().iter().any(|x| x.ping == 1 && x.locked == 1));
        let before = g.clone();
        frame(&mut g, &mat, 0.0, &p);
        assert_eq!(
            bytemuck::cast_slice::<PhosphorTexel, u32>(g.texels()),
            bytemuck::cast_slice::<PhosphorTexel, u32>(before.texels())
        );
        g.clear();
        assert_eq!(g.peak(), 0.0);
        assert!(g.is_idle());
        assert!(g.texels().iter().all(|x| *x == PhosphorTexel::DARK));
    }
}

#[test]
fn clear_glow_keeps_the_locks() {
    let mut g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    let s = feed(
        &mut g,
        &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        &[everywhere(1)],
    );
    assert_eq!(s.locked, 1);
    assert!(g.peak() > 0.0);
    g.clear_glow();
    assert_eq!(g.peak(), 0.0);
    let s = texel(&g, 3, 3);
    assert_eq!((s.green, s.peak, s.ping, s.locked), (0.0, 0.0, 1, 1));
    // The reverb still cannot relight it.
    let s = feed(&mut g, &[2.0], &[everywhere(1)]);
    assert_eq!(s.green, 0.0);
}

/// The row-parallel update gives the same bits (and peak) as the serial one,
/// with every channel and the delayed reveal in play, in a window that is
/// not row-aligned with the rayon chunks.
#[test]
fn update_par_is_bit_identical() {
    for t in [tuning(), delayed()] {
        let n = 72u32;
        let world = scattered_world();
        let mut serial = PhosphorGrid::new(n, CellCoord::new(-30, 11));
        let mut par = serial.clone();
        let mat = materials(&serial, &world);
        let timing = WaveTiming::default();
        let fronts = [
            PingFront {
                id: 2,
                origin: Vec2::new(0.0, 40.0),
                front_m: 20.0,
            },
            everywhere(1),
        ];
        // Scattered ghost rocks; the window origin is odd in x, so the last
        // column falls outside the ghost window.
        let ghost_window = GhostWindow {
            origin: CellCoord::new(-15, 5),
            size: n / 2,
        };
        let (above, below) = ghost_slices(
            ghost_window.origin.0,
            n / 2,
            |g| (g.x * 7 + g.y * 3).rem_euclid(11) < 4,
            |g| (g.x * 5 - g.y * 2).rem_euclid(9) < 3,
        );
        let p = PhosphorParams::build(
            &t,
            &MaterialPalette::default(),
            &timing,
            &PhosphorFrame {
                dt: 1.0 / 60.0,
                substeps: 2,
                listener_pos: Vec2::new(3.0, 40.0),
                window_origin: serial.origin(),
                grid_size: n,
                pings: &fronts,
                ghost: Some(ghost_window),
            },
        );
        for f in 0..40u32 {
            let env: Vec<f32> = (0..n * n)
                .map(|i| {
                    ((i.wrapping_mul(2_654_435_761) ^ f.wrapping_mul(97)) % 1000) as f32 * 1e-3
                })
                .map(|v| if f % 3 == 0 { v } else { 0.0 })
                .collect();
            let input = PhosphorInput {
                envelope: &env,
                material: &mat,
                ghost: Some(GhostInput {
                    above: &above,
                    below: &below,
                }),
            };
            serial.update(input, &p);
            par.update_par(input, &p);
            assert_eq!(
                bytemuck::cast_slice::<PhosphorTexel, u32>(serial.texels()),
                bytemuck::cast_slice::<PhosphorTexel, u32>(par.texels()),
                "frame {f}"
            );
            assert_eq!(serial.peak().to_bits(), par.peak().to_bits());
            assert_eq!(serial.is_idle(), par.is_idle());
        }
        assert!(serial.peak() > 0.0);
        assert!(serial.texels().iter().any(|x| x.amber > 0.0));
    }
}

fn scattered_world() -> impl Fn(CellCoord) -> Cell {
    fixtures::scattered_rocks()
}

#[test]
fn window_origin_must_match() {
    let g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    let p = params_for(&g, &tuning(), &WaveTiming::default(), 0.1, Vec2::ZERO);
    let mut moved = g.clone();
    moved.scroll_to(CellCoord::new(1, 0));
    let mat = vec![Cell::WATER; 64];
    let r = std::panic::catch_unwind(move || frame(&mut moved, &mat, 0.0, &p));
    assert!(r.is_err());
}

#[test]
fn shipped_phosphor_ron_parses_and_matches_default() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/tuning/phosphor.ron"
    );
    let text = std::fs::read_to_string(path).expect("read phosphor.ron");
    let t: PhosphorTuning = ron::from_str(&text).expect("parse phosphor.ron");
    assert_eq!(t.validate(), Ok(()));
    assert_eq!(t, PhosphorTuning::default());
}
