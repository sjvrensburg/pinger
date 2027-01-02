use super::*;
use crate::nav::{DepthBand, EdgeKind, NodeKind};
use pinger_core::{Band, EmissionKind, PingKind};
use rand_chacha::rand_core::SeedableRng;

const T1: TrenchPos = TrenchPos::new(10.0, 0.0, 3050.0);
const T2: TrenchPos = TrenchPos::new(20.0, 0.0, 3050.0);

#[test]
fn transition_table() {
    use BrainState as S;
    use Stimulus as E;
    let states = [
        S::Idle,
        S::Patrol { leg: 1 },
        S::Investigate { target: T1 },
        S::Hunt { target: T1 },
        S::Attack,
        S::LoseInterest,
    ];
    let stimuli = [
        E::Noticed(T2),
        E::Alarmed(T2),
        E::Arrived,
        E::Silence,
        E::Contact,
        E::Released,
        E::Settled,
    ];
    let inv = S::Investigate { target: T2 };
    let hunt = S::Hunt { target: T2 };
    // Rows: states; columns: Noticed, Alarmed, Arrived, Silence, Contact, Released, Settled.
    // Patrol length 3.
    let expected: [[BrainState; 7]; 6] = [
        // Idle
        [inv, hunt, S::Idle, S::Idle, S::Attack, S::Idle, S::Idle],
        // Patrol(1)
        [
            inv,
            hunt,
            S::Patrol { leg: 2 },
            S::Patrol { leg: 1 },
            S::Attack,
            S::Patrol { leg: 1 },
            S::Patrol { leg: 1 },
        ],
        // Investigate(T1)
        [
            inv,
            hunt,
            S::Investigate { target: T1 },
            S::LoseInterest,
            S::Attack,
            S::Investigate { target: T1 },
            S::Investigate { target: T1 },
        ],
        // Hunt(T1)
        [
            hunt,
            hunt,
            S::Hunt { target: T1 },
            S::LoseInterest,
            S::Attack,
            S::Hunt { target: T1 },
            S::Hunt { target: T1 },
        ],
        // Attack
        [
            S::Attack,
            S::Attack,
            S::Attack,
            S::LoseInterest,
            S::Attack,
            S::LoseInterest,
            S::Attack,
        ],
        // LoseInterest
        [
            inv,
            hunt,
            S::LoseInterest,
            S::LoseInterest,
            S::LoseInterest,
            S::LoseInterest,
            S::Patrol { leg: 0 },
        ],
    ];
    for (row, state) in states.iter().enumerate() {
        for (col, stimulus) in stimuli.iter().enumerate() {
            assert_eq!(
                transition(*state, *stimulus, 3),
                expected[row][col],
                "{state:?} x {stimulus:?}"
            );
        }
    }
    // Caught (P6-12): every state but Attack starts feeding; feeding
    // ignores everything until it settles like LoseInterest.
    for state in states {
        let want = if state == S::Attack {
            S::Attack
        } else {
            S::Feed
        };
        assert_eq!(transition(state, E::Caught, 3), want, "{state:?}");
    }
    for stimulus in stimuli.iter().chain(&[E::Caught]) {
        let want = match stimulus {
            E::Settled => S::Patrol { leg: 0 },
            _ => S::Feed,
        };
        assert_eq!(transition(S::Feed, *stimulus, 3), want, "{stimulus:?}");
    }
    assert_eq!(transition(S::Feed, E::Settled, 0), S::Idle);
    // Without a patrol: settling goes home, and a patrol leg wraps.
    assert_eq!(transition(S::LoseInterest, E::Settled, 0), S::Idle);
    assert_eq!(
        transition(S::Patrol { leg: 2 }, E::Arrived, 3),
        S::Patrol { leg: 0 }
    );
    assert_eq!(
        transition(S::Patrol { leg: 0 }, E::Arrived, 0),
        S::Patrol { leg: 0 }
    );
}

#[test]
fn tuning_validates() {
    let ok = BrainTuning::default();
    ok.validate().expect("defaults");
    for bad in [
        BrainTuning {
            hunt_interest: 0.1,
            ..ok.clone()
        },
        BrainTuning {
            hunt_interest: 1.5,
            ..ok.clone()
        },
        BrainTuning {
            interest_decay_per_s: -1.0,
            ..ok.clone()
        },
        BrainTuning {
            lose_interest_after_s: 0.0,
            ..ok.clone()
        },
        BrainTuning {
            linger_jitter: 1.0,
            ..ok.clone()
        },
        BrainTuning {
            attack_hold_s: Some(f32::NAN),
            ..ok.clone()
        },
        BrainTuning {
            hunt_speed_mps: f32::INFINITY,
            ..ok.clone()
        },
        BrainTuning {
            stall_speed_mps: ok.investigate_speed_mps,
            ..ok.clone()
        },
        BrainTuning {
            post_strike_interest: 1.5,
            ..ok.clone()
        },
        BrainTuning {
            post_strike_interest: -0.1,
            ..ok.clone()
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
    let negative_snr = BrainTuning {
        min_snr_db: -3.0,
        ..ok
    };
    negative_snr
        .validate()
        .expect("a negative SNR floor is allowed");
}

// --- CreatureBrain -----------------------------------------------------------

const DT: f32 = 1.0 / 60.0;

/// Three nodes on a line in open water: 0 (0,0), 1 (50,0), 2 (100,0).
fn line_nav() -> NavGraph {
    let mut g = NavGraph::new(&[]);
    for (i, x) in [0.0, 50.0, 100.0].into_iter().enumerate() {
        g.add_node(
            format!("n{i}"),
            TrenchPos::new(x, 0.0, 3050.0),
            DepthBand::new(3000.0, 3100.0),
            NodeKind::Chamber,
        );
    }
    for (a, b) in [(0, 1), (1, 2)] {
        g.add_edge(NodeId(a), NodeId(b), EdgeKind::Tunnel)
            .expect("edge");
    }
    g
}

fn ping_from(at: TrenchPos, snr_db: f32, t: f64) -> Heard {
    Heard {
        emission_kind: EmissionKind::Ping(PingKind::Sweep),
        band: Band::Low,
        origin_estimate: at,
        sigma_m: 2.0,
        level_db: 62.0 + snr_db,
        snr_db,
        t_arrival_s: t,
        duration_s: 0.1,
    }
}

/// A creature and a world for it: it moves at the intent's speed, but
/// never east of `wall_x` (rock beyond).
struct Sim {
    brain: CreatureBrain,
    pos: TrenchPos,
    wall_x: f32,
    nav: NavGraph,
    tuning: BrainTuning,
    tick: u64,
    rng: ChaCha8Rng,
}

impl Sim {
    fn new(territory: Territory, pos: TrenchPos) -> Self {
        Self {
            brain: CreatureBrain::new(territory),
            pos,
            wall_x: f32::INFINITY,
            nav: line_nav(),
            tuning: BrainTuning::default(),
            tick: 0,
            rng: ChaCha8Rng::seed_from_u64(5),
        }
    }

    fn time(&self) -> f64 {
        self.tick as f64 / 60.0
    }

    fn step(&mut self, heard: &[Heard], touch: Touch) -> Intent {
        self.tick += 1;
        let inputs = BrainInputs {
            time_s: self.time(),
            own: OwnState { pos: self.pos },
            heard,
            touch,
            nav: &self.nav,
            tuning: &self.tuning,
        };
        let intent = self.brain.tick(&inputs, DT, &mut self.rng);
        if let Some(w) = intent.waypoint {
            let d = distance(self.pos, w);
            let step = intent.speed_mps * DT;
            let k = if d <= step { 1.0 } else { step / d };
            self.pos = TrenchPos::new(
                (self.pos.x + (w.x - self.pos.x) * k).min(self.wall_x),
                self.pos.y + (w.y - self.pos.y) * k,
                self.pos.z + (w.z - self.pos.z) * k,
            );
        }
        intent
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds * 60.0).round() as u32 {
            self.step(&[], Touch::None);
        }
    }

    fn hear(&mut self, h: Heard) -> Intent {
        self.step(&[h], Touch::None)
    }
}

fn home() -> TrenchPos {
    TrenchPos::new(0.0, 0.0, 3050.0)
}

#[test]
fn starts_idle_or_patrolling() {
    assert_eq!(
        CreatureBrain::new(Territory::home(home())).state(),
        BrainState::Idle
    );
    let patrol = Territory {
        home: home(),
        patrol: vec![NodeId(2), NodeId(0)],
    };
    assert_eq!(
        CreatureBrain::new(patrol).state(),
        BrainState::Patrol { leg: 0 }
    );
}

#[test]
fn one_ping_makes_it_investigate_two_make_it_hunt() {
    let mut sim = Sim::new(Territory::home(home()), home());
    let p = TrenchPos::new(90.0, 0.0, 3050.0);
    let intent = sim.hear(ping_from(p, 60.0, sim.time()));
    assert_eq!(sim.brain.state(), BrainState::Investigate { target: p });
    assert_eq!(intent.speed_mps, sim.tuning.investigate_speed_mps);
    assert_eq!(intent.depth_target_m, intent.waypoint.map(|w| w.z));
    sim.run(1.0);
    let q = TrenchPos::new(91.0, 0.0, 3050.0);
    sim.hear(ping_from(q, 60.0, sim.time()));
    let BrainState::Hunt { target } = sim.brain.state() else {
        panic!("{:?}", sim.brain.state());
    };
    // The target is the fused track (two σ 2 m estimates 1 s apart).
    assert!(
        distance(target, q) < 1.0 && distance(target, p) < 1.0,
        "{target:?}"
    );
    // A faint sound below min_snr_db changes nothing.
    let before = sim.brain.clone();
    sim.step(&[ping_from(home(), 3.0, sim.time())], Touch::None);
    assert_eq!(sim.brain.state(), before.state());
    assert_eq!(sim.brain.memory().track, before.memory().track);
}

#[test]
fn loses_interest_after_t_seconds_of_silence() {
    let mut sim = Sim::new(Territory::home(home()), home());
    let t_lose = sim.tuning.lose_interest_after_s;
    // A sound right here: it is at the spot at once and listens.
    let here = TrenchPos::new(3.0, 0.0, 3050.0);
    sim.hear(ping_from(here, 30.0, sim.time()));
    assert!(sim.brain.state().engaged());
    // A fresh sound just before T refreshes it.
    sim.run(t_lose - 1.0);
    assert!(sim.brain.state().engaged());
    let interest_before = sim.brain.memory().interest;
    sim.hear(ping_from(here, 30.0, sim.time()));
    assert!(sim.brain.memory().interest > interest_before);
    sim.run(t_lose - 0.1);
    assert!(sim.brain.state().engaged(), "{:?}", sim.brain.state());
    sim.run(0.2);
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
    // Lingers linger_s ± 25 %, holding still, then goes home.
    let intent = sim.step(&[], Touch::None);
    assert_eq!(intent, Intent::HOLD);
    sim.run(sim.tuning.linger_s * 1.25 + 0.1);
    assert_eq!(sim.brain.state(), BrainState::Idle);
    sim.run(120.0);
    assert!(distance(sim.pos, home()) <= sim.tuning.arrive_radius_m);
    assert_eq!(sim.step(&[], Touch::None), Intent::HOLD, "rests at home");
}

#[test]
fn an_investigation_listens_at_the_spot_but_a_hunt_dies_en_route() {
    let far = TrenchPos::new(100.0, 0.0, 3050.0);
    let t_lose = BrainTuning::default().lose_interest_after_s;
    // 100 m at 2 m/s is ≈ 48 s, more than T: it still gets there, then
    // listens T seconds.
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.hear(ping_from(far, 30.0, sim.time()));
    assert_eq!(sim.brain.state(), BrainState::Investigate { target: far });
    let mut gave_up = None;
    for tick in 1..(60 * 120) {
        sim.step(&[], Touch::None);
        if sim.brain.state() == BrainState::LoseInterest {
            gave_up = Some((tick as f32 / 60.0, sim.pos));
            break;
        }
    }
    let (secs, pos) = gave_up.expect("gives up in the end");
    assert!(distance(pos, far) <= sim.tuning.arrive_radius_m, "{pos:?}");
    assert!(secs > 40.0 + t_lose, "{secs}");
    // A hunt ends T seconds after the last sound, wherever it is.
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning.hunt_interest = 0.2;
    sim.hear(ping_from(far, 30.0, sim.time()));
    assert_eq!(sim.brain.state(), BrainState::Hunt { target: far });
    sim.run(t_lose - 0.1);
    assert_eq!(sim.brain.state(), BrainState::Hunt { target: far });
    sim.run(0.2);
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
    assert!(distance(sim.pos, far) > 20.0, "{:?}", sim.pos);
}

/// Q64: a target its body cannot reach (estimated inside rock, past a wall)
/// leaves the body pressed against the wall, short of the arrive radius.
/// Stalled counts as holding: it listens `T` seconds there, then gives up.
#[test]
fn an_investigation_stalled_short_of_an_unreachable_target_ends() {
    let target = TrenchPos::new(20.0, 0.0, 3050.0);
    let run = |stall_speed_mps: f32| {
        let mut sim = Sim::new(Territory::home(home()), home());
        sim.wall_x = 12.0;
        sim.tuning.stall_speed_mps = stall_speed_mps;
        sim.hear(ping_from(target, 30.0, sim.time()));
        assert_eq!(sim.brain.state(), BrainState::Investigate { target });
        for tick in 1..(60 * 120) {
            sim.step(&[], Touch::None);
            if sim.brain.state() == BrainState::LoseInterest {
                return (Some(tick as f32 / 60.0), sim);
            }
        }
        (None, sim)
    };
    let t = BrainTuning::default();
    let (gave_up, sim) = run(t.stall_speed_mps);
    let secs = gave_up.expect("gives up");
    assert_eq!(sim.pos.x, 12.0, "at the wall: {:?}", sim.pos);
    assert!(distance(sim.pos, target) > t.arrive_radius_m);
    // 12 m at 2 m/s is 6 s to the wall, then T seconds listening there.
    let at_wall = 12.0 / t.investigate_speed_mps;
    assert!(
        (at_wall + t.lose_interest_after_s..at_wall + t.lose_interest_after_s + 0.5)
            .contains(&secs),
        "{secs}"
    );
    // Without the stall rule it would press on there for ever (Q64 before).
    let (never, sim) = run(0.0);
    assert_eq!(never, None);
    assert_eq!(sim.brain.state(), BrainState::Investigate { target });
}

/// Q354: on its way west from node 2 to node 0 it is put down west of node 1,
/// with rock between: it plans again from there instead of pushing for node 1
/// for ever.
#[test]
fn a_creature_cut_off_from_its_route_plans_again() {
    let territory = Territory {
        home: home(),
        patrol: vec![NodeId(0), NodeId(2)],
    };
    let mut sim = Sim::new(territory, TrenchPos::new(90.0, 0.0, 3050.0));
    for _ in 0..60 * 60 {
        sim.step(&[], Touch::None);
        if sim.brain.state() == (BrainState::Patrol { leg: 0 })
            && sim.brain.navigator().on_the_way()
        {
            break;
        }
    }
    assert_eq!(sim.brain.state(), BrainState::Patrol { leg: 0 });
    sim.pos = TrenchPos::new(20.0, 0.0, 3050.0);
    sim.wall_x = 20.0;
    for _ in 0..60 * 5 {
        sim.step(&[], Touch::None);
    }
    assert!(sim.pos.x < 18.0, "on its way: {:?}", sim.pos);
}

#[test]
fn patrols_its_loop_and_resumes_at_the_nearest_node() {
    let territory = Territory {
        home: home(),
        patrol: vec![NodeId(0), NodeId(2)],
    };
    let mut sim = Sim::new(territory, TrenchPos::new(10.0, 0.0, 3050.0));
    sim.tuning.patrol_speed_mps = 10.0;
    let mut legs = Vec::new();
    for _ in 0..(60 * 60) {
        sim.step(&[], Touch::None);
        if let BrainState::Patrol { leg } = sim.brain.state()
            && legs.last() != Some(&leg)
        {
            legs.push(leg);
        }
    }
    assert!(legs.len() >= 5, "{legs:?}");
    assert!(legs.windows(2).all(|w| w[1] == (w[0] + 1) % 2), "{legs:?}");
    // Interrupt near node 2, give up, and resume toward node 2 (leg 1).
    let near_2 = TrenchPos::new(90.0, 0.0, 3050.0);
    sim.pos = near_2;
    sim.hear(ping_from(near_2, 30.0, sim.time()));
    assert!(sim.brain.state().engaged());
    let mut resumed = None;
    for _ in 0..(60 * 40) {
        sim.step(&[], Touch::None);
        if let BrainState::Patrol { leg } = sim.brain.state() {
            resumed = Some(leg);
            break;
        }
    }
    assert_eq!(resumed, Some(1));
}

#[test]
fn strike_hits_once_then_recoils() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.hear(ping_from(
        TrenchPos::new(5.0, 0.0, 3050.0),
        30.0,
        sim.time(),
    ));
    let intent = sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);
    assert!(intent.actions.strike);
    assert!(!intent.actions.attach);
    let again = sim.step(&[], Touch::Contact);
    assert!(!again.actions.strike, "one strike per contact");
    sim.run(sim.tuning.attack_hold_s.expect("strike hold"));
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
    // Still touching the hull while recoiling: no second strike.
    let recoil = sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
    assert_eq!(recoil.actions, Actions::default());
    // The next sound re-engages it.
    sim.hear(ping_from(
        TrenchPos::new(5.0, 0.0, 3050.0),
        30.0,
        sim.time(),
    ));
    assert!(sim.brain.state().engaged());
}

/// Step a striking sim until its attack hold is over and it recoils into
/// LoseInterest (the f32 tick accumulation makes `run(hold)` one tick short).
fn release_after_strike(sim: &mut Sim) {
    for _ in 0..300 {
        if sim.brain.state() == BrainState::LoseInterest {
            return;
        }
        sim.step(&[], Touch::None);
    }
    panic!("the strike did not end: {:?}", sim.brain.state());
}

/// Q225: interest is reset when a strike ends (Attack -> LoseInterest), so a
/// struck sub gets a window to go dark instead of being re-hunted within a
/// tick.
#[test]
fn a_strike_resets_the_subs_interest_on_release() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.hear(ping_from(
        TrenchPos::new(5.0, 0.0, 3050.0),
        40.0,
        sim.time(),
    ));
    assert!(sim.brain.memory().interest > 0.3, "interest built up");
    let intent = sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);
    assert!(intent.actions.strike);
    // Still engaged interest until the hold is over.
    assert!(sim.brain.memory().interest > 0.0);
    release_after_strike(&mut sim);
    assert_eq!(
        sim.brain.memory().interest,
        0.0,
        "interest reset on release"
    );
    // With nothing new to hear it stays disengaged (no re-hunt).
    assert_eq!(sim.step(&[], Touch::None), Intent::HOLD);
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
}

/// Q225: the post-strike interest is a tunable, not a hard-coded 0.
/// Q238: after its strike a territorial striker is wary of the sub. The
/// sub's sounds move its track but start nothing, and the hull is not
/// struck; once the warning is over the same sounds bring it back.
#[test]
fn a_striker_is_wary_of_the_sub_after_its_strike() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning.post_strike_warning_s = 10.0;
    let at = TrenchPos::new(5.0, 0.0, 3050.0);
    sim.hear(ping_from(at, 30.0, sim.time()));
    sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);
    release_after_strike(&mut sim);
    assert!(sim.brain.warning_s().is_some_and(|w| w < 0.1));
    // Loud, close, again and again, and touching the hull: nothing.
    let moved = TrenchPos::new(12.0, 0.0, 3050.0);
    for _ in 0..(8 * 60) {
        let heard = ping_from(moved, 30.0, sim.time());
        let intent = sim.step(&[heard], Touch::Contact);
        assert!(!sim.brain.state().engaged(), "{:?}", sim.brain.state());
        assert_ne!(sim.brain.state(), BrainState::Attack);
        assert!(!intent.actions.strike);
    }
    assert_eq!(sim.brain.memory().channel(Quarry::Sub).interest, 0.0);
    // ... but it knows where the intruder went.
    let track = sim
        .brain
        .memory()
        .channel(Quarry::Sub)
        .track
        .expect("track");
    assert!((track.estimate.x - 12.0).abs() < 3.0, "{track:?}");
    // The warning over, the intruder still there: it comes again.
    sim.run(2.5);
    assert!(!sim.brain.is_wary());
    sim.hear(ping_from(moved, 30.0, sim.time()));
    assert!(sim.brain.state().engaged());
    sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);
}

/// Q244: with `contact_needs_sound_within_s`, a hull that has been silent
/// for longer is not struck when touched; one heard just now is.
#[test]
fn a_silent_hull_is_rock() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning.contact_needs_sound_within_s = Some(6.0);
    let at = TrenchPos::new(5.0, 0.0, 3050.0);
    sim.hear(ping_from(at, 30.0, sim.time()));
    assert!(sim.brain.state().engaged());
    // Silent for longer than that, then touched: no strike, still looking.
    sim.run(6.5);
    for _ in 0..60 {
        let intent = sim.step(&[], Touch::Contact);
        assert_ne!(sim.brain.state(), BrainState::Attack);
        assert!(!intent.actions.strike);
    }
    // It makes a sound: the next touch is a strike.
    sim.hear(ping_from(at, 30.0, sim.time()));
    sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);

    // Without the rule every touch strikes, however long the silence.
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.hear(ping_from(at, 30.0, sim.time()));
    sim.run(6.5);
    sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);
}

/// Q238: with `ping_ends_warning`, a ping the wary striker hears ends the
/// warning at once; the sub's other sounds do not.
#[test]
fn a_ping_ends_the_warning() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning.post_strike_warning_s = 30.0;
    sim.tuning.ping_ends_warning = true;
    let at = TrenchPos::new(5.0, 0.0, 3050.0);
    sim.hear(ping_from(at, 30.0, sim.time()));
    sim.step(&[], Touch::Contact);
    release_after_strike(&mut sim);
    assert!(sim.brain.is_wary());
    // A hum, loud and close: still wary.
    let hum = Heard {
        emission_kind: EmissionKind::Thrusters,
        ..ping_from(at, 30.0, sim.time())
    };
    sim.step(&[hum], Touch::None);
    assert!(sim.brain.is_wary());
    assert!(!sim.brain.state().engaged());
    // A ping: the warning is over, and it comes.
    sim.hear(ping_from(at, 30.0, sim.time()));
    assert!(!sim.brain.is_wary());
    assert!(sim.brain.state().engaged());
    sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);
}

/// Q318: a ping heard within `ping_grace_s` of the warning's start does not
/// end it (it was on its way already); one heard after the grace does.
#[test]
fn a_ping_in_the_first_seconds_of_a_warning_is_no_answer() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning.post_strike_warning_s = 30.0;
    sim.tuning.ping_ends_warning = true;
    sim.tuning.ping_grace_s = 3.0;
    let at = TrenchPos::new(5.0, 0.0, 3050.0);
    sim.hear(ping_from(at, 30.0, sim.time()));
    sim.step(&[], Touch::Contact);
    release_after_strike(&mut sim);
    assert!(sim.brain.is_wary());
    // Inside the grace: still wary, and it does not come.
    sim.hear(ping_from(at, 30.0, sim.time()));
    assert!(sim.brain.is_wary(), "{:?}", sim.brain.warning_s());
    assert!(!sim.brain.state().engaged());
    sim.run(2.5);
    sim.hear(ping_from(at, 30.0, sim.time()));
    assert!(sim.brain.is_wary(), "{:?}", sim.brain.warning_s());
    // After it: the ping is an answer.
    sim.run(1.0);
    sim.hear(ping_from(at, 30.0, sim.time()));
    assert!(!sim.brain.is_wary());
    assert!(sim.brain.state().engaged());
}

/// Q316: a striker that warns first, with a release distance.
fn warns_first() -> BrainTuning {
    BrainTuning {
        post_strike_warning_s: 10.0,
        warning_release_m: Some(45.0),
        warning_max_s: 30.0,
        warn_before_strike_m: Some(35.0),
        warning_memory_s: 100.0,
        ..BrainTuning::default()
    }
}

/// A sound of the sub's that is not a ping (a ping may end a warning).
fn hum_from(at: TrenchPos, t: f64) -> Heard {
    Heard {
        emission_kind: EmissionKind::Thrusters,
        ..ping_from(at, 30.0, t)
    }
}

/// Q316: owing the sub a warning, a striker that places it close warns
/// instead of closing in, and a hull it touches meanwhile is not struck.
#[test]
fn it_knocks_before_its_first_strike() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = warns_first();
    assert!(sim.brain.owes_warning(&sim.tuning));
    let close = TrenchPos::new(20.0, 0.0, 3050.0);
    let intent = sim.hear(ping_from(close, 30.0, sim.time()));
    assert!(!intent.actions.strike);
    assert!(sim.brain.is_wary(), "{:?}", sim.brain.state());
    assert!(!sim.brain.state().engaged());
    assert!(!sim.brain.owes_warning(&sim.tuning));
    assert!(!sim.brain.will_strike(&sim.tuning));
    for _ in 0..60 {
        let heard = hum_from(close, sim.time());
        let intent = sim.step(&[heard], Touch::Contact);
        assert!(!intent.actions.strike);
        assert_ne!(sim.brain.state(), BrainState::Attack);
    }
    // Without the rule the same sound and touch are a strike.
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = BrainTuning {
        warn_before_strike_m: None,
        ..warns_first()
    };
    sim.hear(ping_from(close, 30.0, sim.time()));
    assert!(sim.brain.will_strike(&sim.tuning));
    sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);
}

/// Q316: a sub still beside it when the least warning time is up stays
/// warned, up to `warning_max_s`; a sub that stayed that long is struck
/// next without another warning.
#[test]
fn the_warning_holds_while_the_sub_stays_close() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = warns_first();
    let close = TrenchPos::new(20.0, 0.0, 3050.0);
    sim.hear(ping_from(close, 30.0, sim.time()));
    assert!(sim.brain.is_wary());
    // A hum each second from the same water, past the least time.
    for _ in 0..15 {
        let heard = hum_from(close, sim.time());
        sim.step(&[heard], Touch::None);
        sim.run(1.0);
    }
    assert!(sim.brain.is_wary(), "15 s in, the sub beside it");
    for _ in 0..16 {
        let heard = hum_from(close, sim.time());
        sim.step(&[heard], Touch::None);
        sim.run(1.0);
    }
    assert!(!sim.brain.is_wary(), "past warning_max_s");
    assert!(!sim.brain.owes_warning(&sim.tuning), "it stayed: warned");
    sim.hear(ping_from(close, 30.0, sim.time()));
    assert!(sim.brain.state().engaged());
    sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);
}

/// Q316: once the least time is up, a sub it places beyond
/// `warning_release_m` ends the warning, and having done as it was told it
/// is owed a fresh warning before any strike.
#[test]
fn a_sub_that_leaves_is_warned_again_first() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = warns_first();
    sim.hear(ping_from(
        TrenchPos::new(20.0, 0.0, 3050.0),
        30.0,
        sim.time(),
    ));
    assert!(sim.brain.is_wary());
    let gone = TrenchPos::new(60.0, 0.0, 3050.0);
    sim.step(&[hum_from(gone, sim.time())], Touch::None);
    sim.run(5.0);
    assert!(sim.brain.is_wary(), "not before the least time");
    sim.run(5.5);
    assert!(!sim.brain.is_wary(), "out of reach after the least time");
    assert!(sim.brain.owes_warning(&sim.tuning));
    assert!(!sim.brain.will_strike(&sim.tuning));
}

/// Q316: after a strike, too, the warning lasts until the sub is out of
/// reach; and a strike counts as a warning given.
#[test]
fn after_a_strike_the_warning_holds_until_the_sub_is_clear() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = BrainTuning {
        warn_before_strike_m: None,
        ..warns_first()
    };
    let close = TrenchPos::new(5.0, 0.0, 3050.0);
    sim.hear(ping_from(close, 30.0, sim.time()));
    sim.step(&[], Touch::Contact);
    release_after_strike(&mut sim);
    assert!(sim.brain.is_wary());
    sim.step(&[hum_from(close, sim.time())], Touch::None);
    sim.run(12.0);
    assert!(sim.brain.is_wary(), "past the least time, still close");
    let gone = TrenchPos::new(70.0, 0.0, 3050.0);
    sim.step(&[hum_from(gone, sim.time())], Touch::None);
    // Judged at the start of the next tick.
    sim.step(&[], Touch::None);
    assert!(!sim.brain.is_wary());
}

/// Q316: wary, it still goes after a lure (a decoy's clicks) of the sub's,
/// but strikes nothing; without the lure list the same click is ignored.
#[test]
fn a_wary_striker_follows_a_lure_but_does_not_bite() {
    let click_at = TrenchPos::new(30.0, 10.0, 3050.0);
    let run = |lures: Vec<EmissionKind>| {
        let mut sim = Sim::new(Territory::home(home()), home());
        sim.tuning = BrainTuning {
            lures,
            ..warns_first()
        };
        sim.hear(ping_from(
            TrenchPos::new(20.0, 0.0, 3050.0),
            30.0,
            sim.time(),
        ));
        assert!(sim.brain.is_wary());
        let click = Heard {
            emission_kind: EmissionKind::ClatterClick,
            ..ping_from(click_at, 30.0, sim.time())
        };
        for _ in 0..3 {
            sim.step(
                &[Heard {
                    t_arrival_s: sim.time(),
                    ..click
                }],
                Touch::None,
            );
        }
        for _ in 0..30 {
            let intent = sim.step(&[], Touch::Contact);
            assert!(!intent.actions.strike);
        }
        assert!(sim.brain.is_wary());
        sim.brain.state().engaged()
    };
    assert!(run(vec![EmissionKind::ClatterClick]), "led off by the lure");
    assert!(!run(Vec::new()), "no lure: ignored");
}

/// Q317: with `warning_jitter`, warnings differ from one another but stay
/// within the spread; with `impatient_chance` 1, a warning ends at its least
/// time with the sub still beside it.
#[test]
fn warnings_are_not_all_alike() {
    let close = TrenchPos::new(20.0, 0.0, 3050.0);
    // Seconds a warning lasts with the sub staying close.
    let lasted = |seed: u64, t: BrainTuning| {
        let mut sim = Sim::new(Territory::home(home()), home());
        sim.rng = ChaCha8Rng::seed_from_u64(seed);
        sim.tuning = t;
        sim.hear(ping_from(close, 30.0, sim.time()));
        assert!(sim.brain.is_wary(), "seed {seed}");
        let from = sim.time();
        while sim.brain.is_wary() && sim.time() - from < 60.0 {
            let heard = hum_from(close, sim.time());
            sim.step(&[heard], Touch::None);
            for _ in 0..59 {
                sim.step(&[], Touch::None);
            }
        }
        (sim.time() - from) as f32
    };
    let jittered = BrainTuning {
        warning_jitter: 0.3,
        ..warns_first()
    };
    let spans: Vec<f32> = (0..12).map(|seed| lasted(seed, jittered.clone())).collect();
    // warns_first: max 30 s, least 10 s; the sub stays, so each lasts its max.
    for s in &spans {
        assert!((20.0..=40.0).contains(s), "{spans:?}");
    }
    let lo = spans.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = spans.iter().copied().fold(0.0, f32::max);
    assert!(hi - lo > 3.0, "they differ: {spans:?}");
    // Impatient: ends at the least time (10 s) though the sub is close.
    let impatient = BrainTuning {
        impatient_chance: 1.0,
        ..warns_first()
    };
    let s = lasted(1, impatient);
    assert!((10.0..12.0).contains(&s), "{s}");
}

/// Q317: the knocking distance is drawn per approach, within the spread.
#[test]
fn the_knocking_distance_varies() {
    let knocked_at = |seed: u64| {
        let mut sim = Sim::new(Territory::home(home()), home());
        sim.rng = ChaCha8Rng::seed_from_u64(seed);
        sim.tuning = BrainTuning {
            warning_jitter: 0.3,
            ..warns_first()
        };
        // The sub's sounds from ever closer, 1 m a step from 60 m.
        for i in 0..60 {
            let at = TrenchPos::new(60.0 - i as f32, 0.0, 3050.0);
            sim.hear(ping_from(at, 30.0, sim.time()));
            if sim.brain.is_wary() {
                return 60.0 - i as f32;
            }
        }
        panic!("seed {seed}: never knocked");
    };
    let at: Vec<f32> = (0..12).map(knocked_at).collect();
    for d in &at {
        assert!((24.0..=46.0).contains(d), "{at:?}");
    }
    assert!(at.iter().any(|d| (d - at[0]).abs() > 2.0), "{at:?}");
}

#[test]
fn the_warning_rules_validate() {
    let ok = warns_first();
    ok.validate().expect("valid");
    let bad = [
        BrainTuning {
            warning_max_s: 5.0,
            ..warns_first()
        },
        BrainTuning {
            warning_release_m: Some(0.0),
            ..warns_first()
        },
        BrainTuning {
            warn_before_strike_m: Some(f32::NAN),
            ..warns_first()
        },
        BrainTuning {
            warning_memory_s: 0.0,
            ..warns_first()
        },
        BrainTuning {
            warning_jitter: 1.0,
            ..warns_first()
        },
        BrainTuning {
            impatient_chance: 1.5,
            ..warns_first()
        },
        BrainTuning {
            ping_grace_s: -1.0,
            ..warns_first()
        },
        BrainTuning {
            ping_grace_s: f32::INFINITY,
            ..warns_first()
        },
    ];
    for t in bad {
        assert!(t.validate().is_err(), "{t:?}");
    }
}

/// Wary of the sub, it still hunts its prey.
#[test]
fn a_wary_striker_still_hunts_prey() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning.post_strike_warning_s = 30.0;
    sim.tuning.targets.prey_kinds = vec![EmissionKind::ChattererClick];
    sim.hear(ping_from(
        TrenchPos::new(5.0, 0.0, 3050.0),
        30.0,
        sim.time(),
    ));
    sim.step(&[], Touch::Contact);
    release_after_strike(&mut sim);
    let mut click = ping_from(TrenchPos::new(40.0, 0.0, 3050.0), 30.0, sim.time());
    click.emission_kind = EmissionKind::ChattererClick;
    for _ in 0..5 {
        click.t_arrival_s = sim.time();
        sim.hear(click);
    }
    assert!(sim.brain.state().engaged(), "{:?}", sim.brain.state());
    assert_eq!(sim.brain.quarry(), Quarry::Prey);
}

#[test]
fn the_post_strike_interest_is_tunable() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning.post_strike_interest = 0.3;
    sim.hear(ping_from(
        TrenchPos::new(5.0, 0.0, 3050.0),
        40.0,
        sim.time(),
    ));
    sim.step(&[], Touch::Contact);
    release_after_strike(&mut sim);
    assert_eq!(sim.brain.memory().interest, 0.3);
}

/// Q225 + P6-12: a strike resets only the struck quarry (the sub), never the
/// prey channel, so prey catches/feeding behave as before.
#[test]
fn a_strike_resets_the_subs_interest_not_the_preys() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = hunter();
    let prey = TrenchPos::new(40.0, 0.0, 3050.0);
    let sub = TrenchPos::new(-40.0, 10.0, 3050.0);
    for _ in 0..3 {
        second(&mut sim, Some(prey), Some(sub));
    }
    assert_eq!(sim.brain.quarry(), Quarry::Prey);
    assert!(sim.brain.memory().channel(Quarry::Sub).interest > 0.0);
    assert!(sim.brain.memory().channel(Quarry::Prey).interest > 0.0);
    // The sub contacts it (a hull hit while it was hunting prey).
    sim.step(&[], Touch::Contact);
    assert_eq!(sim.brain.state(), BrainState::Attack);
    release_after_strike(&mut sim);
    assert_eq!(sim.brain.memory().channel(Quarry::Sub).interest, 0.0);
    assert!(
        sim.brain.memory().channel(Quarry::Prey).interest > 0.0,
        "the prey quarry keeps its interest (only decayed), a strike does not zero it"
    );
}

#[test]
fn attach_holds_until_quiet_or_dislodged() {
    let attach = BrainTuning {
        contact: ContactMode::Attach,
        attack_hold_s: None,
        ..BrainTuning::default()
    };
    // Let go after release_after_s of silence.
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = attach.clone();
    let intent = sim.step(&[], Touch::Contact);
    assert!(intent.actions.attach);
    assert_eq!(intent.waypoint, None, "the game holds it on the hull");
    let hum = |t: f64| Heard {
        emission_kind: EmissionKind::Scrubber,
        duration_s: DT,
        ..ping_from(home(), 20.0, t)
    };
    // Running machinery keeps it on.
    for _ in 0..(60 * 20) {
        let h = hum(sim.time());
        sim.step(&[h], Touch::Contact);
    }
    assert_eq!(sim.brain.state(), BrainState::Attack);
    let mut released = false;
    for _ in 0..(60 * 9) {
        released |= sim.step(&[], Touch::Contact).actions.release;
    }
    assert!(released);
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
    // Or knocked off.
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = attach;
    sim.step(&[], Touch::Contact);
    let off = sim.step(&[], Touch::Dislodged);
    assert!(off.actions.release);
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
}

/// Q309: it reaches a sub that has been silent for longer than
/// `release_after_s`. It must not attach and let go in one tick (the game
/// then held the body on the hull while the brain had given up, for good).
#[test]
fn attaching_to_a_long_silent_hull_holds_then_lets_go() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = BrainTuning {
        contact: ContactMode::Attach,
        attack_hold_s: None,
        lose_interest_after_s: 60.0,
        ..BrainTuning::default()
    };
    let hold = sim.tuning.release_after_s;
    for _ in 0..4 {
        sim.hear(ping_from(
            TrenchPos::new(20.0, 0.0, 3050.0),
            40.0,
            sim.time(),
        ));
    }
    sim.run(hold + 4.0);
    assert!(sim.brain.memory().since_heard_s > hold);
    assert!(sim.brain.state().engaged(), "{:?}", sim.brain.state());
    let took = sim.step(&[], Touch::Contact).actions;
    assert!(took.attach && !took.release, "{took:?}");
    assert_eq!(sim.brain.state(), BrainState::Attack);
    let mut ticks = 0;
    while !sim.step(&[], Touch::None).actions.release {
        ticks += 1;
        assert!(ticks < 60 * 20, "it never lets go");
    }
    let held = ticks as f32 * DT;
    assert!((held - hold).abs() < 0.1, "held {held} s");
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
}

/// An attached creature with an `attack_hold_s` lets go after it, however loud
/// the hull is.
#[test]
fn a_creature_that_tires_lets_go_of_a_loud_hull() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = BrainTuning {
        contact: ContactMode::Attach,
        attack_hold_s: Some(30.0),
        ..BrainTuning::default()
    };
    let loud = |sim: &Sim| ping_from(TrenchPos::new(20.0, 0.0, 3050.0), 40.0, sim.time());
    for _ in 0..4 {
        let h = loud(&sim);
        sim.hear(h);
    }
    assert!(sim.step(&[], Touch::Contact).actions.attach);
    let mut ticks = 0u32;
    loop {
        ticks += 1;
        assert!(ticks < 60 * 40, "it never lets go");
        let h = loud(&sim);
        if sim.step(&[h], Touch::None).actions.release {
            break;
        }
    }
    let held = ticks as f32 * DT;
    assert!((held - 30.0).abs() < 0.1, "held {held} s");
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
}

#[test]
fn hunt_follows_every_new_sound() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning.hunt_interest = 0.2;
    let mut targets = Vec::new();
    // A source moving 20 m between sounds (past the fusion gate) each 2 s.
    for i in 0..4 {
        let at = TrenchPos::new(20.0 + 20.0 * i as f32, 0.0, 3050.0);
        sim.hear(ping_from(at, 40.0, sim.time()));
        let BrainState::Hunt { target } = sim.brain.state() else {
            panic!("{:?}", sim.brain.state());
        };
        targets.push(target);
        sim.run(2.0);
    }
    let xs: Vec<f32> = targets.iter().map(|t| t.x).collect();
    assert_eq!(xs, [20.0, 40.0, 60.0, 80.0]);
}

#[test]
fn hash_changes_with_state_and_time() {
    let hash = |b: &CreatureBrain| {
        let mut h = StableHasher::new();
        b.hash_into(&mut h);
        h.finish()
    };
    let mut sim = Sim::new(Territory::home(home()), home());
    let h0 = hash(&sim.brain);
    sim.step(&[], Touch::None);
    let h1 = hash(&sim.brain);
    assert_ne!(h0, h1);
    sim.hear(ping_from(T1, 30.0, sim.time()));
    assert_ne!(hash(&sim.brain), h1);
    let labels: Vec<&str> = [
        BrainState::Idle,
        BrainState::Patrol { leg: 0 },
        BrainState::Investigate { target: T1 },
        BrainState::Hunt { target: T1 },
        BrainState::Attack,
        BrainState::LoseInterest,
    ]
    .iter()
    .map(BrainState::label)
    .collect();
    assert_eq!(
        labels,
        [
            "idle",
            "patrol",
            "investigate",
            "hunt",
            "attack",
            "lose_interest"
        ]
    );
}

#[test]
fn patrol_by_name_skips_unknown_names() {
    let nav = line_nav();
    assert_eq!(
        patrol_by_name(&nav, &["n2", "nope", "n0"]),
        [NodeId(2), NodeId(0)]
    );
}

// ---------------------------------------------------------------------------
// Prey and the choice of quarry (P6-12)
// ---------------------------------------------------------------------------

fn click_from(at: TrenchPos, snr_db: f32, t: f64) -> Heard {
    Heard {
        emission_kind: EmissionKind::ChattererClick,
        ..ping_from(at, snr_db, t)
    }
}

fn hunter() -> BrainTuning {
    BrainTuning {
        targets: TargetTuning {
            prey_kinds: vec![EmissionKind::ChattererClick],
            prey_bias: 0.3,
            stale_per_s: 0.05,
            switch_margin: 0.1,
            feed_s: 30.0,
        },
        ..BrainTuning::default()
    }
}

/// One second of clicks (one per second) from `prey` and/or pings from `sub`.
fn second(sim: &mut Sim, prey: Option<TrenchPos>, sub: Option<TrenchPos>) {
    let t = sim.time();
    let mut heard = Vec::new();
    if let Some(p) = prey {
        heard.push(click_from(p, 20.0, t));
    }
    if let Some(s) = sub {
        heard.push(ping_from(s, 20.0, t));
    }
    sim.step(&heard, Touch::None);
    for _ in 0..59 {
        sim.step(&[], Touch::None);
    }
}

#[test]
fn prey_sounds_keep_their_own_track_and_interest() {
    let mut m = Memory::new(Territory::home(home()));
    let t = hunter();
    assert!(m.hear(&ping_from(T1, 20.0, 0.0), &t));
    assert!(m.hear(&click_from(T2, 20.0, 0.1), &t));
    assert_eq!(m.quarry, Quarry::Sub, "nothing chosen yet");
    assert_eq!(
        m.track.map(|k| k.estimate),
        Some(T1),
        "not fused with the click"
    );
    let prey = m.channel(Quarry::Prey);
    assert_eq!(prey.track.map(|k| k.estimate), Some(T2));
    assert!(prey.interest > 0.0 && m.interest > 0.0);
    // Equal interest: the prey bias wins.
    assert!(m.choose(&t));
    assert_eq!(m.quarry, Quarry::Prey);
    assert!(!m.choose(&t), "no flip-flop");
    // Without a prey list a click is just another sound.
    let mut plain = Memory::new(Territory::home(home()));
    plain.hear(&click_from(T2, 20.0, 0.0), &BrainTuning::default());
    assert_eq!(plain.quarry, Quarry::Sub);
    assert!(plain.channel(Quarry::Prey).track.is_none());
}

#[test]
fn a_hunter_hunts_prey_and_catching_it_makes_it_feed() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = hunter();
    let prey = TrenchPos::new(40.0, 0.0, 3050.0);
    for _ in 0..3 {
        second(&mut sim, Some(prey), None);
    }
    assert!(matches!(sim.brain.state(), BrainState::Hunt { target } if target == prey));
    assert_eq!(sim.brain.quarry(), Quarry::Prey);
    let i = sim.step(&[], Touch::Caught);
    assert_eq!(sim.brain.state(), BrainState::Feed);
    assert_eq!(i, Intent::HOLD);
    assert!(
        sim.brain.memory().channel(Quarry::Prey).track.is_none(),
        "forgotten"
    );
    // Deaf while it feeds: neither more prey nor the sub move it.
    for _ in 0..10 {
        second(&mut sim, Some(prey), Some(T1));
    }
    assert_eq!(sim.brain.state(), BrainState::Feed);
    // feed_s (30 s) later it goes home, and the next sound engages it.
    sim.run(21.0);
    assert_eq!(sim.brain.state(), BrainState::Idle);
    second(&mut sim, None, Some(T1));
    assert!(sim.brain.state().engaged(), "{:?}", sim.brain.state());
}

#[test]
fn a_hunt_on_prey_switches_to_the_sub_when_the_prey_falls_silent_and_back() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = hunter();
    let prey = TrenchPos::new(40.0, 0.0, 3050.0);
    let sub = TrenchPos::new(-40.0, 10.0, 3050.0);
    // Both heard: interest saturates on both; the bias keeps it on the prey.
    for _ in 0..6 {
        second(&mut sim, Some(prey), Some(sub));
    }
    assert_eq!(sim.brain.quarry(), Quarry::Prey);
    assert!(matches!(sim.brain.state(), BrainState::Hunt { target } if target == prey));
    // The swarm goes quiet; the sub does not: after (0.3 + 0.1) / 0.05 = 8 s
    // of the prey's silence the sub outscores it, hunt and all.
    for _ in 0..10 {
        second(&mut sim, None, Some(sub));
    }
    assert_eq!(sim.brain.quarry(), Quarry::Sub);
    assert!(
        matches!(sim.brain.state(), BrainState::Hunt { target } if distance(target, sub) < 1.0),
        "{:?}",
        sim.brain.state()
    );
    // The swarm clicks again: the hunt goes back to it.
    for _ in 0..2 {
        second(&mut sim, Some(prey), Some(sub));
    }
    assert_eq!(sim.brain.quarry(), Quarry::Prey);
    assert!(
        matches!(sim.brain.state(), BrainState::Hunt { target } if distance(target, prey) < 1.0)
    );
}

#[test]
fn a_silent_prey_hunt_with_nothing_else_heard_is_lost() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = hunter();
    let prey = TrenchPos::new(40.0, 0.0, 3050.0);
    for _ in 0..3 {
        second(&mut sim, Some(prey), None);
    }
    assert!(matches!(sim.brain.state(), BrainState::Hunt { .. }));
    sim.run(21.0);
    assert_eq!(sim.brain.state(), BrainState::LoseInterest);
}

#[test]
fn without_a_prey_list_the_brain_is_unchanged() {
    // The same sounds as clicks or as pings: the same states and intents.
    let run = |kind: EmissionKind| {
        let mut sim = Sim::new(Territory::home(home()), home());
        let mut out = Vec::new();
        for s in 0..40 {
            let t = sim.time();
            let h = Heard {
                emission_kind: kind,
                ..ping_from(T2, 20.0, t)
            };
            let heard = if s < 4 { vec![h] } else { vec![] };
            out.push(sim.step(&heard, Touch::None));
            for _ in 0..59 {
                out.push(sim.step(&[], Touch::None));
            }
            out.push(Intent {
                speed_mps: sim.brain.state().label().len() as f32,
                ..Intent::HOLD
            });
        }
        out
    };
    assert_eq!(
        run(EmissionKind::ChattererClick),
        run(EmissionKind::Ping(PingKind::Sweep))
    );
}

/// Later sectors remember a noisy hull longer, but early silence still works.
#[test]
fn campaign_contact_memory_gets_less_forgiving_not_more() {
    let fauna = crate::FaunaTuning::default();
    for (silence_s, expected) in [
        (3.5, [false, true, true]),
        (4.5, [false, false, true]),
        (5.5, [false; 3]),
    ] {
        for (sector, strike) in expected.into_iter().enumerate() {
            let mut sim = Sim::new(Territory::home(home()), home());
            sim.tuning = fauna.listener_brain(sector as u32).into_owned();
            // As if it had warned already (Q316): only the hull's memory counts.
            sim.tuning.warn_before_strike_m = None;
            let at = TrenchPos::new(5.0, 0.0, 3050.0);
            sim.hear(ping_from(at, 30.0, sim.time()));
            sim.run(silence_s);
            let intent = sim.step(&[], Touch::Contact);
            assert_eq!(
                intent.actions.strike, strike,
                "sector {sector}, silent {silence_s}s"
            );
        }
    }
}

fn aftermath_sim(seed: u64) -> Sim {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.rng = ChaCha8Rng::seed_from_u64(pinger_core::Seed(seed).derive("aftermath-test").0);
    sim.tuning = crate::FaunaTuning::default().listener.brain;
    // A sub gone silent, not a knock (Q316), loses it here.
    sim.tuning.warn_before_strike_m = None;
    let sound = TrenchPos::new(25.0, 0.0, 3050.0);
    sim.hear(ping_from(sound, 60.0, sim.time()));
    sim.hear(ping_from(sound, 60.0, sim.time()));
    for _ in 0..120 * 60 {
        sim.step(&[], Touch::None);
        if sim.brain.state() == BrainState::LoseInterest {
            return sim;
        }
    }
    panic!("silent contact should be lost");
}

#[test]
fn aftermath_pauses_probes_locally_and_leaves_even_if_blocked() {
    for blocked in [false, true] {
        let mut sim = aftermath_sim(5);
        let start = sim.pos;
        let t = sim.tuning.aftermath.expect("Listener aftermath");
        let pause_min = t.pause_s * (1.0 - t.pause_jitter);
        let limit = t.pause_s * (1.0 + t.pause_jitter) + t.probe_s + t.settle_s;
        let mut moving_ticks = 0;
        let mut final_pause = 0;
        for _ in 0..((limit + 1.0) * 60.0) as u64 {
            let intent = sim.step(&[], Touch::None);
            if sim.brain.state() != BrainState::LoseInterest {
                break;
            }
            let elapsed = sim.brain.state_time_s();
            if elapsed < pause_min {
                assert_eq!(intent.waypoint, None, "listening pause");
            }
            if intent.waypoint.is_some() {
                moving_ticks += 1;
                let goal = sim
                    .brain
                    .aftermath
                    .expect("planned probe")
                    .goal(elapsed)
                    .expect("moving");
                assert!(distance(start, goal) <= t.radius_m + 0.01);
                // A graph waypoint may be farther away, but the timed probe
                // cannot travel farther than its speed budget allows.
                assert!(distance(start, sim.pos) <= t.speed_mps * t.probe_s + 0.05);
                assert_eq!(intent.speed_mps, t.speed_mps);
                if blocked {
                    sim.pos = start; // Collision, not a new sound or target.
                }
            } else if moving_ticks > 0 {
                final_pause += 1;
            }
            assert!(!intent.actions.strike, "silence still protects the hull");
        }
        assert!(moving_ticks > 60, "a perceptible slow recheck");
        assert!(final_pause >= (t.settle_s * 60.0) as u64 - 2);
        assert_eq!(sim.brain.state(), BrainState::Idle, "bounded withdrawal");
    }
}

#[test]
fn aftermath_is_seeded_and_a_fresh_noise_reengages_it() {
    let run = |seed| {
        let mut sim = aftermath_sim(seed);
        let mut hash = StableHasher::new();
        for _ in 0..45 * 60 {
            sim.step(&[], Touch::None);
            sim.brain.hash_into(&mut hash);
            hash.write_f32s(&[sim.pos.x, sim.pos.y, sim.pos.z]);
        }
        hash.finish()
    };
    assert_eq!(run(5), run(5));
    let mut plans: Vec<_> = (1..=8).map(run).collect();
    plans.sort_unstable();
    plans.dedup();
    assert_eq!(
        plans.len(),
        8,
        "pause and probe are not a fixed escape timer"
    );

    let mut sim = aftermath_sim(5);
    let elsewhere = TrenchPos::new(60.0, 0.0, 3050.0);
    sim.hear(ping_from(elsewhere, 60.0, sim.time()));
    assert!(sim.brain.state().engaged());
    assert!(
        sim.brain.aftermath.is_none(),
        "fresh evidence cancels the old search"
    );
}

#[test]
fn aftermath_rejects_invalid_timing_and_motion() {
    for bad in [
        AftermathTuning {
            probe_s: f32::NAN,
            ..Default::default()
        },
        AftermathTuning {
            radius_m: -1.0,
            ..Default::default()
        },
        AftermathTuning {
            speed_mps: 0.0,
            ..Default::default()
        },
        AftermathTuning {
            settle_s: f32::INFINITY,
            ..Default::default()
        },
    ] {
        assert!(
            BrainTuning {
                aftermath: Some(bad),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
}

/// vs-03: with the shipped Listener of a later sector, a sub still beside it
/// 3 s after a strike is not investigated again (the warning holds).
#[test]
fn the_shipped_listener_stays_wary_after_a_strike() {
    let fauna = crate::FaunaTuning::default();
    for seed in 0..20 {
        let mut sim = Sim::new(Territory::home(home()), home());
        sim.rng = ChaCha8Rng::seed_from_u64(seed);
        sim.tuning = fauna.listener_brain(1).into_owned();
        sim.tuning.warn_before_strike_m = None;
        let close = TrenchPos::new(5.0, 0.0, 3050.0);
        sim.hear(ping_from(close, 30.0, sim.time()));
        sim.step(&[], Touch::Contact);
        release_after_strike(&mut sim);
        assert!(sim.brain.is_wary(), "seed {seed}");
        sim.run(3.0);
        let heard = hum_from(close, sim.time());
        sim.step(&[heard], Touch::None);
        assert!(
            sim.brain.is_wary(),
            "seed {seed}: {:?}",
            sim.brain.warning_s()
        );
        assert!(
            !sim.brain.state().engaged(),
            "seed {seed}: {:?}",
            sim.brain.state()
        );
    }
}

/// Q322: heard, never met. Hearing the sub, it warns from where it is and
/// does not come; a touch strikes nothing; it warns again only
/// `warning_memory_s` after the warning ended.
#[test]
fn a_listener_that_keeps_its_distance_warns_and_never_comes() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = BrainTuning {
        keeps_distance: true,
        ..warns_first()
    };
    let at = TrenchPos::new(30.0, 0.0, 3050.0);
    sim.hear(ping_from(at, 30.0, sim.time()));
    assert!(sim.brain.is_wary(), "it warns at once");
    assert!(!sim.brain.state().engaged(), "{:?}", sim.brain.state());
    // Loud and close, a ping and a touch: nothing.
    for _ in 0..(60.0 * 60.0) as u32 {
        let heard = ping_from(at, 30.0, sim.time());
        sim.step(&[heard], Touch::Contact);
        assert_ne!(sim.brain.state(), BrainState::Attack);
        assert!(!sim.brain.state().engaged(), "{:?}", sim.brain.state());
        assert!(!sim.brain.will_strike(&sim.tuning));
    }
    // It warns again, but never sooner than warning_memory_s after the last
    // one ended (Q346).
    let memory = sim.tuning.warning_memory_s as f64;
    let mut gaps = Vec::new();
    let mut ended = None;
    let mut was = sim.brain.is_wary();
    for _ in 0..(250.0 * 60.0) as u32 {
        let heard = hum_from(at, sim.time());
        sim.step(&[heard], Touch::None);
        match (was, sim.brain.is_wary()) {
            (true, false) => ended = Some(sim.time()),
            (false, true) => gaps.extend(ended.map(|e| sim.time() - e)),
            _ => {}
        }
        was = sim.brain.is_wary();
    }
    assert!(!gaps.is_empty());
    for gap in &gaps {
        assert!(*gap > memory - 0.1 && *gap < memory + 2.0, "{gaps:?}");
    }
}

/// Q346: a warning counts from its last knock. One that lasted longer than
/// `warning_memory_s`, beside a sub that stayed, still gives the right to
/// strike; counted from its first knock the Listener would owe the next as
/// this one ends, and knock for ever.
#[test]
fn a_long_warning_still_counts_when_it_ends() {
    let mut sim = Sim::new(Territory::home(home()), home());
    sim.tuning = BrainTuning {
        warning_memory_s: 20.0,
        ..warns_first()
    };
    assert!(sim.tuning.warning_max_s > sim.tuning.warning_memory_s);
    let at = TrenchPos::new(30.0, 0.0, 3050.0);
    let (mut last_wary, mut struck) = (None, None);
    for _ in 0..(120.0 * 60.0) as u32 {
        let heard = hum_from(at, sim.time());
        sim.step(&[heard], Touch::Contact);
        if sim.brain.is_wary() {
            last_wary = Some(sim.time());
        }
        if sim.brain.state() == BrainState::Attack {
            struck = Some(sim.time());
            break;
        }
    }
    let (wary, struck) = (last_wary.expect("it knocks"), struck.expect("it bites"));
    let since = struck - wary;
    assert!(
        since <= f64::from(sim.tuning.warning_memory_s),
        "bitten {since:.1} s after the last knock"
    );
}
