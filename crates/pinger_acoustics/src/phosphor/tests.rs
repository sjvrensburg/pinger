use super::*;
use crate::fdtd::FdtdParams;
use crate::fixtures;
use crate::gpu::GpuEmitter;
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

/// Parameters for a frame of `dt` seconds at the default palette.
fn params_for(
    grid: &PhosphorGrid,
    tuning: &PhosphorTuning,
    timing: &WaveTiming,
    dt: f32,
    listener: Vec2,
) -> PhosphorParams {
    PhosphorParams::build(
        tuning,
        &MaterialPalette::default(),
        timing,
        dt,
        listener,
        grid.origin(),
        grid.n(),
    )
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

// ---------------------------------------------------------------------------
// Layouts and tunables
// ---------------------------------------------------------------------------

#[test]
fn phosphor_layouts_match_wgsl() {
    assert_eq!(size_of::<PhosphorSlot>(), 16);
    assert_eq!(offset_of!(PhosphorSlot, reflection), 0);
    assert_eq!(offset_of!(PhosphorSlot, edge_gain), 4);
    assert_eq!(offset_of!(PhosphorSlot, decay_green), 8);
    assert_eq!(offset_of!(PhosphorSlot, decay_amber), 12);

    assert_eq!(size_of::<PhosphorParams>(), 176);
    assert_eq!(size_of::<PhosphorParams>() % 16, 0);
    assert_eq!(offset_of!(PhosphorParams, slots), 0);
    assert_eq!(offset_of!(PhosphorParams, listener_pos), 128);
    assert_eq!(offset_of!(PhosphorParams, window_origin), 136);
    assert_eq!(offset_of!(PhosphorParams, grid_size), 144);
    assert_eq!(offset_of!(PhosphorParams, solid_density_min), 148);
    assert_eq!(offset_of!(PhosphorParams, water_gain), 152);
    assert_eq!(offset_of!(PhosphorParams, amber_gain), 156);
    assert_eq!(offset_of!(PhosphorParams, dt), 160);
    assert_eq!(offset_of!(PhosphorParams, sound_speed_mps), 164);
    assert_eq!(offset_of!(PhosphorParams, echo_delayed_reveal), 168);
    assert_eq!(offset_of!(PhosphorParams, _pad), 172);

    assert_eq!(size_of::<PhosphorTexel>(), 16);
    assert_eq!(offset_of!(PhosphorTexel, green), 0);
    assert_eq!(offset_of!(PhosphorTexel, amber), 4);
    assert_eq!(offset_of!(PhosphorTexel, pending), 8);
    assert_eq!(offset_of!(PhosphorTexel, reveal_in), 12);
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
            amber_gain: f32::INFINITY,
            ..tuning()
        },
        PhosphorTuning {
            green_decay_per_s: 0.0,
            ..tuning()
        },
        PhosphorTuning {
            amber_decay_per_s: 1.5,
            ..tuning()
        },
    ];
    for t in bad {
        assert!(t.validate().is_err(), "{t:?}");
    }
    let no_fade = PhosphorTuning {
        green_decay_per_s: 1.0,
        ..tuning()
    };
    assert_eq!(no_fade.validate(), Ok(()));
}

#[test]
fn build_fills_slots_from_palette_and_pads() {
    let pal = MaterialPalette::default();
    let t = tuning();
    let p = PhosphorParams::build(
        &t,
        &pal,
        &WaveTiming::default(),
        0.25,
        Vec2::new(1.0, 2.0),
        CellCoord::new(-5, 7),
        32,
    );
    for id in MaterialId::ALL {
        let s = p.slots[id as usize];
        let m = pal.get(id);
        assert_eq!(s.reflection, m.reflection);
        assert_eq!(s.edge_gain, t.edge_gain * m.reflection);
        assert_eq!(
            s.decay_green,
            frame_decay(t.green_decay_per_s, 0.25, m.phosphor_hold)
        );
        assert_eq!(
            s.decay_amber,
            frame_decay(t.amber_decay_per_s, 0.25, m.phosphor_hold)
        );
    }
    for slot in MaterialId::COUNT..PALETTE_SLOTS {
        assert_eq!(p.slots[slot], PhosphorSlot::default());
    }
    assert_eq!(p.window_origin, IVec2::new(-5, 7));
    assert_eq!(p.grid_size, 32);
    assert_eq!(p.solid_density_min, 128);
    assert_eq!(p.sound_speed_mps, 90.0);
    assert_eq!(p.echo_delayed_reveal, 0);
    assert_eq!(bytemuck::bytes_of(&p).len(), 176);
}

// ---------------------------------------------------------------------------
// Deterministic power
// ---------------------------------------------------------------------------

#[test]
fn deterministic_log_and_exp_match_std() {
    for i in 1..=400 {
        let x = f64::from(i) * 0.0123;
        assert_relative_eq!(ln_det(x), x.ln(), max_relative = 1e-14, epsilon = 1e-15);
        let y = -f64::from(i) * 0.087;
        assert_relative_eq!(exp_det(y), y.exp(), max_relative = 1e-14);
        assert_relative_eq!(exp_det(-y), (-y).exp(), max_relative = 1e-14);
    }
    assert_eq!(ln_det(1.0), 0.0);
    assert_eq!(exp_det(0.0), 1.0);
    assert_eq!(exp_det(-1000.0), 0.0);
}

#[test]
fn frame_decay_matches_pow_and_handles_limits() {
    for decay in [0.05f32, 0.2, 0.5, 0.9, 0.999, 1.0] {
        for dt in [1.0f32 / 144.0, 1.0 / 30.0, 0.5, 2.0, 10.0] {
            for hold in [0.6f32, 1.0, 1.8] {
                let want = f64::from(decay).powf(f64::from(dt) / f64::from(hold)) as f32;
                let got = frame_decay(decay, dt, hold);
                assert_relative_eq!(got, want, max_relative = 2.0 * f32::EPSILON);
            }
        }
    }
    assert_eq!(frame_decay(0.5, 0.1, 0.0), 0.0);
    assert_eq!(frame_decay(0.5, 0.1, -1.0), 0.0);
    assert_eq!(frame_decay(0.5, 0.0, 1.0), 1.0);
    assert_eq!(frame_decay(1.0, 0.1, 1.0), 1.0);
    assert_eq!(frame_decay(0.0, 0.1, 1.0), 0.0);
}

// ---------------------------------------------------------------------------
// Frame-rate independence
// ---------------------------------------------------------------------------

/// Green at `at` two seconds after a one-frame strike, at `fps`.
fn after_strike(fps: f32, at: CellCoord, world: &impl Fn(CellCoord) -> Cell) -> f32 {
    let mut g = PhosphorGrid::new(16, CellCoord::new(0, 0));
    let mat = materials(&g, world);
    let dt = 1.0 / fps;
    let p = params_for(&g, &tuning(), &WaveTiming::default(), dt, Vec2::ZERO);
    frame(&mut g, &mat, 1.0, &p);
    for _ in 0..(2.0 * fps).round() as u32 {
        frame(&mut g, &mat, 0.0, &p);
    }
    g.green_at(at)
}

#[test]
fn decay_is_per_second_not_per_frame() {
    let world = block(&[(8, 9, MaterialId::Metal)]);
    let pal = MaterialPalette::default();
    let t = tuning();
    // Open water and an edge cell next to metal.
    for (at, gain, hold) in [
        (CellCoord::new(2, 2), t.water_gain, 1.0),
        (
            CellCoord::new(8, 8),
            t.edge_gain * pal.get(MaterialId::Metal).reflection,
            pal.get(MaterialId::Metal).phosphor_hold,
        ),
    ] {
        let slow = after_strike(30.0, at, &world);
        let fast = after_strike(144.0, at, &world);
        assert!(slow > 0.0);
        assert_relative_eq!(slow, fast, max_relative = 0.02);
        // Both match the continuous decay law closely.
        let want = gain * t.green_decay_per_s.powf(2.0 / hold);
        assert_relative_eq!(slow, want, max_relative = 1e-4);
        assert_relative_eq!(fast, want, max_relative = 1e-4);
    }
}

fn ricker(t: f32, fp: f32, delay: f32) -> f32 {
    let a = (std::f32::consts::PI * fp * (t - delay)).powi(2);
    (1.0 - 2.0 * a) * (-a).exp()
}

/// A Ricker ping in a rock box with a metal block and a silt patch, displayed
/// at `fps` for `seconds`; returns the phosphor (optionally with a ghost input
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
    let ghost_buf: Vec<f32> = (0..64 * 64).map(|i| ((i % 7) as f32) * 0.1).collect();
    let dt = 1.0 / fps;
    let mut acc = 0.0;
    let mut substep = 0u32;
    for f in 0..(seconds * fps).round() as u32 {
        wave.begin_frame();
        for _ in 0..timing.substeps_for_frame(dt, &mut acc) {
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
        let p = PhosphorParams::build(
            tuning,
            &palette,
            &timing,
            dt,
            listener,
            wave.origin(),
            wave.n(),
        );
        // Ghost input only for the first few frames, so amber decays afterwards.
        let g = (ghost && f < 5).then_some(ghost_buf.as_slice());
        phos.update_from_wave(&wave, g, &p);
    }
    phos
}

fn total_green(g: &PhosphorGrid) -> f64 {
    g.texels().iter().map(|t| f64::from(t.green)).sum()
}

#[test]
fn solver_driven_brightness_matches_at_30_and_144_fps() {
    let slow = solver_run(30.0, 2.0, &tuning(), false);
    let fast = solver_run(144.0, 2.0, &tuning(), false);
    let (a, b) = (total_green(&slow), total_green(&fast));
    assert!(a > 1.0, "the ping lit the scope: {a}");
    assert_relative_eq!(a, b, max_relative = 0.02);
    // Walls glow brighter than the water they border.
    let wall_edge = slow.green_at(CellCoord::new(-21, 0));
    let open = slow.green_at(CellCoord::new(0, 12));
    assert!(wall_edge > open, "{wall_edge} vs {open}");
}

// ---------------------------------------------------------------------------
// Materials and the near-wall rule
// ---------------------------------------------------------------------------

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
    let threshold = 0.05;
    let mut dark_at = [None; 3];
    let mut ratio_1s = [0.0f32; 3];
    for f in 1..=(30 * 60) {
        frame(&mut g, &mat, 0.0, &p);
        for (k, e) in edges.iter().enumerate() {
            let v = g.green_at(*e);
            if f == 60 {
                ratio_1s[k] = v / peak[k];
            }
            if dark_at[k].is_none() && v < threshold {
                dark_at[k] = Some(f);
            }
        }
    }
    let dark_at = dark_at.map(|d| d.expect("every glow fades within 30 s"));
    assert!(
        dark_at[0] > dark_at[1] && dark_at[1] > dark_at[2],
        "frames until dark (metal, rock, silt): {dark_at:?}"
    );
    assert!(
        ratio_1s[0] > ratio_1s[1] && ratio_1s[1] > ratio_1s[2],
        "share left after 1 s (metal, rock, silt): {ratio_1s:?}"
    );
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
    assert_eq!(g.green_at(edge), env * metal.edge_gain);
    assert_eq!(g.green_at(edge), env * (3.0 * 0.98));
    // Open water far from walls, and a sub-threshold rock cell: water gain.
    let far = CellCoord::new(2, 12);
    assert_eq!(g.green_at(far), env * 0.35);
    assert_eq!(g.green_at(CellCoord::new(3, 3)), env * 0.35);
    // Solid cells show nothing.
    for c in [(7, 8), (9, 8), (8, 9)] {
        assert_eq!(
            g.texel_at(CellCoord::new(c.0, c.1)),
            Some(PhosphorTexel::DARK)
        );
    }

    // The decay follows the same choice: metal at the edge, water far away,
    // rock's hold for the low-density rock cell.
    let before = [
        g.green_at(edge),
        g.green_at(far),
        g.green_at(CellCoord::new(3, 3)),
    ];
    frame(&mut g, &mat, 0.0, &p);
    assert_eq!(g.green_at(edge), before[0] * metal.decay_green);
    assert_eq!(
        g.green_at(far),
        before[1] * p.slots[MaterialId::Water as usize].decay_green
    );
    assert_eq!(
        g.green_at(CellCoord::new(3, 3)),
        before[2] * p.slots[MaterialId::Rock as usize].decay_green
    );

    // Ties go to the first neighbour in W, E, S, N order; padding slots never win.
    let rock = Cell::solid(MaterialId::Rock);
    let silt = Cell::solid(MaterialId::Silt);
    assert_eq!(edge_slot(&p, [silt, rock, rock, Cell::WATER]), Some(1));
    assert_eq!(edge_slot(&p, [Cell::WATER; 4]), None);
    let junk = Cell {
        material: 6,
        density: 255,
    };
    assert_eq!(
        edge_slot(&p, [junk, Cell::WATER, Cell::WATER, Cell::WATER]),
        Some(6)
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
    assert_eq!(g.green_at(CellCoord::new(4, 4)), 0.0);
}

#[test]
fn amber_has_its_own_gain_and_decay() {
    let t = PhosphorTuning {
        amber_gain: 2.0,
        echo_delayed_reveal: true,
        ..tuning()
    };
    let mut g = PhosphorGrid::new(8, CellCoord::new(0, 0));
    let mat = vec![Cell::WATER; 64];
    let env = vec![0.0; 64];
    let mut ghost = vec![0.0; 64];
    let at = CellCoord::new(3, 5);
    ghost[at.toroidal_index(8)] = 0.5;
    let dt = 1.0 / 60.0;
    let p = params_for(&g, &t, &WaveTiming::default(), dt, Vec2::ZERO);
    let input = |ghost| PhosphorInput {
        envelope: &env,
        material: &mat,
        ghost,
    };
    g.update(input(Some(&ghost)), &p);
    assert_eq!(g.amber_at(at), 1.0);
    assert_eq!(g.green_at(at), 0.0);
    for _ in 0..60 {
        g.update(input(None), &p);
    }
    // One second later: amber_decay_per_s left (water hold 1).
    assert_relative_eq!(g.amber_at(at), t.amber_decay_per_s, max_relative = 1e-4);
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
            assert!(open > 0.0, "open water lit at {elapsed}");
            if elapsed < delay - 1e-4 {
                assert_eq!(edge, 0.0, "edge dark before the echo ({elapsed} < {delay})");
            }
            if elapsed >= delay + dt {
                assert!(edge > 0.0, "edge lit after the echo ({elapsed} >= {delay})");
            }
            if revealed.is_none() && edge > 0.0 {
                revealed = Some((elapsed, edge));
            }
        }
        // The echo shows at full strength when it arrives, then fades.
        let (when, bright) = revealed.expect("revealed");
        assert!(
            when >= delay - 1e-4 && when < delay + dt,
            "{when} vs {delay}"
        );
        assert_eq!(bright, 3.0 * 0.92);
    }
}

#[test]
fn without_the_flag_walls_light_at_once() {
    let (series, _) = delayed_strike(&tuning(), 90.0);
    assert_eq!(series[0].1, 3.0 * 0.92);
    assert!(series.iter().all(|s| s.1 > 0.0));
}

#[test]
fn a_stronger_strike_restarts_the_countdown_and_turning_off_flushes() {
    let mut g = PhosphorGrid::new(16, CellCoord::new(0, 0));
    let mat = materials(&g, &fixtures::straight_wall(10, MaterialId::Rock));
    let edge = CellCoord::new(9, 4);
    let listener = Vec2::new(0.0, 4.5);
    let timing = WaveTiming::default();
    let dt = 0.05;
    let on = params_for(&g, &delayed(), &timing, dt, listener);
    let delay = echo_delay(&on, edge);
    frame(&mut g, &mat, 0.2, &on);
    let t0 = g.texel_at(edge).expect("inside");
    assert_eq!(t0.green, 0.0);
    assert_eq!(t0.pending, 0.2 * on.slots[1].edge_gain);
    assert_eq!(t0.reveal_in, delay);
    frame(&mut g, &mat, 0.0, &on);
    assert_eq!(g.texel_at(edge).expect("inside").reveal_in, delay - dt);
    // A stronger strike raises pending and restarts the countdown.
    frame(&mut g, &mat, 0.5, &on);
    let t2 = g.texel_at(edge).expect("inside");
    assert_eq!(t2.pending, 0.5 * on.slots[1].edge_gain);
    assert_eq!(t2.reveal_in, delay);
    // A weaker one does not.
    frame(&mut g, &mat, 0.1, &on);
    let t3 = g.texel_at(edge).expect("inside");
    assert_eq!(t3.pending, t2.pending);
    assert_eq!(t3.reveal_in, delay - dt);
    // Flag off: the pending echo shows at once.
    let off = params_for(&g, &tuning(), &timing, dt, listener);
    frame(&mut g, &mat, 0.0, &off);
    let t4 = g.texel_at(edge).expect("inside");
    assert_eq!(t4.green, t2.pending);
    assert_eq!((t4.pending, t4.reveal_in), (0.0, 0.0));
}

// ---------------------------------------------------------------------------
// Scrolling and determinism
// ---------------------------------------------------------------------------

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
    assert!(a.texels().iter().any(|t| t.pending > 0.0));
}

/// `peak` is the exact max of green, amber and pending after every update,
/// and a dark grid stays bit-for-bit dark under a zero envelope (so callers
/// may skip that update).
#[test]
fn peak_tracks_the_brightest_texel() {
    for t in [tuning(), delayed()] {
        let mut g = solver_run(60.0, 1.0, &t, true);
        let max = g
            .texels()
            .iter()
            .fold(0.0f32, |m, x| m.max(x.green).max(x.amber).max(x.pending));
        assert!(max > 0.0);
        assert_eq!(g.peak().to_bits(), max.to_bits());
        g.clear();
        assert_eq!(g.peak(), 0.0);
        let mat = materials(
            &g,
            &fixtures::closed_box(
                CellCoord::new(4, 4),
                CellCoord::new(20, 20),
                MaterialId::Metal,
            ),
        );
        let p = params_for(&g, &t, &WaveTiming::default(), 1.0 / 60.0, Vec2::ZERO);
        frame(&mut g, &mat, 0.0, &p);
        assert_eq!(g.peak(), 0.0);
        assert!(
            bytemuck::cast_slice::<PhosphorTexel, u32>(g.texels())
                .iter()
                .all(|&b| b == 0)
        );
    }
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
        let p = params_for(&serial, &t, &timing, 1.0 / 60.0, Vec2::new(3.0, 40.0));
        for f in 0..40u32 {
            let env: Vec<f32> = (0..n * n)
                .map(|i| {
                    ((i.wrapping_mul(2_654_435_761) ^ f.wrapping_mul(97)) % 1000) as f32 * 1e-3
                })
                .map(|v| if f % 3 == 0 { v } else { 0.0 })
                .collect();
            let ghost: Vec<f32> = (0..n * n).map(|i| ((i + f) % 11) as f32 * 0.01).collect();
            let input = PhosphorInput {
                envelope: &env,
                material: &mat,
                ghost: (f < 10).then_some(ghost.as_slice()),
            };
            serial.update(input, &p);
            par.update_par(input, &p);
            assert_eq!(
                bytemuck::cast_slice::<PhosphorTexel, u32>(serial.texels()),
                bytemuck::cast_slice::<PhosphorTexel, u32>(par.texels()),
                "frame {f}"
            );
            assert_eq!(serial.peak().to_bits(), par.peak().to_bits());
        }
        assert!(serial.peak() > 0.0);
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
