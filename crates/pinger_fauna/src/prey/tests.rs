use super::*;
use crate::nav::{DepthBand, EdgeKind, NodeKind};
use pinger_core::{Band, EmissionKind};
use rand_chacha::rand_core::SeedableRng;

const DT: f32 = 1.0 / 60.0;
const Z: f32 = 3050.0;

/// Four nodes on a line in open water: 0 (0,0), 1 (50,0), 2 (100,0), 3 (150,0).
fn line_nav() -> NavGraph {
    let mut g = NavGraph::new(&[]);
    for (i, x) in [0.0, 50.0, 100.0, 150.0].into_iter().enumerate() {
        g.add_node(
            format!("n{i}"),
            TrenchPos::new(x, 0.0, Z),
            DepthBand::new(3000.0, 3100.0),
            NodeKind::Chamber,
        );
    }
    for (a, b) in [(0, 1), (1, 2), (2, 3)] {
        g.add_edge(NodeId(a), NodeId(b), EdgeKind::Tunnel)
            .expect("edge");
    }
    g
}

fn presence_from(at: TrenchPos, snr_db: f32, t: f64) -> Heard {
    Heard {
        emission_kind: EmissionKind::ListenerPresence,
        band: Band::Low,
        origin_estimate: at,
        sigma_m: 5.0,
        level_db: 66.0 + snr_db,
        snr_db,
        t_arrival_s: t,
        duration_s: DT,
    }
}

struct Sim {
    brain: PreyBrain,
    pos: TrenchPos,
    nav: NavGraph,
    tuning: PreyBrainTuning,
    tick: u64,
    rng: ChaCha8Rng,
}

impl Sim {
    fn new(route: &[u32], pos: TrenchPos) -> Self {
        let territory = Territory {
            home: pos,
            patrol: route.iter().map(|&i| NodeId(i)).collect(),
        };
        Self {
            brain: PreyBrain::new(territory),
            pos,
            nav: line_nav(),
            tuning: PreyBrainTuning::default(),
            tick: 0,
            rng: ChaCha8Rng::seed_from_u64(3),
        }
    }

    fn step(&mut self, heard: &[Heard], struck_from: Option<TrenchPos>) -> Intent {
        self.tick += 1;
        let inputs = PreyInputs {
            time_s: self.tick as f64 / 60.0,
            pos: self.pos,
            heard,
            struck_from,
            nav: &self.nav,
            tuning: &self.tuning,
        };
        let intent = self.brain.tick(&inputs, DT, &mut self.rng);
        if let Some(w) = intent.waypoint {
            let d = distance(self.pos, w);
            let step = intent.speed_mps * DT;
            let k = if d <= step { 1.0 } else { step / d };
            self.pos = TrenchPos::new(
                self.pos.x + (w.x - self.pos.x) * k,
                self.pos.y + (w.y - self.pos.y) * k,
                self.pos.z + (w.z - self.pos.z) * k,
            );
        }
        intent
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds * 60.0).round() as u32 {
            self.step(&[], None);
        }
    }
}

#[test]
fn grazes_its_route_clicking_and_dwells_at_each_node() {
    let mut sim = Sim::new(&[1, 2], TrenchPos::new(50.0, 0.0, Z));
    assert!(sim.brain.vocal(&sim.tuning));
    assert_eq!(sim.brain.state(), PreyState::Graze { leg: 0 });
    // At node 1 already: it dwells 40 s ± 50 % before drifting to node 2.
    sim.run(1.0);
    assert!(sim.pos.x < 50.5, "dwelling at node 1: {:?}", sim.pos);
    sim.run(70.0);
    assert_eq!(sim.brain.state(), PreyState::Graze { leg: 1 });
    assert!(sim.pos.x > 51.0, "drifting to node 2: {:?}", sim.pos);
    assert!(sim.brain.vocal(&sim.tuning));
    // 50 m at 0.6 m/s takes 83 s; then it dwells at node 2.
    sim.run(150.0);
    assert!(sim.brain.vocal(&sim.tuning));
    assert!(matches!(sim.brain.state(), PreyState::Graze { .. }));
}

#[test]
fn flees_away_from_a_threat_panicking_then_silent_then_hides_then_grazes_again() {
    let start = TrenchPos::new(50.0, 0.0, Z);
    let mut sim = Sim::new(&[1], start);
    sim.run(1.0);
    // A threat west of it: it runs east (node 2), clicking in panic.
    let threat = TrenchPos::new(10.0, 0.0, Z);
    let t = sim.tick as f64 / 60.0;
    sim.step(&[presence_from(threat, 12.0, t)], None);
    assert!(matches!(sim.brain.state(), PreyState::Flee { .. }));
    assert!(sim.brain.vocal(&sim.tuning), "panic");
    let i = sim.step(&[], None);
    assert_eq!(i.speed_mps, sim.tuning.flee_speed_mps);
    assert!(i.waypoint.is_some_and(|w| w.x > start.x), "{i:?}");
    sim.run(5.0);
    assert!(!sim.brain.vocal(&sim.tuning), "silent after panic_s");
    assert!(sim.pos.x > start.x + 6.0, "{:?}", sim.pos);
    // flee_s (8 s) without a threat: it hides, silent and still.
    sim.run(4.0);
    assert_eq!(sim.brain.state(), PreyState::Hide);
    let held = sim.pos;
    sim.run(10.0);
    assert_eq!(sim.pos, held);
    assert!(!sim.brain.vocal(&sim.tuning));
    // hide_s (20 s) later it grazes again, back to its route node.
    sim.run(11.0);
    assert_eq!(sim.brain.state(), PreyState::Graze { leg: 0 });
    assert!(sim.brain.vocal(&sim.tuning));
}

#[test]
fn a_quiet_threat_is_ignored_and_a_strike_scatters_it() {
    let start = TrenchPos::new(100.0, 0.0, Z);
    let mut sim = Sim::new(&[2], start);
    sim.step(
        &[presence_from(TrenchPos::new(90.0, 0.0, Z), 11.9, 0.0)],
        None,
    );
    assert!(sim.brain.vocal(&sim.tuning), "below min_snr_db");
    // Struck from the east: it runs west.
    sim.step(&[], Some(TrenchPos::new(106.0, 0.0, Z)));
    let PreyState::Flee { from } = sim.brain.state() else {
        panic!("{:?}", sim.brain.state());
    };
    assert_eq!(from.x, 106.0);
    sim.run(3.0);
    assert!(sim.pos.x < start.x - 2.0, "{:?}", sim.pos);
}

#[test]
fn flee_node_is_the_farthest_neighbour() {
    let nav = line_nav();
    let at = TrenchPos::new(52.0, 0.0, Z);
    assert_eq!(
        flee_node(&nav, at, TrenchPos::new(0.0, 0.0, Z)),
        Some(NodeId(2))
    );
    assert_eq!(
        flee_node(&nav, at, TrenchPos::new(200.0, 0.0, Z)),
        Some(NodeId(0))
    );
    assert_eq!(flee_node(&NavGraph::new(&[]), at, at), None);
}

#[test]
fn same_inputs_same_brain_and_the_hash_sees_it() {
    let run = |seed: u64| {
        let mut sim = Sim::new(&[0, 1, 2], TrenchPos::new(0.0, 0.0, Z));
        sim.rng = ChaCha8Rng::seed_from_u64(seed);
        sim.run(10.0);
        let mut h = StableHasher::new();
        sim.brain.hash_into(&mut h);
        (h.finish(), sim.brain.clone())
    };
    let (a, brain_a) = run(1);
    let (b, brain_b) = run(1);
    assert_eq!(a, b);
    assert_eq!(brain_a, brain_b);
    let (c, _) = run(2);
    assert_ne!(a, c, "another dwell draw");
}

#[test]
fn tuning_validates() {
    assert!(PreyBrainTuning::default().validate().is_ok());
    for bad in [
        PreyBrainTuning {
            flee_speed_mps: 0.0,
            ..PreyBrainTuning::default()
        },
        PreyBrainTuning {
            dwell_jitter: 1.0,
            ..PreyBrainTuning::default()
        },
        PreyBrainTuning {
            hide_s: f32::NAN,
            ..PreyBrainTuning::default()
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}
