//! Q353: the clefts. Most of the way has one in reach, the sub fits into every
//! one to its end, the Listener into none, each is blind, and they change
//! nothing but the rock they are cut from.

use glam::Vec2;
use pinger_core::{DensityField, Seed, TrenchPos};
use pinger_procgen::{
    Carving, Cleft, GenConfig, MacroGraph, PassagePath, PassageWidth, build_graph, carve,
    path_clearance, stage_seed,
};
use pinger_trench::TrenchSectorVolume;

/// The Listener's body to the rock (`creatures.ron`), metres: to each side
/// along x and y, and up and down.
const BODY_M: (f32, f32) = (6.0, 3.0);
/// Half its length and the sub's half beam: how far past its centre it bites.
const JAW_M: f32 = 16.5;
/// The sub's beam, and room to steer it, metres.
const SUB_M: f32 = 3.0 + 2.0;

struct Cave {
    label: String,
    graph: MacroGraph,
    volume: TrenchSectorVolume,
    carving: Carving,
}

/// Two caves of every character.
fn caves(change: impl Fn(&mut GenConfig)) -> Vec<Cave> {
    let base = GenConfig::default();
    let mut out = Vec::new();
    for character in &base.characters {
        let mut cfg = base.with_character(character);
        change(&mut cfg);
        cfg.validate().expect("config");
        for seed in 0..2 {
            let Ok(graph) = build_graph(stage_seed(Seed(seed), 0, "graph"), &cfg) else {
                continue;
            };
            let (volume, carving, _) =
                carve(stage_seed(Seed(seed), 0, "carve"), &cfg, &graph).expect("carve");
            out.push(Cave {
                label: format!("{} {seed}", character.name),
                graph,
                volume,
                carving,
            });
        }
    }
    assert!(out.len() >= 6, "only {} caves", out.len());
    out
}

fn distance(a: TrenchPos, b: TrenchPos) -> f32 {
    (a.x - b.x).hypot(a.y - b.y).hypot(a.z - b.z)
}

fn between(a: TrenchPos, b: TrenchPos, t: f32) -> TrenchPos {
    TrenchPos::new(
        a.x + (b.x - a.x) * t,
        a.y + (b.y - a.y) * t,
        a.z + (b.z - a.z) * t,
    )
}

fn leg(a: TrenchPos, b: TrenchPos) -> PassagePath {
    PassagePath {
        passage: 0,
        points: vec![a, b],
        radii_m: vec![0.0, 0.0],
    }
}

fn body_fits(v: &TrenchSectorVolume, p: TrenchPos) -> bool {
    let (side, up) = BODY_M;
    [
        (0.0, 0.0, 0.0),
        (side, 0.0, 0.0),
        (-side, 0.0, 0.0),
        (0.0, side, 0.0),
        (0.0, -side, 0.0),
        (0.0, 0.0, up),
        (0.0, 0.0, -up),
    ]
    .iter()
    .all(|&(x, y, z)| !v.is_solid(TrenchPos::new(p.x + x, p.y + y, p.z + z)))
}

/// Points all over the crack from `from_m` behind its mouth to its end.
fn inside(c: &Cleft, from_m: f32) -> Vec<TrenchPos> {
    let mut out = Vec::new();
    let mut behind = 0.0;
    for (a, b) in [(c.mouth, c.elbow), (c.elbow, c.end)] {
        let length = distance(a, b);
        let along = Vec2::new(b.x - a.x, b.y - a.y) / length;
        for k in 0..=length as u32 {
            if behind + (k as f32) < from_m {
                continue;
            }
            let p = between(a, b, k as f32 / length);
            for side in -3..=3 {
                for dz in -7..=7 {
                    let off = along.perp() * side as f32;
                    out.push(TrenchPos::new(p.x + off.x, p.y + off.y, p.z + dz as f32));
                }
            }
        }
        behind += length;
    }
    out
}

/// Points within `reach_m` of `p` over the ground and 5 m up or down.
fn around(p: TrenchPos, reach_m: f32) -> Vec<TrenchPos> {
    let n = reach_m as i32;
    let mut out = Vec::new();
    for dz in -5..=5 {
        for dy in -n..=n {
            for dx in -n..=n {
                if (dx as f32).hypot(dy as f32) <= reach_m {
                    out.push(TrenchPos::new(
                        p.x + dx as f32,
                        p.y + dy as f32,
                        p.z + dz as f32,
                    ));
                }
            }
        }
    }
    out
}

fn open_line(v: &TrenchSectorVolume, a: TrenchPos, b: TrenchPos) -> bool {
    let n = distance(a, b).ceil().max(1.0) as u32;
    (0..=n).all(|i| !v.is_solid(between(a, b, i as f32 / n as f32)))
}

#[test]
fn the_sub_fits_to_the_end_and_the_listener_does_not() {
    for cave in caves(|_| ()) {
        let v = &cave.volume;
        for (i, c) in cave.carving.clefts.iter().enumerate() {
            let name = format!("{}: cleft {i} {c:?}", cave.label);
            let level = TrenchPos::new(c.root.x, c.root.y, c.mouth.z);
            for (a, b) in [(level, c.mouth), (c.mouth, c.elbow), (c.elbow, c.end)] {
                let room = path_clearance(v, &leg(a, b), 1.0);
                assert!(room.horizontal_m >= SUB_M, "{name}: {room:?}");
                assert!(room.vertical_m >= SUB_M, "{name}: {room:?}");
            }
            let bend_m = distance(c.mouth, c.elbow);
            let past = inside(c, bend_m).into_iter().find(|&p| body_fits(v, p));
            assert_eq!(past, None, "{name}: the Listener fits past the bend");
            // Wherever it can be, it has no bite at the end.
            let bites = around(c.end, JAW_M)
                .into_iter()
                .find(|&p| body_fits(v, p) && open_line(v, p, c.end));
            assert_eq!(bites, None, "{name}: bitten at its end");
        }
    }
}

/// The lead's "one within about 40 m of most of the route" (Q353).
#[test]
fn most_of_the_way_has_a_cleft_or_a_squeeze_in_reach() {
    let reach_m = GenConfig::default().clefts.reach_m;
    let (mut near, mut all) = (0, 0);
    for cave in caves(|_| ()) {
        let squeeze =
            |path: &PassagePath| cave.graph.passages[path.passage].width == PassageWidth::Squeeze;
        let mut mouths: Vec<TrenchPos> = cave.carving.clefts.iter().map(|c| c.mouth).collect();
        for path in cave.carving.paths.iter().filter(|p| squeeze(p)) {
            let p = &cave.graph.passages[path.passage];
            mouths.extend([p.a, p.b]);
        }
        let (mut here, mut of) = (0, 0);
        for path in cave.carving.paths.iter().filter(|p| !squeeze(p)) {
            for w in path.points.windows(2) {
                let n = (distance(w[0], w[1]) / 5.0).ceil().max(1.0) as u32;
                for k in 0..n {
                    let p = between(w[0], w[1], k as f32 / n as f32);
                    of += 1;
                    here += u32::from(mouths.iter().any(|&m| distance(p, m) <= reach_m));
                }
            }
        }
        println!(
            "{}: {} clefts, {} % of the way within {reach_m} m",
            cave.label,
            cave.carving.clefts.len(),
            100 * here / of
        );
        assert!(here * 10 >= of * 6, "{}: {here} of {of} points", cave.label);
        near += here;
        all += of;
    }
    assert!(near * 10 >= all * 8, "{near} of {all} points of the way");
}

/// Every cleft is blind, and rock is all that is different with them.
#[test]
fn clefts_are_cut_from_solid_rock_and_change_nothing_else() {
    let with = caves(|_| ());
    let without = caves(|cfg| cfg.clefts.max = 0);
    assert_eq!(with.len(), without.len());
    for (a, b) in with.iter().zip(&without) {
        assert!(b.carving.clefts.is_empty());
        assert_eq!(a.carving.paths, b.carving.paths);
        assert_eq!(a.carving.spurs, b.carving.spurs);
        for (i, c) in a.carving.clefts.iter().enumerate() {
            // Past the wall, every metre of it was rock.
            let was = |p: &TrenchPos| b.volume.is_solid(*p);
            assert!(
                inside(c, c.radius_m + 6.0).iter().all(was),
                "{}: cleft {i} breaks into something",
                a.label
            );
        }
        let (w, h) = (a.volume.width() as i32, a.volume.height() as i32);
        for s in 0..a.volume.slice_count() as i32 {
            for y in 0..h {
                for x in 0..w {
                    let (new, old) = (a.volume.get(x, y, s), b.volume.get(x, y, s));
                    assert!(new.density <= old.density, "rock grew at {x} {y} {s}");
                }
            }
        }
    }
}
