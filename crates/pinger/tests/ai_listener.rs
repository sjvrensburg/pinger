//! P3-06: the Listener in the game, driven headlessly (`headless-cpu`, the
//! ledger only) by scripted `PilotCommand`s on `test_sector`, through the
//! scenario harness `support/ai_scenario.rs`.
//!
//! * **The thermocline drop** (the P3-06 acceptance): a sub hovers over the
//!   B–C chimney's mouth and pings twice; the Listener, 45–70 m away in
//!   chamber B, hunts it. The pilot floods (loud), kills the thrusters
//!   (the scrubber stays on) and sinks down the chimney through the
//!   3100 m thermocline. The Listener must lose track (give up the hunt
//!   without a hit) within 30 s of the flood in ≥ 80 % of seeded runs.
//!   **The control** is the same script over B's solid floor: the sub
//!   settles above the thermocline and must be caught (a hit) within 30 s
//!   in ≥ 80 %. Placement, ping timing and the pilot's reaction time vary
//!   per seed. `drop_and_control_go_opposite_ways` runs a few seeds every
//!   time; `ai_listener_drop_sweep` (ignored) runs 50 of each and prints
//!   the rates:
//!   `cargo test --release -p pinger --test ai_listener -- --ignored ai_listener_drop_sweep --nocapture`.
//! * One entity: the body (and its acoustic void) follows the creature.
//! * It patrols on the nav graph and changes depth band only through the
//!   chimney, never inside rock.
//! * One contact rule: one hit per strike, the strike event a notification
//!   of that hit, the cooldown respected. Enough hits breach the hull and end
//!   the dive: the sub takes no more commands; HUD, observation and agent
//!   event say so.
//! * Determinism, checksums and replay; fair observations carry nothing of
//!   the Listener.

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use ai_scenario::*;
use pinger::agent::observe::observation;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::ai::creature::obstruction;
use pinger::ai::{CreatureEventKind, CreatureTuning, ListenerBodyTuning, ListenerOverlay};
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::perception::{HearingState, HudState};
use pinger::testing::step_fixed;
use pinger::tuning::{Tunable, Tuned};
use pinger::vessel::{DiveEnded, Vessel};
use pinger_agent_protocol::{
    Channel, DiveEndCause, GameEventKind, ObsConfig, PilotAction, PilotCommand, PingKind, UiCommand,
};
use pinger_core::{Band, TrenchPos};
use pinger_fauna::{Brain, BrainState};
use pinger_trench::shared_test_sector;

/// Ticks per second.
const HZ: u64 = 60;

/// The thermocline of `test_sector`, metres.
const THERMOCLINE_M: f32 = 3100.0;

/// splitmix64: the scenario's own seeded variation (placement, timing).
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

/// The drop: the sub hovers over the B–C chimney's mouth (chamber B's floor
/// is 3095 m; the chimney falls through the 3100 m thermocline into C).
const DROP_AT: TrenchPos = TrenchPos::new(310.0, 335.0, 3089.0);
/// The control: the same depth over B's solid floor, away from the chimney,
/// so a sinking sub settles on the floor above the thermocline.
const CONTROL_AT: TrenchPos = TrenchPos::new(335.0, 372.0, 3089.0);

/// One run's setup, drawn from its seed (relative to the sub, the same for
/// drop and control).
#[derive(Debug, Clone, Copy)]
struct Setup {
    sub: TrenchPos,
    /// Where the Listener rests: 45–70 m from the sub, toward B's centre
    /// (± 40°), 3074–3082 m deep, in open water.
    listener: TrenchPos,
    /// Seconds before the first ping (a ping).
    ping_after_s: f32,
    /// Seconds from it to the second (a Tick).
    second_ping_s: f32,
    /// Seconds from the hunt starting to the pilot's flood.
    react_s: f32,
}

fn setup(seed: u64, cross: bool) -> Setup {
    let mut mix = Mix(seed ^ 0x5EED_0006);
    let sub = if cross { DROP_AT } else { CONTROL_AT };
    let b = shared_test_sector().chambers[1].centre;
    let toward_b = (b.x - sub.x).atan2(b.y - sub.y);
    let field = &shared_test_sector().volume;
    let listener = loop {
        let bearing = toward_b + mix.range(-0.7, 0.7);
        let d = mix.range(45.0, 70.0);
        let p = TrenchPos::new(
            sub.x + d * bearing.sin(),
            sub.y + d * bearing.cos(),
            mix.range(3074.0, 3082.0),
        );
        if obstruction(field, p, 6.0).is_none() {
            break p;
        }
    };
    Setup {
        sub,
        listener,
        ping_after_s: mix.range(0.5, 3.0),
        second_ping_s: mix.range(2.0, 4.0),
        react_s: mix.range(0.0, 2.0),
    }
}

fn secs(s: f32) -> u64 {
    (s * HZ as f32).round() as u64
}

fn ping(kind: PingKind) -> PilotAction {
    PilotAction::Ping {
        kind,
        aim_deg: None,
    }
}

/// How one run went.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Outcome {
    /// Seconds from the second ping to the hunt (`None`: never hunted).
    hunted_after_s: Option<f32>,
    /// Seconds from the flood to the Listener giving up the hunt, if within
    /// the window and before any hit.
    lost_after_s: Option<f32>,
    /// Seconds from the flood to the first hit, if within the window.
    caught_after_s: Option<f32>,
    /// The sub's depth at the end, metres.
    sub_depth_m: f32,
}

/// The P3-06 drop is a test of the thermocline, not of the difficulty: it
/// needs a Listener that hunts on the two scripted pings. The shipped
/// difficulty (Q220, Q223: quieter pings for creatures, higher interest
/// thresholds) would leave it patrolling, so pin the levels P3-06 was
/// accepted with.
/// The Listener without Q316's warning rules: no knock before the first
/// bite, and a warning of `post_strike_warning_s` only. For the tests of
/// other rules (hunting, the aftermath, silence, hits), whose scenarios
/// the knock would cut short; Q316's own tests use the shipped rules.
fn without_q316(fauna: &mut pinger_fauna::FaunaTuning) {
    fauna.listener.brain.warn_before_strike_m = None;
    fauna.listener.brain.warning_release_m = None;
}

/// [`without_q316`] put in force through the tunables, so a recording of
/// the run carries it.
fn no_q316(s: &mut Scenario) {
    let w = s.app.world_mut();
    let mut fauna = w.resource::<Tuned<pinger_fauna::FaunaTuning>>().0.clone();
    without_q316(&mut fauna);
    let text = ron::to_string(&fauna).expect("RON");
    pinger::tuning::apply_tunable_text(w, pinger_fauna::FaunaTuning::NAME, &text).expect("fauna");
}

fn p3_06_hearing(s: &mut Scenario) {
    let w = s.app.world_mut();
    let mut noise = w.resource_mut::<Tuned<pinger_vessel::NoiseTuning>>();
    noise.0.ping_tick.level_db = 150.0;
    // 190 dB: the level of the Pulse the scenario pinged with until Q258.
    noise.0.ping_sweep.level_db = 190.0;
    // The one hum left running in the scenario: faint, high, and lost behind
    // the thermocline. It was the heater until Q333.
    noise.0.scrubber.level_db = 90.0;
    noise.0.scrubber.band = Band::High;
    let mut fauna = w.resource_mut::<Tuned<pinger_fauna::FaunaTuning>>();
    fauna.0.listener.brain.investigate_interest = 0.2;
    fauna.0.listener.brain.hunt_interest = 0.6;
}

/// The window after the flood, seconds (P3-06: "loses track within 30 s").
const WINDOW_S: f32 = 30.0;

/// The scripted drop (`cross`) or control; see the [module docs](self).
fn run(seed: u64, cross: bool) -> Outcome {
    let st = setup(seed, cross);
    let mut s = Scenario::new(seed, &listener_at(st.listener, &[]));
    p3_06_hearing(&mut s);
    no_q316(&mut s);
    s.place_sub(st.sub);
    s.step(secs(st.ping_after_s));
    s.act(ping(PingKind::Sweep));
    s.step(secs(st.second_ping_s));
    s.act(ping(PingKind::Tick));
    let hunting = |s: &Scenario| matches!(s.creature(1).brain.state(), BrainState::Hunt { .. });
    let hunted = s.run_until(hunting, 40 * HZ);
    let mut out = Outcome {
        hunted_after_s: hunted.map(|t| t as f32 / HZ as f32),
        lost_after_s: None,
        caught_after_s: None,
        sub_depth_m: s.sub().state.pos.z,
    };
    if hunted.is_none() {
        return out;
    }
    // The pilot hears it coming: flood; thrusters off.
    s.step(secs(st.react_s));
    s.act(PilotAction::Flood);
    s.pilot(PilotCommand {
        thrusters: false,
        ..PilotCommand::default()
    });
    let flood_tick = s.tick() + 1;
    for _ in 0..secs(WINDOW_S) {
        s.step(1);
        let t = (s.tick() - flood_tick) as f32 / HZ as f32;
        if !s.contacts().is_empty() {
            out.caught_after_s = Some(t);
            break;
        }
        if s.creature(1).brain.state() == BrainState::LoseInterest {
            out.lost_after_s = Some(t);
            break;
        }
    }
    out.sub_depth_m = s.sub().state.pos.z;
    out
}

/// Runs seeds `1..=n` of the drop and the control (in parallel), prints
/// each and the rates, and returns (drop lost, control caught).
fn sweep(n: u64) -> (u64, u64) {
    let results: Vec<(u64, Outcome, Outcome)> = std::thread::scope(|sc| {
        let handles: Vec<_> = (1..=n)
            .map(|seed| sc.spawn(move || (seed, run(seed, true), run(seed, false))))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("a run panicked"))
            .collect()
    });
    let (mut lost, mut caught) = (0, 0);
    for (seed, drop, control) in &results {
        println!("seed {seed:3}: drop    {drop:?}\n          control {control:?}");
        assert!(
            drop.hunted_after_s.is_some() && control.hunted_after_s.is_some(),
            "seed {seed}: the pings must start a hunt"
        );
        if drop.lost_after_s.is_some() {
            assert!(
                drop.sub_depth_m > THERMOCLINE_M,
                "seed {seed}: it lost a sub that never dropped: {drop:?}"
            );
            lost += 1;
        }
        caught += u64::from(control.caught_after_s.is_some());
        assert!(
            control.sub_depth_m < THERMOCLINE_M,
            "the control stays above"
        );
    }
    println!(
        "thermocline drop: lost track within {WINDOW_S} s in {lost}/{n} ({:.0} %); \
         control: caught within {WINDOW_S} s in {caught}/{n} ({:.0} %)",
        100.0 * lost as f64 / n as f64,
        100.0 * caught as f64 / n as f64
    );
    (lost, caught)
}

#[test]
fn drop_and_control_go_opposite_ways() {
    let n = 3;
    let (lost, caught) = sweep(n);
    assert!(lost * 5 >= n * 4, "the drop loses the Listener: {lost}/{n}");
    assert!(caught * 5 >= n * 4, "the control is caught: {caught}/{n}");
}

/// The P3-06 acceptance: 50 seeds each, ≥ 80 % both ways.
#[test]
#[ignore = "50 + 50 dives (release: ~20 s): cargo test --release -p pinger --test ai_listener -- --ignored ai_listener_drop_sweep --nocapture"]
fn ai_listener_drop_sweep() {
    let n = 50;
    let (lost, caught) = sweep(n);
    assert!(lost * 5 >= n * 4, "drop: lost track in {lost}/{n} (< 80 %)");
    assert!(
        caught * 5 >= n * 4,
        "control: caught in {caught}/{n} (< 80 %)"
    );
}

// --- One entity, the nav graph ----------------------------------------------

/// A Listener resting 30 m north-east of the spawn in chamber A, level with
/// the sub (3040 m): a careless sub there is heard, hunted and hit.
fn near_spawn() -> CreatureTuning {
    let s = spawn();
    listener_at(TrenchPos::new(s.x + 21.0, s.y + 21.0, s.z), &[])
}

/// A dive with `creatures`, the sub loud at the spawn: idling and one ping
/// after 1 s (a second ping would end the knock it draws, Q316).
fn loud(seed: u64, creatures: &CreatureTuning) -> Scenario {
    let mut s = Scenario::new(seed, creatures);
    s.pilot(idle());
    s.step(HZ);
    s.act(ping(PingKind::Sweep));
    s
}

/// A dive with `creatures`, the sub careless at the spawn: idling, a ping
/// after 1 s and a Tick 2 s later.
fn careless(seed: u64, creatures: &CreatureTuning) -> Scenario {
    let mut s = Scenario::new(seed, creatures);
    s.pilot(idle());
    s.step(HZ);
    s.act(ping(PingKind::Sweep));
    s.step(2 * HZ);
    s.act(ping(PingKind::Tick));
    s
}

#[test]
fn the_body_and_its_void_follow_the_creature() {
    // Without the knock from the first tick: it may come before the Tick.
    let mut s = Scenario::new(4, &near_spawn());
    no_q316(&mut s);
    s.pilot(idle());
    s.step(HZ);
    s.act(ping(PingKind::Sweep));
    s.step(2 * HZ);
    s.act(ping(PingKind::Tick));
    let start = s.creature(1).body.pos;
    let (mut voids, mut patches) = (0, 0);
    for _ in 0..12 * HZ {
        s.step(1);
        let c = s.creature(1);
        let bodies = s.listener_bodies();
        assert_eq!(bodies.len(), 1, "one Listener, one body");
        let b = bodies[0];
        assert_eq!(b.id, c.id.0, "the body has the creature's id");
        assert_eq!(b.pos, c.body.pos, "synced this tick");
        assert_eq!(b.heading, c.body.heading);
        // The void in the sub's slice sits where the body is this tick.
        let overlay = s.app.world().resource::<ListenerOverlay>();
        let cells = overlay.absence_cells();
        if !cells.is_empty() {
            let n = cells.len() as f32;
            let (sx, sy) = cells.iter().fold((0.0, 0.0), |(x, y), c| {
                let p = c.center();
                (x + p.x / n, y + p.y / n)
            });
            let off = (sx - b.pos.x).hypot(sy - b.pos.y);
            // The eel swings and bends (Q334), so its middle is not the
            // middle of its mass; it stays well inside its own length.
            assert!(off < 4.0, "the void is centred on the body: {off} m");
            voids += 1;
        }
        patches = overlay.stats().patches;
    }
    let end = s.creature(1).body.pos;
    let moved = (end.x - start.x).hypot(end.y - start.y);
    assert!(moved > 10.0, "it hunted across the chamber: {moved} m");
    assert!(voids > 6 * HZ, "a void most of the time: {voids} ticks");
    assert!(patches > 0, "the void was patched as it moved");
}

#[test]
fn it_changes_depth_band_only_through_the_chimney_and_never_enters_rock() {
    // From C up to B; the sub sits dark in A, unheard.
    let tuning = listener_at(
        TrenchPos::new(320.0, 310.0, 3136.0),
        &["C silt basin", "B shelf gallery"],
    );
    let body = tuning.listener.extent();
    let mut s = Scenario::new_with(2, &tuning, dark());
    let field = &shared_test_sector().volume;
    let chimney = shared_test_sector().chimney.a;
    let mut in_chimney = 0;
    let risen = s.run_until(
        |s| {
            let p = s.creature(1).body.pos;
            assert!(
                obstruction(field, p, body).is_none(),
                "never inside rock: {p:?}"
            );
            // Between B's floor (3095 m) and C's ceiling (3120 m) there is
            // only the chimney.
            if (3095.0..3120.0).contains(&p.z) {
                let off = (p.x - chimney.x).hypot(p.y - chimney.y);
                assert!(off < 10.0, "between bands only in the chimney: {p:?}");
                in_chimney += 1;
            }
            p.z < 3090.0
        },
        240 * HZ,
    );
    assert!(risen.is_some(), "it patrolled up into B");
    assert!(in_chimney > 0);
    assert_eq!(s.creature(1).brain.state().label(), "patrol");
}

// --- Its presence (P3-12) ----------------------------------------------------

/// The loudest `listener.presence` cue the sub hears now, dB.
fn presence_db(s: &Scenario) -> Option<i16> {
    let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    obs.heard?
        .active
        .iter()
        .filter(|c| c.signature_id == "listener.presence")
        .inspect(|c| {
            assert!(!c.is_self, "a creature's sound");
            assert!(c.bearing_deg.is_some(), "with a bearing");
        })
        .map(|c| c.level_db)
        .max()
}

/// At rest the Listener is silent; coming for the sub it is heard (the
/// `listener.presence` cue, Q60), louder as it closes; its own ears skip it.
#[test]
fn a_listener_coming_is_heard_one_at_rest_is_not() {
    let mut s = Scenario::new_with(5, &near_spawn(), dark());
    no_q316(&mut s);
    s.step(3 * HZ);
    assert_eq!(presence_db(&s), None, "silent at rest");
    assert!(s.creature(1).own_sounds.is_empty());
    s.act(ping(PingKind::Sweep));
    s.step(2 * HZ);
    s.act(ping(PingKind::Tick));
    let mut levels = Vec::new();
    for _ in 0..12 * HZ {
        s.step(1);
        let c = s.creature(1);
        if c.body.speed() >= 0.25 {
            assert!(
                c.own_sounds
                    .iter()
                    .any(|e| e.kind == pinger_core::EmissionKind::ListenerPresence),
                "a moving Listener makes its presence"
            );
        }
        assert!(
            c.brain
                .memory()
                .last_heard
                .is_none_or(|h| h.emission_kind != pinger_core::EmissionKind::ListenerPresence),
            "it never hears itself"
        );
        if let Some(db) = presence_db(&s) {
            levels.push(db);
        }
        if !s.contacts().is_empty() {
            break;
        }
    }
    println!("presence heard on {} ticks", levels.len());
    let (first, loudest) = (
        *levels.first().expect("heard it coming"),
        *levels.iter().max().expect("heard"),
    );
    assert!(
        loudest >= first + 3,
        "louder as it closes: {first} -> {loudest} dB"
    );
}

// --- Contact and the end of the dive ----------------------------------------

#[test]
fn one_hit_per_strike_and_two_end_the_dive() {
    let mut s = careless(7, &near_spawn());
    no_q316(&mut s);
    let body = s.app.world().resource::<Tuned<ListenerBodyTuning>>().0;
    let cooldown = body.cooldown_ticks();
    let damage = body.contact_damage_pct;
    let needed = (100.0 / damage).ceil() as usize;
    let ended = |s: &Scenario| s.app.world().get_resource::<DiveEnded>().is_some();
    s.run_until(ended, 150 * HZ)
        .expect("a careless, idling sub is hit until its hull breaks");
    let contacts = s.contacts();
    let hits: Vec<u64> = contacts.iter().map(|c| c.tick).collect();
    let struck: Vec<u64> = s
        .events()
        .iter()
        .filter(|e| e.kind == CreatureEventKind::Struck)
        .map(|e| e.tick)
        .collect();
    println!("hits at ticks {hits:?}");
    assert_eq!(contacts.len(), needed, "{damage} % each: {needed} hits");
    assert_eq!(struck, hits, "every hit is a strike, the same tick");
    assert!(
        contacts
            .iter()
            .all(|c| c.body == 1 && (c.damage_pct == damage || c == contacts.last().expect("hits")))
    );
    for pair in hits.windows(2) {
        let gap = pair[1] - pair[0];
        assert!(gap >= cooldown, "the cooldown holds: {gap} ticks");
    }
    let last = *hits.last().expect("hits");

    // Over: why and when, for the pilot and the agent.
    // The Listener's hit breached it (P6-01: not rock).
    let end = *s.app.world().resource::<DiveEnded>();
    assert_eq!(end.cause, DiveEndCause::Listener);
    assert!((last..=last + 2).contains(&end.tick), "{end:?}");
    assert_eq!(s.sub().resources.hull_pct, 0.0);
    s.step(1);
    assert_eq!(
        s.app.world().resource::<HudState>().dive_over,
        Some(DiveEndCause::Listener)
    );
    let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    let seen = obs.dive_end.expect("the observation says the dive is over");
    assert_eq!((seen.tick, seen.cause), (end.tick, end.cause));

    // The sub takes no more commands.
    s.pilot(PilotCommand {
        throttle: 1.0,
        ..idle()
    });
    s.act(ping(PingKind::Sweep));
    s.step(2 * HZ);
    let v = s.sub();
    assert_eq!(v.state.throttle, 0.0);
    assert!(!v.switches.scrubber && !v.switches.thrusters);
    assert_eq!(*s.app.world().resource::<DiveEnded>(), end, "it ends once");
}

/// Q224 + Q225: a sub that is struck once and then goes dark is not struck
/// a second time. The Listener neither hears its own strike thud nor keeps
/// its interest, so the struck sub gets a real window to go dark and slip
/// away instead of being re-hunted within a tick.
#[test]
fn a_struck_sub_that_goes_dark_is_not_struck_again() {
    let mut s = careless(8, &near_spawn());
    s.run_until(|s| !s.contacts().is_empty(), 150 * HZ)
        .expect("a careless, idling sub is hit");
    assert_eq!(s.contacts().len(), 1, "one strike so far");
    let after_one = 100.0
        - s.app
            .world()
            .resource::<Tuned<ListenerBodyTuning>>()
            .0
            .contact_damage_pct as f64;
    assert_eq!(s.sub().resources.hull_pct, after_one, "one hit");
    // The struck sub goes dark: machinery off, no more pings.
    s.pilot(dark());
    s.step(30 * HZ);
    assert_eq!(
        s.contacts().len(),
        1,
        "no second strike within 30 s of going dark: {:?}",
        s.contacts()
    );
    assert_eq!(
        s.sub().resources.hull_pct,
        after_one,
        "the hull took only the one hit"
    );
    assert!(
        !s.creature(1).brain.state().engaged(),
        "the Listener let the dark sub go: {:?}",
        s.creature(1).brain.state()
    );
}

/// Q244, silent is rock: a dark sub pings twice and stays dark. The Listener
/// comes to look, right up to the hull, and does not strike what has made
/// no sound for `contact_needs_sound_within_s`. Without the rule the same
/// sub is bitten.
#[test]
fn a_sub_that_went_dark_in_time_is_nosed_past_not_bitten() {
    let far = || {
        let s = spawn();
        listener_at(TrenchPos::new(s.x + 26.0, s.y + 26.0, s.z), &[])
    };
    let run = |rule: bool| {
        let mut s = Scenario::new_with(9, &far(), dark());
        no_q316(&mut s);
        if !rule {
            s.app
                .world_mut()
                .resource_mut::<Tuned<pinger_fauna::FaunaTuning>>()
                .0
                .listener
                .brain
                .contact_needs_sound_within_s = None;
        }
        s.step(3 * HZ);
        s.act(ping(PingKind::Sweep));
        s.step(2 * HZ);
        s.act(ping(PingKind::Tick));
        let mut nearest = f32::INFINITY;
        for _ in 0..70 * HZ {
            s.step(1);
            nearest = nearest.min(s.range(1));
            if !s.contacts().is_empty() {
                break;
            }
        }
        (s, nearest)
    };
    let (s, nearest) = run(true);
    println!("nearest {nearest:.1} m, contacts {:?}", s.contacts());
    assert!(nearest < 12.0, "it came to the hull: {nearest} m");
    assert!(s.contacts().is_empty(), "{:?}", s.contacts());
    assert_eq!(s.sub().resources.hull_pct, 100.0);
    assert!(
        !s.creature(1).brain.state().engaged(),
        "and gave up: {:?}",
        s.creature(1).brain.state()
    );
    let (s, _) = run(false);
    assert!(!s.contacts().is_empty(), "every touch strikes without it");
}

/// Q352: running dark hides a sound hull, not a badly damaged one. A dark
/// sub that never pinged lies 32 m from the Listener. At 60 % hull (one
/// bite) it is silent; at 50 % it creaks too seldom to raise much interest;
/// at 20 % (two bites) its creaks bring the Listener to look. The pilot
/// hears every creak the Listener can.
#[test]
fn a_badly_damaged_hull_gives_a_dark_sub_away() {
    let run = |hull: f64| {
        let at = spawn();
        let near = listener_at(TrenchPos::new(at.x + 20.0, at.y + 25.0, at.z), &[]);
        let mut s = Scenario::new_with(9, &near, dark());
        let world = s.app.world_mut();
        for mut v in world.query::<&mut Vessel>().iter_mut(world) {
            v.resources.hull_pct = hull;
        }
        let (mut roused, mut creaks) = (None, Vec::new());
        for t in 0..60 * HZ {
            s.step(1);
            if roused.is_none() && (s.creature(1).brain.state().engaged() || warned(&s)) {
                roused = Some(t);
            }
            let heard = s.app.world().resource::<HearingState>();
            for c in heard.active().filter(|c| c.signature_id == "hull_creak") {
                assert!(c.is_self);
                if !creaks.contains(&c.id) {
                    creaks.push(c.id);
                }
            }
        }
        println!(
            "hull {hull} %: roused {:?} s, knocked {}, {} creaks, {:.0} m, hits {}",
            roused.map(|t| t / HZ),
            warned(&s),
            creaks.len(),
            s.range(1),
            s.contacts().len()
        );
        (roused.is_some(), creaks.len())
    };
    assert_eq!(run(60.0), (false, 0));
    let (roused, seldom) = run(50.0);
    assert!(!roused && seldom >= 3, "{seldom} creaks");
    let (roused, often) = run(20.0);
    assert!(roused && often > seldom, "{often} creaks");
}

/// P6-14: real pings lure it in; quiet is followed by an audible local
/// recheck. No special "searching"/"safe" flag leaks into fair observations.
#[test]
fn aftermath_is_heard_between_pauses_and_a_quiet_hull_survives() {
    let mut s = Scenario::new_with(5, &near_spawn(), dark());
    no_q316(&mut s);
    s.step(3 * HZ);
    s.act(ping(PingKind::Sweep));
    s.step(2 * HZ);
    s.act(ping(PingKind::Tick));
    s.run_until(|s| s.creature(1).brain.state().engaged(), 10 * HZ)
        .expect("real sonar attracts the Listener");
    s.run_until(
        |s| s.creature(1).brain.state() == BrainState::LoseInterest,
        90 * HZ,
    )
    .expect("silence loses the contact");
    let mut quiet_ticks = 0;
    let mut probe_heard = 0;
    let mut quiet_after_probe = 0;
    for _ in 0..40 * HZ {
        s.step(1);
        if s.creature(1).brain.state() != BrainState::LoseInterest {
            break;
        }
        if presence_db(&s).is_some() && quiet_ticks >= 2 * HZ {
            probe_heard += 1;
        } else if presence_db(&s).is_none() {
            quiet_ticks += 1;
            if probe_heard > 0 {
                quiet_after_probe += 1;
            }
        }
    }
    assert!(quiet_ticks >= 2 * HZ, "a real listening pause");
    assert!(
        probe_heard >= HZ,
        "the slow recheck is audible: {probe_heard} ticks"
    );
    assert!(
        quiet_after_probe >= HZ,
        "it pauses again before withdrawing"
    );
    assert_eq!(s.creature(1).brain.state(), BrainState::Idle);
    assert!(s.contacts().is_empty());
    assert_eq!(s.sub().resources.hull_pct, 100.0);

    // Exercise the new hidden plan in recording, hashing and replay, not only
    // the generic encounter state before the probe exists.
    let rec = recording(s.app.world());
    let mut replay = pinger::testing::headless_app_with(&pinger::LaunchOptions {
        mode: pinger::RuntimeMode::HeadlessCpu,
        seed: 5,
        ..Default::default()
    });
    let ticks = install_replay(&mut replay, &rec).expect("install");
    step_fixed(&mut replay, ticks);
    assert_eq!(
        rec.first_divergence(replay.world().resource::<WorldChecksum>().history()),
        None
    );
}

#[test]
fn restarting_machinery_during_aftermath_reveals_the_hull_again() {
    let mut s = Scenario::new_with(5, &near_spawn(), dark());
    no_q316(&mut s);
    s.step(3 * HZ);
    s.act(ping(PingKind::Sweep));
    s.step(2 * HZ);
    s.act(ping(PingKind::Tick));
    s.run_until(
        |s| s.creature(1).brain.state() == BrainState::LoseInterest,
        90 * HZ,
    )
    .expect("silence loses the contact");
    s.step(4 * HZ);
    assert!(s.contacts().is_empty());
    s.pilot(idle());
    s.run_until(
        |s| {
            s.creature(1).brain.state().engaged()
                || s.creature(1).brain.state() == BrainState::Attack
        },
        10 * HZ,
    )
    .expect("powered machinery gives it fresh evidence");
}

/// Q238 + Q316: the Listener is territorial, not feeding. It knocks before
/// its first bite; a sub that stays as loud as before, beside it, is left
/// alone for the whole warning (however long its draw, Q317), then bitten;
/// after the bite the same again.
#[test]
fn a_sub_that_stays_loud_is_warned_before_each_strike() {
    let mut s = loud(8, &near_spawn());
    s.run_until(|s| s.creature(1).brain.is_wary(), 150 * HZ)
        .expect("a careless, idling sub is warned");
    assert!(s.contacts().is_empty(), "the knock comes before any bite");
    let warned_at = s.tick();
    let fauna = s
        .app
        .world()
        .resource::<Tuned<pinger_fauna::FaunaTuning>>()
        .0
        .clone();
    let b = &fauna.listener.brain;
    // The shortest warning the draws allow (Q317: jitter, impatience).
    let shortest = b.post_strike_warning_s * (1.0 - b.warning_jitter);
    assert!(shortest >= 15.0, "shipped warning: {shortest} s");
    // Nothing changes aboard: scrubber and thrusters keep running.
    s.run_until(|s| !s.contacts().is_empty(), 180 * HZ)
        .expect("a sub that stays in its water is bitten");
    let first = s.contacts()[0].tick;
    let waited_s = (first - warned_at) as f32 / HZ as f32;
    assert!(
        waited_s >= shortest,
        "bitten {waited_s:.1} s after the knock, inside the warning"
    );
    s.run_until(|s| s.contacts().len() > 1, 180 * HZ)
        .expect("and bitten again");
    let gap_s = (s.contacts()[1].tick - first) as f32 / HZ as f32;
    let hold_s = b.attack_hold_s.expect("strike hold");
    assert!(
        gap_s >= hold_s + shortest,
        "the second strike came {gap_s:.1} s after the first, inside the warning"
    );
}

/// Q246: the Listener hardens with the campaign. In a later sector (here
/// the test sector standing in for sector 2) its least warning is the
/// tier's (`fauna.ron` `listener_later_sectors`), shorter than sector 0's.
/// (Without a release distance, so the least is all there is: Q316's
/// release is the same in every sector.)
#[test]
fn in_a_later_sector_the_warning_is_shorter() {
    let warned_s = |index: u32| {
        let mut s = loud(8, &near_spawn());
        s.app
            .world_mut()
            .resource_mut::<Tuned<pinger_fauna::FaunaTuning>>()
            .0
            .listener
            .brain
            .warning_release_m = None;
        // ... and no draws (Q317): the tier's value as written.
        let mut f = s
            .app
            .world_mut()
            .resource_mut::<Tuned<pinger_fauna::FaunaTuning>>();
        f.0.listener.brain.warning_jitter = 0.0;
        f.0.listener.brain.impatient_chance = 0.0;
        let mut layout = s
            .app
            .world_mut()
            .resource_mut::<pinger::trench::SectorLayout>();
        layout.source = pinger::trench::SectorSource::Fallback {
            campaign: pinger_core::Seed(8),
            index,
            attempts: 1,
        };
        s.run_until(|s| s.creature(1).brain.is_wary(), 160 * HZ)
            .expect("a careless, idling sub is warned");
        let from = s.tick();
        s.run_until(|s| !s.creature(1).brain.is_wary(), 40 * HZ)
            .expect("the warning runs out");
        (s.tick() - from) as f32 / HZ as f32
    };
    let fauna = pinger_fauna::FaunaTuning::default();
    let (first, later) = (warned_s(0), warned_s(2));
    let want = |i: u32| fauna.listener_brain(i).post_strike_warning_s;
    assert!((first - want(0)).abs() < 0.5, "sector 0: {first} s");
    assert!((later - want(2)).abs() < 0.5, "sector 2: {later} s");
    assert!(later < first - 3.0, "{later} s against {first} s");
}

/// Q238: the warning holds while the Listener hunts prey beside the sub. A
/// swarm clicking at the hull draws it straight through the sub's water;
/// its body does not hit the hull while it is wary (LLM acceptance run 4:
/// that hit came 8 s after the strike).
#[test]
fn a_wary_listener_chasing_prey_past_the_hull_does_not_hit_it() {
    let mut s = loud(8, &near_spawn());
    s.run_until(|s| !s.contacts().is_empty(), 240 * HZ)
        .expect("a careless, idling sub is hit");
    let first = s.contacts()[0].tick;
    s.run_until(|s| s.creature(1).brain.is_wary(), 10 * HZ)
        .expect("the strike ends and the warning starts");
    let mut engaged = 0;
    // Inside its least time, whatever the sub does.
    for _ in 0..20 * HZ {
        // Clicks from the far side of the sub, each second.
        if s.tick().is_multiple_of(HZ) {
            let sub = s.sub().state.pos;
            let me = s.creature(1).body.pos;
            let beyond = TrenchPos::new(2.0 * sub.x - me.x, 2.0 * sub.y - me.y, sub.z);
            s.hear(
                1,
                pinger_fauna::Heard {
                    emission_kind: pinger_core::EmissionKind::ChattererClick,
                    band: pinger_core::Band::High,
                    origin_estimate: beyond,
                    sigma_m: 1.0,
                    level_db: 90.0,
                    snr_db: 30.0,
                    t_arrival_s: 0.0,
                    duration_s: 0.1,
                },
            );
        }
        s.step(1);
        if s.creature(1).brain.state().engaged() {
            engaged += 1;
        }
    }
    assert!(engaged > 5 * HZ, "it went for the prey: {engaged} ticks");
    let hits: Vec<u64> = s.contacts().iter().map(|c| c.tick).collect();
    assert_eq!(hits, vec![first], "no hit during the warning");
}

/// Whether the hydrophone hears the Listener's warning call right now.
fn warned(s: &Scenario) -> bool {
    s.app
        .world()
        .resource::<pinger::perception::HearingState>()
        .active()
        .any(|c| c.signature_id == "listener.warning" && !c.is_self && c.bearing_deg.is_some())
}

/// Q240: a wary Listener says so. From the end of its strike the pilot
/// hears `listener.warning`, one ongoing cue with a bearing, for as long
/// as the warning lasts; it stops when the warning is over.
#[test]
fn the_pilot_hears_the_warning_for_as_long_as_it_lasts() {
    let mut s = loud(8, &near_spawn());
    assert!(!warned(&s));
    s.run_until(|s| s.creature(1).brain.is_wary(), 160 * HZ)
        .expect("a careless sub is warned");
    assert!(!warned(&s), "not before the call reaches the sub");
    s.run_until(warned, 2 * HZ).expect("the call is heard");
    let mut ids = Vec::new();
    loop {
        s.step(HZ / 2);
        if !s.creature(1).brain.is_wary() {
            break;
        }
        let h = s.app.world().resource::<pinger::perception::HearingState>();
        let id = h
            .active()
            .find(|c| c.signature_id == "listener.warning")
            .map(|c| c.id)
            .expect("heard all through the warning");
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    assert_eq!(ids.len(), 1, "one ongoing cue: {ids:?}");
    // The warning over: the calls stop, and the cue ends.
    s.run_until(|s| !warned(s), 8 * HZ)
        .expect("the cue ends with the warning");
}

/// Q307: a Listener a few metres off is easily "above" by angle. Moss names
/// its warning all the same.
#[test]
fn moss_names_a_near_warning_from_above() {
    let mut s = loud(8, &near_spawn());
    s.run_until(|s| s.creature(1).brain.is_wary(), 160 * HZ)
        .expect("a careless sub is warned");
    let it = s.creature(1).body.pos;
    s.place_sub(TrenchPos::new(it.x + 4.0, it.y, it.z + 3.0));
    s.run_until(warned, 2 * HZ).expect("the call is heard");
    let cue = s
        .app
        .world()
        .resource::<pinger::perception::HearingState>()
        .active()
        .find(|c| c.signature_id == "listener.warning")
        .cloned()
        .expect("the cue");
    assert_eq!(cue.elevation, pinger::perception::Elevation::Above);
    let line = |s: &Scenario| {
        let w = s.app.world();
        let lines = &w.resource::<pinger::flow::GameText>().moss.lines;
        w.resource::<pinger::perception::MossComms>()
            .speaking
            .as_ref()
            .map(|sp| lines[sp.line].id.clone())
    };
    s.run_until(|s| line(s).as_deref() == Some("listener_warning"), 6 * HZ)
        .expect("Moss names the warning");
}

/// The dive counts as one in a campaign's first sector.
fn in_first_sector(s: &mut Scenario) {
    s.app
        .world_mut()
        .resource_mut::<pinger::trench::SectorLayout>()
        .source = pinger::trench::SectorSource::Generated {
        campaign: pinger_core::Seed(8),
        index: 0,
        attempt: 0,
    };
}

/// Q325: in a campaign's first sector the Listener warns, then bites. A sub
/// that stays near and loud after the knock is bitten.
#[test]
fn in_the_first_sector_it_warns_then_bites_a_loud_sub() {
    let mut s = loud(8, &near_spawn());
    in_first_sector(&mut s);
    s.run_until(warned, 150 * HZ)
        .expect("the knock comes first");
    assert!(s.contacts().is_empty(), "no bite without a knock");
    s.run_until(|s| !s.contacts().is_empty(), 240 * HZ)
        .expect("a sub that stays and hums is bitten");
}

/// Q325: ... and a sub that goes dark at the knock is not.
#[test]
fn in_the_first_sector_a_sub_that_goes_dark_is_left_alone() {
    let mut s = loud(8, &near_spawn());
    in_first_sector(&mut s);
    s.run_until(warned, 150 * HZ).expect("the knock");
    s.pilot(dark());
    s.step(240 * HZ);
    assert!(s.contacts().is_empty(), "bitten in the dark");
}

/// Q322's switch, which recordings of 2026-12-22 and 23 have on: the first
/// sector's Listener is heard, never met. The `loud` sub that is bitten
/// (above) hears the knock, again later, and is never bitten.
#[test]
fn with_the_switch_the_first_sectors_listener_is_never_met() {
    let mut s = loud(8, &near_spawn());
    in_first_sector(&mut s);
    s.app
        .world_mut()
        .resource_mut::<Tuned<pinger_fauna::FaunaTuning>>()
        .0
        .listener_first_sector_keeps_distance = true;
    s.run_until(warned, 150 * HZ).expect("the knock is heard");
    let mut calls = 1;
    let mut was = true;
    for _ in 0..240 {
        s.step(HZ);
        let now = warned(&s);
        if now && !was {
            calls += 1;
        }
        was = now;
        let b = &s.creature(1).brain;
        assert!(
            !(b.state().engaged() && b.memory().quarry == pinger_fauna::Quarry::Sub),
            "it came for the sub: {:?}",
            b.state()
        );
    }
    assert!(s.contacts().is_empty(), "never bitten");
    assert!(calls >= 2, "it warns again later: {calls} calls");
}

/// The Listener's ping grace (Q318), seconds, as shipped.
fn ping_grace_s(s: &Scenario) -> f32 {
    s.app
        .world()
        .resource::<Tuned<pinger_fauna::FaunaTuning>>()
        .0
        .listener
        .brain
        .ping_grace_s
}

/// Q318: a Tick sent the moment the knock comes (before the pilot can have
/// heard it) is no answer: the warning holds, and nothing bites.
#[test]
fn a_ping_sent_as_the_knock_comes_does_not_end_it() {
    let mut s = loud(8, &near_spawn());
    s.run_until(|s| s.creature(1).brain.is_wary(), 160 * HZ)
        .expect("a careless sub is warned");
    let grace = ping_grace_s(&s);
    assert!(grace >= 2.0, "shipped grace: {grace} s");
    s.act(ping(PingKind::Tick));
    s.step(secs(grace - 0.5));
    let b = &s.creature(1).brain;
    assert!(b.is_wary(), "the Tick ended the warning: {:?}", b.state());
    assert!(!b.state().engaged(), "{:?}", b.state());
    assert!(s.contacts().is_empty());
}

/// Q240 with Q238's ping rule: a ping ends the warning, and the calls
/// (after the grace, Q318).
#[test]
fn a_ping_ends_the_warning_call() {
    let mut s = loud(8, &near_spawn());
    s.run_until(|s| s.creature(1).brain.is_wary(), 160 * HZ)
        .expect("a careless sub is warned");
    s.run_until(warned, 2 * HZ).expect("the call is heard");
    let grace = ping_grace_s(&s);
    s.run_until(
        |s| s.creature(1).brain.warning_s().is_some_and(|w| w > grace),
        secs(grace + 1.0),
    )
    .expect("past the grace, still wary");
    s.act(ping(PingKind::Tick));
    s.run_until(|s| !s.creature(1).brain.is_wary(), 2 * HZ)
        .expect("the ping ends the warning");
    let calls_after = s.tick();
    s.run_until(|s| !warned(s), 6 * HZ)
        .expect("no more calls: the cue ends");
    assert!(s.tick() > calls_after);
}

#[test]
fn an_agent_is_told_the_dive_ended() {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, 7);
    cfg.wave_threads = Some(1);
    cfg.tunables.insert(
        CreatureTuning::NAME.into(),
        ron::to_string(&near_spawn()).expect("RON"),
    );
    let mut fauna = pinger_fauna::FaunaTuning::default();
    without_q316(&mut fauna);
    cfg.tunables.insert(
        pinger_fauna::FaunaTuning::NAME.into(),
        ron::to_string(&fauna).expect("RON"),
    );
    let mut session = AgentSession::new(cfg).expect("session");
    session.act(UiCommand::Select { id: "dive".into() });
    session.step(HZ);
    session.act(PilotCommand {
        actions: vec![ping(PingKind::Sweep)],
        ..PilotCommand::default()
    });
    let mut events = Vec::new();
    for _ in 0..150 {
        events.extend(session.step(HZ));
        if session.observe().dive_end.is_some() {
            break;
        }
    }
    events.extend(session.step(HZ));
    let ended: Vec<_> = events
        .iter()
        .filter(|e| matches!(e.kind, GameEventKind::DiveEnded { .. }))
        .collect();
    assert_eq!(ended.len(), 1, "one dive_ended event: {events:?}");
    assert_eq!(
        ended[0].kind,
        GameEventKind::DiveEnded {
            cause: DiveEndCause::Listener
        }
    );
    let end = session.observe().dive_end.expect("dive_end");
    assert_eq!(end.cause, DiveEndCause::Listener);

    // P6-01: the death sequence, then the debrief names the Listener's cause.
    let death_ticks = session
        .world()
        .resource::<Tuned<pinger::flow::FlowTuning>>()
        .death_ticks();
    session.step((end.tick + death_ticks + 2).saturating_sub(session.tick()));
    let debrief = session.observe();
    assert_eq!(debrief.screen, "debrief");
    let line = &pinger::flow::GameText::default().debrief.listener.line;
    assert_eq!(&debrief.ui.expect("ui").body[0], line);
    let report = debrief.debrief.expect("debrief");
    assert_eq!(report.cause, Some(DiveEndCause::Listener));
    assert_eq!(report.hull_pct, 0.0);
}

// --- Determinism and fairness -----------------------------------------------

#[test]
fn deterministic_hashed_and_replays() {
    let go = || {
        let mut s = careless(11, &near_spawn());
        s.run_until(|s| !s.contacts().is_empty(), 150 * HZ)
            .expect("a careless sub is hit");
        s.step(2 * HZ);
        s
    };
    let (a, b) = (go(), go());
    assert!(!a.contacts().is_empty(), "the run exercised a hit");
    assert_eq!(a.creatures(), b.creatures());
    assert_eq!(a.listener_bodies(), b.listener_bodies());
    assert_eq!(a.checksums(), b.checksums());

    // A recording replays bit for bit (the creatures travel in its header).
    let rec = recording(a.app.world());
    assert!(rec.header.tunables.contains_key("creatures"));
    let mut replay = pinger::testing::headless_app_with(&pinger::LaunchOptions {
        mode: pinger::RuntimeMode::HeadlessCpu,
        seed: 11,
        ..Default::default()
    });
    let ticks = install_replay(&mut replay, &rec).expect("install");
    step_fixed(&mut replay, ticks);
    assert_eq!(
        rec.first_divergence(replay.world().resource::<WorldChecksum>().history()),
        None
    );
    let replayed = Scenario { app: replay };
    assert_eq!(replayed.listener_bodies(), a.listener_bodies());
}

#[test]
fn fair_observations_carry_nothing_of_the_listener() {
    let mut s = careless(3, &near_spawn());
    s.run_until(|s| !s.contacts().is_empty(), 60 * HZ)
        .expect("a hit");
    s.step(HZ / 2);
    let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    let json = serde_json::to_string(&obs).expect("json");
    // What the hydrophone hears of it moving is fair (Q60): a cue named for the
    // sound, with a level and a rounded bearing. Nothing else may name it.
    let json = json
        .replace("\"listener.presence\"", "\"<heard>\"")
        .replace("\"listener.warning\"", "\"<heard>\"");
    for word in [
        "oracle",
        "creature",
        "listener",
        "species",
        "brain",
        "interest",
        "hunt",
        "investigate",
        "footprint",
        "absorber",
        "struck",
    ] {
        assert!(!json.contains(word), "{word} leaked: {json}");
    }
    let c = s.creature(1);
    for v in [c.body.pos.x, c.body.pos.y, c.body.pos.z] {
        assert!(
            !json.contains(&v.to_string()),
            "a Listener coordinate leaked"
        );
    }
    // The hit itself is felt, as any knock on the hull would be.
    assert!(obs.impact.is_some(), "the hit is felt");
}
