//! Brains end to end on `test_sector` (P3-04 acceptance): ledger → `perceive`
//! → `Brain::tick`, with a scripted sub the brain never sees.

use pinger_acoustics::ledger::{AcousticEnv, Ledger, LedgerTuning, Listener};
use pinger_acoustics::timing::WaveTiming;
use pinger_core::{Band, Emission, EmissionKind, PingKind, Seed, StableHasher, TrenchPos};
use pinger_fauna::nav::distance;
use pinger_fauna::{
    BRAIN_STREAM, Brain, BrainInputs, BrainState, CreatureBrain, FaunaTuning, Heard, Intent,
    Memory, OwnState, PERCEPTION_STREAM, Stimulus, Territory, Touch, creature_rng, perceive,
    test_sector_nav, transition,
};
use pinger_trench::shared_test_sector;
use rand_chacha::ChaCha8Rng;

const DT: f32 = 1.0 / 60.0;

/// `BrainInputs` carries no ground truth. Destructured exhaustively: adding
/// a field fails to compile here, so it cannot slip in unreviewed. A field
/// for the sub's position (or any other creature's) must never be added.
#[test]
fn inputs_carry_no_ground_truth() {
    let nav = test_sector_nav(shared_test_sector());
    let tuning = FaunaTuning::default().listener.brain;
    let inputs = BrainInputs {
        time_s: 0.0,
        own: OwnState::default(),
        heard: &[],
        touch: Touch::None,
        nav: &nav,
        tuning: &tuning,
    };
    let BrainInputs {
        time_s: _,
        own: OwnState { pos: _ },
        heard: _,
        touch: _,
        nav: _,
        tuning: _,
    } = inputs;
}

/// One tick of the scenario, as recorded.
#[derive(Debug, Clone, Copy)]
struct Frame {
    time_s: f64,
    state: BrainState,
    intent: Intent,
    creature: TrenchPos,
    sub: TrenchPos,
}

struct Run {
    frames: Vec<Frame>,
    heard: Vec<Heard>,
    ping_origin: TrenchPos,
    hash: u64,
}

/// The sub pings loudly from the centre of A at t = 1 s, then goes silent
/// and moves to D (scripted, 2 m/s). A Listener-configured creature rests
/// in B. Runs for `seconds`.
fn ping_then_slip_away(seed: Seed, seconds: f32) -> Run {
    let sector = shared_test_sector();
    let nav = test_sector_nav(sector);
    let species = FaunaTuning::default().listener;
    let ledger_tuning = LedgerTuning::default();
    let ledger = Ledger::new(&ledger_tuning);
    let hearing = species.hearing.unwrap_or(ledger_tuning.default_listener);
    let env = AcousticEnv {
        field: &sector.volume,
        thermoclines: sector.volume.thermoclines(),
        sofar: &[],
        timing: WaveTiming::default(),
    };

    let home = sector.chambers[1].centre;
    let mut brain = CreatureBrain::new(Territory::home(home));
    let mut creature = home;
    let ping_origin = sector.spawn;
    let d_centre = sector.chambers[3].centre;
    let mut sub = ping_origin;

    let mut in_flight: Vec<(Emission, pinger_acoustics::ledger::Reception)> = Vec::new();
    let mut heard_log = Vec::new();
    let mut frames = Vec::new();
    let mut hash = StableHasher::new();
    let ticks = (seconds * 60.0).round() as u64;
    for tick in 1..=ticks {
        let time_s = tick as f64 / 60.0;
        // The sub: one loud ping at t = 1 s, then silent, drifting toward D.
        if tick == 60 {
            let pulse = Emission {
                kind: EmissionKind::Ping(PingKind::Sweep),
                pos: sub,
                t: time_s,
                source_level_db: 190.0,
                band: Band::Low,
                duration_s: 0.1,
                directivity: None,
            };
            let listener = Listener::new(creature, &hearing);
            in_flight.push((pulse, ledger.hear(&pulse, &listener, &env)));
        } else if tick > 60 {
            let to_d = distance(sub, d_centre);
            if to_d > 0.0 {
                let k = (2.0 * DT / to_d).min(1.0);
                sub = TrenchPos::new(
                    sub.x + (d_centre.x - sub.x) * k,
                    sub.y + (d_centre.y - sub.y) * k,
                    sub.z + (d_centre.z - sub.z) * k,
                );
            }
        }
        // Sounds arriving this tick.
        let mut perception_rng = creature_rng(seed, PERCEPTION_STREAM, 0, tick);
        let mut heard = Vec::new();
        in_flight.retain(|(e, r)| {
            if r.arrival_time_s > time_s {
                return true;
            }
            if let Some(h) = perceive(r, e, &species.perception, &mut perception_rng) {
                heard.push(h);
            }
            false
        });
        heard_log.extend_from_slice(&heard);
        // The brain sees only this.
        let inputs = BrainInputs {
            time_s,
            own: OwnState { pos: creature },
            heard: &heard,
            touch: Touch::None,
            nav: &nav,
            tuning: &species.brain,
        };
        let mut brain_rng: ChaCha8Rng = creature_rng(seed, BRAIN_STREAM, 0, tick);
        let intent = brain.tick(&inputs, DT, &mut brain_rng);
        // Steering stand-in: straight at the waypoint at the intent's speed.
        if let Some(w) = intent.waypoint {
            let d = distance(creature, w);
            let k = if d <= intent.speed_mps * DT {
                1.0
            } else {
                intent.speed_mps * DT / d
            };
            creature = TrenchPos::new(
                creature.x + (w.x - creature.x) * k,
                creature.y + (w.y - creature.y) * k,
                creature.z + (w.z - creature.z) * k,
            );
        }
        brain.hash_into(&mut hash);
        intent.hash_into(&mut hash);
        frames.push(Frame {
            time_s,
            state: brain.state(),
            intent,
            creature,
            sub,
        });
    }
    Run {
        frames,
        heard: heard_log,
        ping_origin,
        hash: hash.finish(),
    }
}

/// P3-04 acceptance: "investigates the origin, not the sub". The sub pings
/// from A and slips away silently toward D; the creature goes to where the
/// ping came from (across the sector, by the tunnel), listens there, and
/// gives up, never heading for where the sub actually is.
#[test]
fn investigates_the_origin_not_the_sub() {
    let run = ping_then_slip_away(Seed(42), 200.0);
    let tuning = FaunaTuning::default().listener.brain;
    let nav = test_sector_nav(shared_test_sector());

    assert_eq!(run.heard.len(), 1, "the ping is heard once");
    let estimate = run.heard[0].origin_estimate;
    assert!(
        distance(estimate, run.ping_origin) < 4.0 * run.heard[0].sigma_m + 1.0,
        "{estimate:?}"
    );

    // From the tick it is heard: Investigate(estimate), and the target never moves.
    let first = run
        .frames
        .iter()
        .position(|f| f.state != BrainState::Idle)
        .expect("reacts");
    assert_eq!(
        run.frames[first].state,
        BrainState::Investigate { target: estimate }
    );
    let investigating: Vec<&Frame> = run.frames[first..]
        .iter()
        .take_while(|f| f.state.engaged())
        .collect();
    assert!(
        investigating
            .iter()
            .all(|f| f.state == BrainState::Investigate { target: estimate })
    );

    // Every waypoint is a nav node or the estimate (depth clamped into A's band).
    let a = &shared_test_sector().chambers[0];
    let goal = TrenchPos::new(
        estimate.x,
        estimate.y,
        estimate.z.clamp(a.ceiling_m, a.floor_m),
    );
    for f in &investigating {
        if let Some(w) = f.intent.waypoint {
            assert!(w == goal || nav.nodes().iter().any(|n| n.pos == w), "{w:?}");
        }
    }
    // The way there is the A-B tunnel.
    let tunnel_mid = nav
        .node(nav.find("tunnel A-B mid").expect("node"))
        .expect("node")
        .pos;
    assert!(
        investigating
            .iter()
            .any(|f| f.intent.waypoint == Some(tunnel_mid))
    );

    // It gets there, while the sub is far away.
    let arrived = investigating
        .iter()
        .find(|f| distance(f.creature, goal) <= tuning.arrive_radius_m)
        .expect("reaches the ping origin");
    assert!(
        distance(arrived.creature, arrived.sub) > 100.0,
        "creature {:?}, sub {:?}",
        arrived.creature,
        arrived.sub
    );
    // It took longer than T to get there: an investigation is not dropped on the way.
    assert!(arrived.time_s - run.frames[first].time_s > f64::from(tuning.lose_interest_after_s));

    // Listens T s at the spot, gives up, lingers, then goes home.
    let gave_up = run.frames[first + investigating.len()];
    assert_eq!(gave_up.state, BrainState::LoseInterest);
    assert!(distance(gave_up.creature, goal) <= tuning.arrive_radius_m);
    let last = run.frames.last().expect("frames");
    assert_eq!(last.state, BrainState::Idle);
}

#[test]
fn same_seed_same_run_bit_for_bit() {
    let a = ping_then_slip_away(Seed(7), 60.0);
    let b = ping_then_slip_away(Seed(7), 60.0);
    assert_eq!(a.hash, b.hash);
    assert_eq!(a.heard, b.heard);
    for (fa, fb) in a.frames.iter().zip(&b.frames) {
        assert_eq!(fa.intent, fb.intent);
        assert_eq!(fa.state, fb.state);
    }
    let c = ping_then_slip_away(Seed(8), 60.0);
    assert_ne!(a.hash, c.hash, "another seed, another estimate");
    assert_ne!(a.heard[0].origin_estimate, c.heard[0].origin_estimate);
}

/// The smallest brain built from the framework's parts: it flies straight
/// at the last sound (no nav graph, no hunting, no contact) and forgets it
/// after `T`. Shows a species can implement [`Brain`] itself with
/// [`Memory`] and [`transition`] instead of configuring [`CreatureBrain`].
#[derive(Debug)]
struct Moth {
    state: BrainState,
    memory: Memory,
}

impl Brain for Moth {
    fn tick(&mut self, inputs: &BrainInputs, dt: f32, _rng: &mut ChaCha8Rng) -> Intent {
        let t = inputs.tuning;
        self.memory.pass(dt, t);
        for h in inputs.heard {
            if self.memory.hear(h, t)
                && let Some(track) = self.memory.track
            {
                self.state = transition(self.state, Stimulus::Noticed(track.estimate), 0);
            }
        }
        if self.memory.since_heard_s >= t.lose_interest_after_s {
            self.state = transition(self.state, Stimulus::Silence, 0);
            self.state = transition(self.state, Stimulus::Settled, 0);
        }
        match self.state {
            BrainState::Investigate { target } if distance(inputs.own.pos, target) > 1.0 => {
                Intent {
                    waypoint: Some(target),
                    speed_mps: t.investigate_speed_mps,
                    depth_target_m: Some(target.z),
                    ..Intent::HOLD
                }
            }
            _ => Intent::HOLD,
        }
    }

    fn state(&self) -> BrainState {
        self.state
    }

    fn hash_into(&self, h: &mut StableHasher) {
        self.state.hash_into(h);
        self.memory.hash_into(h);
    }
}

#[test]
fn a_custom_brain_from_the_parts() {
    let nav = test_sector_nav(shared_test_sector());
    let tuning = FaunaTuning::default().listener.brain;
    let here = TrenchPos::new(0.0, 0.0, 3050.0);
    let mut moth = Moth {
        state: BrainState::Idle,
        memory: Memory::new(Territory::home(here)),
    };
    let light = Heard {
        emission_kind: EmissionKind::Impact,
        band: Band::Low,
        origin_estimate: TrenchPos::new(10.0, 0.0, 3050.0),
        sigma_m: 2.0,
        level_db: 100.0,
        snr_db: 38.0,
        t_arrival_s: 0.0,
        duration_s: 0.2,
    };
    let mut rng = creature_rng(Seed(1), BRAIN_STREAM, 0, 0);
    let mut step = |heard: &[Heard]| {
        let inputs = BrainInputs {
            time_s: 0.0,
            own: OwnState { pos: here },
            heard,
            touch: Touch::None,
            nav: &nav,
            tuning: &tuning,
        };
        moth.tick(&inputs, 1.0, &mut rng)
    };
    let intent = step(&[light]);
    assert_eq!(intent.waypoint, Some(light.origin_estimate));
    for _ in 0..(tuning.lose_interest_after_s as usize) {
        step(&[]);
    }
    assert_eq!(step(&[]), Intent::HOLD);
    assert_eq!(moth.state(), BrainState::Idle);
}
