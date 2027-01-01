use pinger_core::{MaterialId, TrenchPos};

use super::*;
use crate::graph::Chamber;

const SIDE: u32 = 256;
const DEPTH: f32 = 3000.0;
const CENTRE: f32 = 128.0;

/// A one-chamber "sector": two identical slices of rock with a round room
/// of `radius` metres carved in the middle; `wall` paints the room's walls,
/// `paint` may change any cell afterwards (world cell, cell).
fn room(
    radius: f32,
    wall: MaterialId,
    paint: impl Fn(i32, i32, Cell) -> Cell,
) -> TrenchSectorVolume {
    let mut v = TrenchSectorVolume::solid(SIDE, SIDE, 2, DEPTH);
    for s in 0..2 {
        for y in 0..SIDE as i32 {
            for x in 0..SIDE as i32 {
                let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5).distance(Vec2::splat(CENTRE));
                let cell = if d <= radius {
                    Cell::WATER
                } else if d <= radius + 3.0 {
                    Cell::solid(wall)
                } else {
                    Cell::solid(MaterialId::Rock)
                };
                v.set(x, y, s, paint(x, y, cell)).expect("inside");
            }
        }
    }
    v
}

fn graph(radius: f32) -> MacroGraph {
    MacroGraph {
        entry: 0,
        chambers: vec![Chamber {
            centre: TrenchPos::new(CENTRE, CENTRE, DEPTH),
            radius_m: radius,
            half_height_m: 20.0,
            room: crate::Room::Cavern,
        }],
        passages: Vec::new(),
    }
}

fn measure_one(v: &TrenchSectorVolume, radius: f32) -> ChamberReadability {
    let m = measure(
        &ReadabilityConfig::default(),
        &ReadabilityAcoustics::default(),
        &graph(radius),
        &[],
        v,
    );
    assert_eq!(m.chambers.len(), 1);
    m.chambers[0].clone()
}

#[test]
fn a_sealed_round_rock_room_is_fully_lit_but_rings() {
    let v = room(40.0, MaterialId::Rock, |_, _, c| c);
    let r = measure_one(&v, 40.0);
    // About the circumference of a 40 m circle, in 1 m cells.
    assert!((220..=340).contains(&r.wall_cells), "{r:?}");
    assert!(r.water_cells > 4000, "{r:?}");
    assert_eq!(r.coverage, 1.0, "{r:?}");
    assert_eq!(r.survey_coverage, 1.0, "{r:?}");
    assert!(r.sweep_coverage > 0.9, "{r:?}");
    assert_eq!((r.dead_zones, r.longest_dead_arc_m), (0, 0.0), "{r:?}");
    assert_eq!(r.depth_m, DEPTH);
    // Sealed and hard-walled, it rings: the echoes outweigh the direct
    // arrival, which the default threshold rejects (generated chambers leak
    // sound into their passages and over silt and stay below 0.9, Q99).
    assert!(r.clutter > 1.0 && r.clutter < 2.0, "{r:?}");
    assert_eq!(
        r.failure(&ReadabilityConfig::default()).map(|f| f.0),
        Some(ReadabilityFailure::Clutter)
    );
}

/// Water that the volume labels silt (as the wall ramp labels the water
/// just above a silt floor) is sampled as ramp water, which damps like the
/// water in front of rock (Q98): the ping crosses it and lights the walls
/// behind, as in a plain rock room. Before the fix it took silt's
/// absorption and left a 100 m dead zone.
#[test]
fn water_over_a_silt_floor_carries_the_ping() {
    let silt_water = Cell {
        material: MaterialId::Silt as u8,
        density: 48,
    };
    let v = room(40.0, MaterialId::Rock, |x, _, c| {
        if c == Cell::WATER && x as f32 > CENTRE + 12.0 {
            silt_water
        } else {
            c
        }
    });
    let r = measure_one(&v, 40.0);
    assert_eq!(r.coverage, 1.0, "{r:?}");
    assert_eq!((r.dead_zones, r.longest_dead_arc_m), (0, 0.0), "{r:?}");
    let cfg = ReadabilityConfig::default();
    assert!(r.failure(&cfg).is_none(), "{r:?}");
    // Exactly as if the volume had labelled that water rock.
    let rock_water = Cell {
        material: MaterialId::Rock as u8,
        ..silt_water
    };
    let rock = room(40.0, MaterialId::Rock, |x, _, c| {
        if c == Cell::WATER && x as f32 > CENTRE + 12.0 {
            rock_water
        } else {
            c
        }
    });
    assert_eq!(measure_one(&rock, 40.0), r);
}

/// The sampler's solid threshold is the solver's.
#[test]
fn the_sampler_and_the_solver_agree_on_solid() {
    assert_eq!(
        pinger_trench::window::SOLID_DENSITY_MIN,
        solid_density_min()
    );
}

#[test]
fn silt_walls_ring_less_than_rock_walls() {
    let rock = measure_one(&room(25.0, MaterialId::Rock, |_, _, c| c), 25.0);
    let silt = measure_one(&room(25.0, MaterialId::Silt, |_, _, c| c), 25.0);
    assert!(
        silt.clutter < 0.5 * rock.clutter,
        "silt {} rock {}",
        silt.clutter,
        rock.clutter
    );
    // Silt reflects 0.25: dimmer but still lit this close.
    assert!(silt.coverage > 0.9, "{silt:?}");
}

#[test]
fn a_solid_centre_moves_the_source_into_the_water() {
    // A 3 m pillar at the centre: the pings start next to it.
    let v = room(40.0, MaterialId::Rock, |x, y, c| {
        let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5).distance(Vec2::splat(CENTRE));
        if d < 3.0 {
            Cell::solid(MaterialId::Rock)
        } else {
            c
        }
    });
    let r = measure_one(&v, 40.0);
    assert!(r.water_cells > 4000, "{r:?}");
    assert!(r.coverage > 0.9, "{r:?}");
}

#[test]
fn chamber_view_matches_measure() {
    let v = room(30.0, MaterialId::Rock, |_, _, c| c);
    let cfg = ReadabilityConfig::default();
    let ac = ReadabilityAcoustics::default();
    let view = chamber_view(&cfg, &ac, &graph(30.0), &[], &v, 0);
    assert_eq!(view.metrics, measure_one(&v, 30.0));
    let len = (view.n * view.n) as usize;
    assert_eq!(view.cells.len(), len);
    assert_eq!(view.envelope.len(), len);
    let walls = view.walls.iter().filter(|w| **w != WallState::None).count();
    assert_eq!(walls as u32, view.metrics.wall_cells);
    assert_eq!(
        view.water.iter().filter(|w| **w).count() as u32,
        view.metrics.water_cells
    );
    let (sx, sy) = view.source;
    assert!(view.water[(sy * view.n + sx) as usize]);
    let world = CellCoord::new(view.origin.0.x + sx as i32, view.origin.0.y + sy as i32);
    assert_eq!(world, CellCoord::from_world(Vec2::splat(CENTRE)));
}

#[test]
fn result_does_not_depend_on_the_thread_count() {
    let silt_water = Cell {
        material: MaterialId::Silt as u8,
        density: 1,
    };
    let v = room(35.0, MaterialId::Rock, |x, y, c| {
        if c == Cell::WATER && (x + y) as f32 > 2.0 * CENTRE + 20.0 {
            silt_water
        } else {
            c
        }
    });
    let mut g = graph(35.0);
    g.chambers.push(Chamber {
        centre: TrenchPos::new(CENTRE + 5.0, CENTRE - 5.0, DEPTH + 2.5),
        radius_m: 20.0,
        half_height_m: 10.0,
        room: crate::Room::Cavern,
    });
    let cfg = ReadabilityConfig::default();
    let ac = ReadabilityAcoustics::default();
    let run = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("thread pool")
            .install(|| measure(&cfg, &ac, &g, &[], &v))
    };
    let one = run(1);
    assert_eq!(one.chambers.len(), 2);
    assert_eq!(one, run(4));
    assert_eq!(one, measure(&cfg, &ac, &g, &[], &v));
}

#[test]
fn disabled_measures_nothing() {
    let v = room(30.0, MaterialId::Rock, |_, _, c| c);
    let cfg = ReadabilityConfig {
        enabled: false,
        ..ReadabilityConfig::default()
    };
    let m = measure(
        &cfg,
        &ReadabilityAcoustics::default(),
        &graph(30.0),
        &[],
        &v,
    );
    assert!(m.chambers.is_empty());
    check(&cfg, &m).expect("nothing to reject");
}

#[test]
fn check_reports_the_first_failure() {
    let cfg = ReadabilityConfig::default();
    let good = ChamberReadability {
        chamber: 0,
        coverage: 1.0,
        clutter: 0.5,
        ..ChamberReadability::default()
    };
    let mut m = ReadabilityMetrics {
        chambers: vec![good.clone(), good.clone(), good.clone()],
    };
    m.chambers[1].chamber = 1;
    m.chambers[2].chamber = 2;
    check(&cfg, &m).expect("all good");
    m.chambers[2].dead_zones = cfg.max_dead_zones + 1;
    m.chambers[1].clutter = cfg.max_clutter * 2.0;
    assert_eq!(
        check(&cfg, &m),
        Err(GenError::Unreadable {
            chamber: 1,
            metric: ReadabilityFailure::Clutter,
            value: cfg.max_clutter * 2.0,
        })
    );
    m.chambers[1].coverage = cfg.min_coverage * 0.5;
    assert!(matches!(
        check(&cfg, &m),
        Err(GenError::Unreadable {
            chamber: 1,
            metric: ReadabilityFailure::Coverage,
            ..
        })
    ));
    m.chambers[1] = good.clone();
    m.chambers[1].chamber = 1;
    assert!(matches!(
        check(&cfg, &m),
        Err(GenError::Unreadable {
            chamber: 2,
            metric: ReadabilityFailure::DeadZones,
            ..
        })
    ));
    // NaN never passes.
    m.chambers[2] = ChamberReadability {
        chamber: 2,
        clutter: f32::NAN,
        ..good
    };
    assert!(check(&cfg, &m).is_err());
}

#[test]
fn shots_are_a_survey_ping_then_sweeps_clockwise_from_north() {
    let s = shots(&ReadabilityConfig::default());
    let kinds: Vec<ShotKind> = s.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        [
            ShotKind::Survey,
            ShotKind::Sweep,
            ShotKind::Sweep,
            ShotKind::Sweep,
            ShotKind::Sweep
        ]
    );
    let headings: Vec<Vec2> = s[1..].iter().map(|s| s.heading).collect();
    assert_eq!(headings, [Vec2::Y, Vec2::X, Vec2::NEG_Y, Vec2::NEG_X]);
    let six = shots(&ReadabilityConfig {
        sweep_headings: 6,
        ..ReadabilityConfig::default()
    });
    assert_eq!(six.len(), 7);
    assert!((six[2].heading - Vec2::new(60f32.to_radians().sin(), 0.5)).length() < 1e-6);
}

/// A rock baffle 12-17 m east of the centre, 64 m long, shadows the wall
/// behind it: a dead zone, and the seed is rejected.
#[test]
fn a_baffle_leaves_a_dead_zone_behind_it() {
    let v = room(40.0, MaterialId::Rock, |x, y, c| {
        let (dx, dy) = (x as f32 + 0.5 - CENTRE, y as f32 + 0.5 - CENTRE);
        if dx > 12.0 && dx < 17.0 && dy.abs() < 32.0 {
            Cell::solid(MaterialId::Rock)
        } else {
            c
        }
    });
    let r = measure_one(&v, 40.0);
    assert!(r.coverage < 0.85, "{r:?}");
    assert!(r.dead_zones >= 1, "{r:?}");
    assert!((30.0..100.0).contains(&r.longest_dead_arc_m), "{r:?}");
    assert!(r.failure(&ReadabilityConfig::default()).is_some());
}
