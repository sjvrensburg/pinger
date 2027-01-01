//! Q354: the Listener gets to where it is called. Its body, steered as the
//! game steers it, swims through generated caves to a point, and after a sub
//! under way, without wedging on rock.

use std::sync::atomic::{AtomicUsize, Ordering};

use pinger::ai::creature::{self, Body, Course};
use pinger::ai::{CreatureTuning, Species};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{DensityField, Seed, TrenchPos};
use pinger_fauna::nav::{Navigator, distance};
use pinger_fauna::{FaunaTuning, Intent};
use pinger_procgen::{GenConfig, GeneratedSector, generate};

/// Campaign seeds and sectors: of the 36 surveyed for Q354, those it stuck in
/// most, and one of each kind of trouble.
const SECTORS: [(u64, u32); 6] = [(10, 0), (10, 1), (9, 2), (6, 1), (3, 0), (1, 2)];
/// Less than a metre in this long, s, is stuck.
const STUCK_S: f32 = 8.0;
/// Near enough to have come, m.
const THERE_M: f32 = 10.0;

fn between(a: TrenchPos, b: TrenchPos, f: f32) -> TrenchPos {
    TrenchPos::new(
        a.x + (b.x - a.x) * f,
        a.y + (b.y - a.y) * f,
        a.z + (b.z - a.z) * f,
    )
}

/// Swim from `from` after `target` (by seconds): where it stuck, if it did.
fn stuck(
    sector: &GeneratedSector,
    from: TrenchPos,
    target: &dyn Fn(f32) -> TrenchPos,
) -> Option<TrenchPos> {
    let brain = FaunaTuning::default().listener.brain;
    let body_t = *CreatureTuning::default().body(Species::Listener);
    let graph = sector.nav.listener_nav_graph();
    let field = &sector.volume;
    let dt = (1.0 / FIXED_TICK_HZ) as f32;
    let (mut nav, mut course) = (Navigator::default(), Course::default());
    let mut body = Body::at(from);
    let (mut mark, mut since) = (from, 0.0);
    for tick in 0..(300.0 / dt) as u32 {
        let to = target(tick as f32 * dt);
        let way = nav.steer(&graph, body.pos, to, brain.arrive_radius_m);
        if way.arrived || distance(body.pos, to) < THERE_M {
            return None;
        }
        let intent = Intent {
            waypoint: way.waypoint,
            speed_mps: brain.hunt_speed_mps,
            depth_target_m: way.waypoint.map(|w| w.z),
            ..Intent::HOLD
        };
        let intent = course.follow(&intent, Some(to), body.pos, body_t.extent(), field);
        creature::steer(&mut body, &intent, &body_t, field, dt);
        since += dt;
        if distance(body.pos, mark) > 1.0 {
            (mark, since) = (body.pos, 0.0);
        } else if since > STUCK_S {
            return Some(body.pos);
        }
    }
    Some(body.pos)
}

/// How many trips were made in a sector, and how many of them stuck.
fn trips(seed: u64, index: u32) -> (usize, usize) {
    let config = GenConfig::default().for_sector(Seed(seed), index);
    let sector = generate(Seed(seed), index, &config).expect("a sector");
    let graph = sector.nav.listener_nav_graph();
    let extent = CreatureTuning::default().body(Species::Listener).extent();
    let field = &sector.volume;
    // In the middle of the ways it may use, and 5 m to the side.
    let (mut middle, mut spots) = (Vec::new(), Vec::new());
    for path in &sector.carving.paths {
        if sector.nav.listener_excluded.contains(&path.passage) {
            continue;
        }
        for w in path.points.windows(2) {
            let m = between(w[0], w[1], 0.5);
            middle.push(m);
            let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
            let len = dx.hypot(dy).max(1e-3);
            for side in [0.0, 5.0, -5.0] {
                let p = TrenchPos::new(m.x - dy / len * side, m.y + dx / len * side, m.z);
                if !field.is_solid(p) {
                    spots.push(p);
                }
            }
        }
    }
    let (mut made, mut bad) = (0, 0);
    for (a, &from) in spots.iter().enumerate().step_by(4) {
        let to = spots[(a * 7 + 91) % spots.len()];
        if creature::obstruction(field, from, extent).is_some()
            || !(30.0..250.0).contains(&distance(from, to))
            || graph.path_toward(from, to).is_none()
        {
            continue;
        }
        // A sub that goes along a passage at 1.5 m/s, and stops at its end.
        let line = &middle[(a * 7 + 91) % spots.len() * middle.len() / spots.len()..];
        let under_way = |t: f32| {
            let mut left = t * 1.5;
            for w in line.windows(2).take(5) {
                let d = distance(w[0], w[1]);
                if d > 60.0 {
                    return w[0];
                }
                if left < d {
                    return between(w[0], w[1], left / d);
                }
                left -= d;
            }
            line[line.len().min(6) - 1]
        };
        let still = |_: f32| to;
        for target in [&still as &dyn Fn(f32) -> TrenchPos, &under_way] {
            if graph.path_toward(from, target(0.0)).is_none() {
                continue;
            }
            made += 1;
            if let Some(at) = stuck(&sector, from, target) {
                bad += 1;
                println!("{seed}/{index}: from {from:?} to {to:?}, stuck at {at:?}");
            }
        }
    }
    println!("{seed}/{index}: {bad} of {made} stuck");
    (made, bad)
}

/// One trip in four wedged before Q354. (Of 4,604 surveyed after it, one did.)
#[test]
fn the_listener_gets_to_where_it_is_called() {
    let next = AtomicUsize::new(0);
    let sums: Vec<(usize, usize)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..3)
            .map(|_| {
                scope.spawn(|| {
                    let mut sum = (0, 0);
                    while let Some(&(seed, index)) =
                        SECTORS.get(next.fetch_add(1, Ordering::Relaxed))
                    {
                        let (made, bad) = trips(seed, index);
                        sum = (sum.0 + made, sum.1 + bad);
                    }
                    sum
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().expect("trips"))
            .collect()
    });
    let (made, bad) = sums.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    assert!(made > 100, "only {made} trips");
    assert!(bad * 100 <= made, "{bad} of {made} trips stuck");
}
