//! P3-07: clatter charges (decoys), driven headlessly (`headless-cpu`, the
//! ledger only) by scripted `PilotCommand`s on `test_sector`, through the
//! scenario harness `support/ai_scenario.rs`. The sub's start comes from
//! `dive.ron` (`DiveTuning`, a tunable), so every run here replays.
//!
//! * The rack: three charges, a fourth `Decoy` does nothing; the HUD and
//!   the fair observation count them down.
//! * Flight: a charge sinks, lands on the floor (or lodges on a wall) and
//!   never enters rock.
//! * Clicks: 3–6, over about 10 s after arming, at 150 dB from the charge,
//!   as the run seed says; they never make a wave ping (the scope stays
//!   dark). The pilot hears them (`clatter.click`, not self, with a bearing)
//!   and the launch thunk (`clatter.launch`, self).
//! * **The acceptance scenario** (P3-07): a dark sub in chamber B pings
//!   twice, so the Listener resting 40–52 m away comes for it; on the first
//!   ping the pilot throws a charge to the Listener's flank (the sub turned
//!   50° ± 10° off the Listener's bearing). When the charge clicks, the
//!   Listener's target moves to the charge, it never touches the sub, and
//!   stays outside the hull's reach from that first click to the end (it
//!   searches the charge, gives up and goes home). **The control** is the
//!   same script without the throw: the Listener reaches the quiet hull,
//!   which it noses past under Q244. `decoy_and_control_go_opposite_ways` runs a few seeds;
//!   `ai_clatter_decoy_sweep` (ignored) runs 50 of each and prints the
//!   rates: `cargo test --release -p pinger --test ai_clatter -- --ignored ai_clatter_decoy_sweep --nocapture`.
//! * Determinism, checksums and replay; fair observations carry the count
//!   and the cues, never where the charges are; the oracle does.

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use ai_scenario::*;
use bevy::prelude::*;
use pinger::AppState;
use pinger::LaunchOptions;
use pinger::acoustics::AcousticsSystems;
use pinger::agent::observe::{message, observation};
use pinger::ai::creature::obstruction;
use pinger::ai::{CreatureTuning, SpawnPoint, Species};
use pinger::command::PendingCommands;
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::emission::SoundEmitted;
use pinger::perception::{HearingState, HudState};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::tuning::{Tunable, apply_tunable_text};
use pinger::vessel::clatter::click_ticks;
use pinger::vessel::{ClatterState, ClatterTuning, DiveStart, DiveTuning};
use pinger::wave::PendingEmissions;
use pinger_agent_protocol::{Channel, ObsConfig, PilotAction, PilotCommand, PingKind};
use pinger_core::{DensityField, Emission, EmissionKind, Seed, TrenchPos};
use pinger_fauna::{Brain, BrainState};
use pinger_trench::shared_test_sector;

/// Ticks per second.
const HZ: u64 = 60;

/// Every sound recorded so far, with its tick.
#[derive(Resource, Default, Debug, Clone)]
struct SoundLog(Vec<(u64, Emission)>);

fn log_sounds(
    tick: Res<pinger::sim::SimTick>,
    mut r: MessageReader<SoundEmitted>,
    mut log: ResMut<SoundLog>,
) {
    log.0.extend(r.read().map(|s| (tick.0, s.0)));
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

/// A dive of `test_sector` with run seed `seed`, `creatures`, the sub
/// starting at `start` (`dive.ron`; `None`: the spawn) and the levers at
/// `levers`, one tick in. Replayable: everything is a tunable or a command.
fn dive(
    seed: u64,
    creatures: &CreatureTuning,
    start: Option<DiveStart>,
    levers: PilotCommand,
) -> Scenario {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed,
        dive: true,
        ..Default::default()
    });
    Scenario::prepare(&mut app, creatures);
    let text = ron::to_string(&DiveTuning {
        start,
        ..Default::default()
    })
    .expect("dive RON");
    apply_tunable_text(app.world_mut(), DiveTuning::NAME, &text).expect("dive.ron");
    app.init_resource::<SoundLog>()
        .add_systems(FixedUpdate, log_sounds.after(AcousticsSystems::Record));
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(levers);
    run_until(&mut app, in_dive, 10).expect("dive entered");
    step_fixed(&mut app, 1);
    Scenario { app }
}

fn rack(s: &Scenario) -> ClatterState {
    s.app.world().resource::<ClatterState>().clone()
}

fn sounds(s: &Scenario, kind: EmissionKind) -> Vec<(u64, Emission)> {
    s.app
        .world()
        .resource::<SoundLog>()
        .0
        .iter()
        .filter(|(_, e)| e.kind == kind)
        .copied()
        .collect()
}

fn ping(kind: PingKind) -> PilotAction {
    PilotAction::Ping {
        kind,
        aim_deg: None,
    }
}

/// Every cue the hydrophone holds now (active and recent).
fn cues(s: &Scenario) -> Vec<pinger::perception::HeardCue> {
    let h = s.app.world().resource::<HearingState>();
    h.active().chain(h.recent()).copied().collect()
}

fn horizontal(a: TrenchPos, b: TrenchPos) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Chamber A's centre (the spawn, 3040 m; floor 3060 m), facing `heading_deg`.
fn in_a(east: f32, heading_deg: f32) -> Option<DiveStart> {
    let s = spawn();
    Some(DiveStart {
        at: TrenchPos::new(s.x + east, s.y, s.z),
        heading_deg,
    })
}

// --- The rack ----------------------------------------------------------------

#[test]
fn three_charges_and_a_fourth_decoy_does_nothing() {
    let mut s = dive(1, &CreatureTuning::none(), None, dark());
    assert_eq!(rack(&s).remaining, 3);
    assert_eq!(s.app.world().resource::<HudState>().decoys, Some(3));
    for left in [2u8, 1, 0, 0] {
        s.act(PilotAction::Decoy);
        s.step(HZ / 2);
        assert_eq!(rack(&s).remaining, left);
        assert_eq!(s.app.world().resource::<HudState>().decoys, Some(left));
        let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
        assert_eq!(obs.hud.expect("hud").decoys, Some(left));
    }
    assert_eq!(rack(&s).charges.len(), 3, "the fourth throw is a no-op");
    assert_eq!(
        sounds(&s, EmissionKind::ClatterLaunch).len(),
        3,
        "three thunks"
    );
    // Each throw is heard as one of the sub's own sounds.
    let launches: Vec<_> = cues(&s)
        .into_iter()
        .filter(|c| c.signature_id == "clatter.launch")
        .collect();
    assert_eq!(launches.len(), 3, "{launches:?}");
    assert!(
        launches
            .iter()
            .all(|c| c.is_self && c.bearing_deg.is_none())
    );

    // Two in one command: both go (issue order), while any are left.
    let mut s = dive(1, &CreatureTuning::none(), None, dark());
    s.pilot(PilotCommand {
        actions: vec![PilotAction::Decoy, PilotAction::Decoy],
        ..dark()
    });
    s.step(1);
    s.pilot(dark());
    s.step(1);
    assert_eq!(rack(&s).remaining, 1);
    assert_eq!(rack(&s).charges.len(), 2);
}

#[test]
fn the_rack_size_is_a_tunable() {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: 1,
        dive: true,
        ..Default::default()
    });
    Scenario::prepare(&mut app, &CreatureTuning::none());
    apply_tunable_text(app.world_mut(), ClatterTuning::NAME, "(charges: 1)").expect("clatter");
    run_until(&mut app, in_dive, 10).expect("dive");
    step_fixed(&mut app, 1);
    let mut s = Scenario { app };
    assert_eq!(rack(&s).remaining, 1);
    s.act(PilotAction::Decoy);
    s.step(1);
    s.act(PilotAction::Decoy);
    s.step(1);
    assert_eq!((rack(&s).remaining, rack(&s).charges.len()), (0, 1));
}

// --- Flight ------------------------------------------------------------------

/// Run until charge 0 lands (at most `max_s`), checking every tick that it
/// is never inside rock; its resting place.
fn fly_until_landed(s: &mut Scenario, max_s: u64) -> TrenchPos {
    let field = &shared_test_sector().volume;
    for _ in 0..max_s * HZ {
        s.step(1);
        let c = rack(s).charges[0].clone();
        assert!(!field.is_solid(c.pos), "never in rock: {:?}", c.pos);
        if c.landed {
            return c.pos;
        }
    }
    panic!("the charge never landed: {:?}", rack(s).charges[0]);
}

/// Rock within `r` metres of `p` (one of 26 directions).
fn rock_within(p: TrenchPos, r: f32) -> bool {
    let field = &shared_test_sector().volume;
    let mut any = false;
    for dx in [-1.0f32, 0.0, 1.0] {
        for dy in [-1.0f32, 0.0, 1.0] {
            for dz in [-1.0f32, 0.0, 1.0] {
                let d = Vec3::new(dx, dy, dz).normalize_or_zero() * r;
                any |= field.is_solid(TrenchPos::new(p.x + d.x, p.y + d.y, p.z + d.z));
            }
        }
    }
    any
}

#[test]
fn a_charge_sinks_and_settles_on_the_floor() {
    let mut s = dive(2, &CreatureTuning::none(), in_a(0.0, 0.0), dark());
    let start = s.sub().state.pos;
    s.act(PilotAction::Decoy);
    let at = fly_until_landed(&mut s, 30);
    let vol = &shared_test_sector().volume;
    let floor = pinger_trench::column(vol, start.cell())
        .floor_depth(start.z)
        .expect("A has a floor");
    println!("landed at {at:?}; A's floor under the start {floor} m");
    assert!(at.z > start.z + 15.0, "it sank to the floor: {at:?}");
    assert!(
        (at.z - floor).abs() < 1.5,
        "on the floor ({floor} m): {at:?}"
    );
    let ahead = at.y - start.y;
    assert!(
        (15.0..30.0).contains(&ahead),
        "thrown ahead (north): {ahead} m"
    );
    assert!(rock_within(at, 0.3), "resting against the rock");
    let c = rack(&s).charges[0].clone();
    assert!(c.armed(), "landing arms it");
    // It stays put.
    s.step(5 * HZ);
    assert_eq!(rack(&s).charges[0].pos, at);
}

#[test]
fn a_charge_thrown_at_a_wall_lodges_on_it() {
    // 32 m east of A's centre, facing east: A's wall is ~13 m ahead.
    let mut s = dive(3, &CreatureTuning::none(), in_a(32.0, 90.0), dark());
    let start = s.sub().state.pos;
    s.act(PilotAction::Decoy);
    let at = fly_until_landed(&mut s, 30);
    println!("lodged at {at:?}");
    assert!(
        at.z < start.z + 10.0,
        "it hit the wall before the floor: {at:?}"
    );
    assert!(at.x > start.x + 5.0, "ahead, at the wall: {at:?}");
    assert!(rock_within(at, 0.3), "against the rock");
}

// --- Clicks ------------------------------------------------------------------

#[test]
fn clicks_three_to_six_over_ten_seconds_heard_not_seen() {
    let t = ClatterTuning::default();
    for seed in [4u64, 5, 6] {
        let mut s = dive(seed, &CreatureTuning::none(), in_a(0.0, 0.0), dark());
        s.act(PilotAction::Decoy);
        // Cues are kept ~10 s after they end: collect them as they come.
        let mut heard: Vec<pinger::perception::HeardCue> = Vec::new();
        for _ in 0..35 * HZ {
            s.step(1);
            for cue in cues(&s) {
                if cue.signature_id == "clatter.click" && !heard.iter().any(|h| h.id == cue.id) {
                    heard.push(cue);
                }
            }
        }
        let c = rack(&s).charges[0].clone();
        let armed = c.armed_tick.expect("armed");
        assert!(c.spent(), "{c:?}");
        let clicks = sounds(&s, EmissionKind::ClatterClick);
        let ticks: Vec<u64> = clicks.iter().map(|(t, _)| *t).collect();
        println!("seed {seed}: armed at {armed}, clicks at {ticks:?}");
        assert!((3..=6).contains(&clicks.len()), "{}", clicks.len());
        assert!(ticks[0] > armed);
        assert!(
            *ticks.last().expect("clicks") <= armed + 10 * HZ,
            "within 10 s"
        );
        assert_eq!(ticks, click_ticks(Seed(seed), 0, armed, &t), "as seeded");
        for (_, e) in &clicks {
            assert_eq!((e.pos, e.source_level_db), (c.pos, 150.0));
            assert_eq!(e.duration_s, t.click_duration_s);
        }
        // Not a ping: no wave ping, so the scope never lights.
        assert_eq!(s.app.world().resource::<PendingEmissions>().fired, 0);

        // The pilot hears each click from the charge's direction, not as
        // its own sound.
        let sub = s.sub().state.pos;
        assert_eq!(heard.len(), clicks.len(), "every click heard: {heard:?}");
        let truth = (c.pos.x - sub.x).atan2(c.pos.y - sub.y).to_degrees();
        for cue in &heard {
            assert!(!cue.is_self);
            let b = f32::from(cue.bearing_deg.expect("a bearing"));
            let off = (b - truth).rem_euclid(360.0);
            assert!(off.min(360.0 - off) <= 15.0, "bearing {b} vs {truth}");
        }
    }
}

// --- The acceptance scenario -------------------------------------------------

/// splitmix64: the scenario's own seeded variation.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        let unit = (self.next() >> 40) as f32 / (1u64 << 24) as f32;
        lo + (hi - lo) * unit
    }
}

/// One run's setup, drawn from its seed.
#[derive(Debug, Clone, Copy)]
struct Setup {
    /// The sub's start: hovering 8–12 m over chamber B's floor, west of
    /// its centre.
    sub: TrenchPos,
    /// The sub's heading: 50° ± 10° anticlockwise of the Listener's
    /// bearing, so a charge lands on the Listener's flank.
    heading_deg: f32,
    /// Where the Listener rests: 40–52 m from the sub, bearing 90° ± 20°.
    listener: TrenchPos,
}

fn setup(seed: u64) -> Setup {
    let s = shared_test_sector();
    let field = &s.volume;
    let b = &s.chambers[1];
    let body = CreatureTuning::default().listener.extent();
    let clear = pinger::ai::creature::Extent {
        horizontal_m: body.horizontal_m + 1.0,
        vertical_m: body.vertical_m + 1.0,
    };
    let mut mix = Mix(seed ^ 0x5EED_3007);
    loop {
        let sub = TrenchPos::new(
            b.centre.x - 15.0 + mix.range(-5.0, 5.0),
            b.centre.y - 5.0 + mix.range(-5.0, 5.0),
            b.floor_m - mix.range(8.0, 12.0),
        );
        let bearing = 90.0 + mix.range(-20.0, 20.0);
        let d = mix.range(40.0, 52.0);
        let r = bearing.to_radians();
        let listener = TrenchPos::new(
            sub.x + d * r.sin(),
            sub.y + d * r.cos(),
            mix.range(3076.0, 3086.0),
        );
        let heading_deg = (bearing - 50.0 + mix.range(-10.0, 10.0)).round();
        if obstruction(field, sub, 5.0).is_none() && obstruction(field, listener, clear).is_none() {
            return Setup {
                sub,
                heading_deg,
                listener,
            };
        }
    }
}

fn listener_only(at: TrenchPos) -> CreatureTuning {
    CreatureTuning {
        spawn: true,
        spawns: vec![SpawnPoint {
            species: Species::Listener,
            at,
            patrol: Vec::new(),
        }],
        ..CreatureTuning::default().no_prey()
    }
}

/// The window after the throw (or, in the control, the first ping), seconds.
const WINDOW_S: u64 = 75;
/// The Listener this close has come to the sub, metres.
const REACHED_M: f32 = 12.0;

/// How one run went.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Outcome {
    /// Seconds from the first ping to the first hit, if any.
    caught_after_s: Option<f32>,
    /// Seconds from the first ping to the Listener first hearing a click.
    heard_click_after_s: Option<f32>,
    /// Its distance from the sub then, metres.
    range_at_click_m: f32,
    /// Its target came within 8 m (horizontally) of the charge.
    target_on_charge: bool,
    /// Closest it came to the sub after hearing a click, metres.
    min_range_after_m: f32,
    /// Closest it came to the sub at all, metres.
    min_range_m: f32,
    /// Its distance from the sub at the end, metres.
    final_range_m: f32,
    /// It gave up (lost interest) within the window.
    gave_up: bool,
    /// It warned the sub (Q316) before any click reached it.
    knocked: bool,
}

impl Outcome {
    /// Led away: the charge takes its target, buys clearance from the first
    /// heard click to the end, and the search ends. P6-14's longer search
    /// makes a single endpoint distance an unreliable measure of diversion.
    fn led_away(&self) -> bool {
        self.caught_after_s.is_none()
            && self.heard_click_after_s.is_some()
            && self.target_on_charge
            && self.min_range_after_m > REACHED_M
            && self.gave_up
    }

    /// It came for the sub: a hit, (Q244: a hull silent for a few seconds
    /// is rock, nosed and not bitten) right up to it, or (Q316) a knock
    /// at it, which it gives instead of closing in.
    fn reached(&self) -> bool {
        self.caught_after_s.is_some() || self.min_range_m < REACHED_M || self.knocked
    }
}

/// The scripted encounter: a dark sub pings (ping, then a Tick 2 s
/// later); with `decoy`, it throws a charge with the ping.
fn encounter(seed: u64, decoy: bool) -> (Scenario, Outcome) {
    let st = setup(seed);
    let mut s = dive(
        seed,
        &listener_only(st.listener),
        Some(DiveStart {
            at: st.sub,
            heading_deg: st.heading_deg,
        }),
        dark(),
    );
    s.step(HZ);
    s.act(ping(PingKind::Sweep));
    if decoy {
        s.act(PilotAction::Decoy);
    }
    let t0 = s.tick() + 1;
    s.step(2 * HZ);
    s.act(ping(PingKind::Tick));
    let mut out = Outcome {
        min_range_after_m: f32::INFINITY,
        min_range_m: f32::INFINITY,
        ..Outcome::default()
    };
    let secs = |s: &Scenario| (s.tick() - t0) as f32 / HZ as f32;
    while s.tick() < t0 + WINDOW_S * HZ {
        s.step(1);
        let c = s.creature(1);
        let range = s.range(1);
        out.min_range_m = out.min_range_m.min(range);
        if out.caught_after_s.is_none() && !s.contacts().is_empty() {
            out.caught_after_s = Some(secs(&s));
        }
        if out.heard_click_after_s.is_none()
            && c.brain
                .memory()
                .last_heard
                .is_some_and(|h| h.emission_kind == EmissionKind::ClatterClick)
        {
            out.heard_click_after_s = Some(secs(&s));
            out.range_at_click_m = range;
        }
        if out.heard_click_after_s.is_some() {
            out.min_range_after_m = out.min_range_after_m.min(range);
            if let (BrainState::Investigate { target } | BrainState::Hunt { target }, Some(ch)) =
                (c.brain.state(), rack(&s).charges.first())
            {
                out.target_on_charge |= horizontal(target, ch.pos) < 8.0;
            }
        }
        out.gave_up |= c.brain.state() == BrainState::LoseInterest;
        out.knocked |= out.heard_click_after_s.is_none() && c.brain.is_wary();
        if !decoy && out.caught_after_s.is_some() {
            break;
        }
    }
    out.final_range_m = s.range(1);
    (s, out)
}

/// Seeds `1..=n` of the decoy run and the control (in parallel); prints
/// each and the rates; returns (led away, control reached).
fn sweep(n: u64) -> (u64, u64) {
    let results: Vec<(u64, Outcome, Outcome)> = std::thread::scope(|sc| {
        let handles: Vec<_> = (1..=n)
            .map(|seed| sc.spawn(move || (seed, encounter(seed, true).1, encounter(seed, false).1)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("a run panicked"))
            .collect()
    });
    let (mut led, mut caught) = (0, 0);
    for (seed, d, c) in &results {
        println!("seed {seed:3}: decoy   {d:?}\n          control {c:?}");
        led += u64::from(d.led_away());
        caught += u64::from(c.reached());
    }
    println!(
        "clatter decoy: led away in {led}/{n} ({:.0} %); control: reached in {caught}/{n} ({:.0} %)",
        100.0 * led as f64 / n as f64,
        100.0 * caught as f64 / n as f64
    );
    (led, caught)
}

#[test]
fn decoy_and_control_go_opposite_ways() {
    let n = 3;
    let (led, caught) = sweep(n);
    assert_eq!(led, n, "the charge leads the Listener away");
    assert_eq!(caught, n, "without it the Listener comes to the sub");
}

/// The P3-07 acceptance over 50 seeds each, ≥ 80 % both ways.
#[test]
#[ignore = "50 + 50 dives: cargo test --release -p pinger --test ai_clatter -- --ignored ai_clatter_decoy_sweep --nocapture"]
fn ai_clatter_decoy_sweep() {
    let n = 50;
    let (led, caught) = sweep(n);
    assert!(led * 5 >= n * 4, "decoy: led away in {led}/{n} (< 80 %)");
    assert!(
        caught * 5 >= n * 4,
        "control: reached in {caught}/{n} (< 80 %)"
    );
}

// --- Determinism and fairness -----------------------------------------------

/// The decoy run of seed 1, cut at `secs` after the dive starts.
fn short_decoy_run(secs: u64) -> Scenario {
    let st = setup(1);
    let mut s = dive(
        1,
        &listener_only(st.listener),
        Some(DiveStart {
            at: st.sub,
            heading_deg: st.heading_deg,
        }),
        dark(),
    );
    s.step(HZ);
    s.act(ping(PingKind::Sweep));
    s.act(PilotAction::Decoy);
    s.step(2 * HZ);
    s.act(ping(PingKind::Tick));
    s.step(secs * HZ);
    s
}

#[test]
fn deterministic_hashed_and_replays() {
    let (a, b) = (short_decoy_run(20), short_decoy_run(20));
    assert!(
        !sounds(&a, EmissionKind::ClatterClick).is_empty(),
        "the run exercised the clicks"
    );
    assert_eq!(rack(&a), rack(&b));
    assert_eq!(a.creatures(), b.creatures());
    assert_eq!(a.checksums(), b.checksums());

    let rec = recording(a.app.world());
    assert!(rec.header.tunables.contains_key("clatter"));
    assert!(rec.header.tunables.contains_key("dive"));
    let mut replay = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: 1,
        ..Default::default()
    });
    let ticks = install_replay(&mut replay, &rec).expect("install");
    step_fixed(&mut replay, ticks);
    assert_eq!(
        rec.first_divergence(replay.world().resource::<WorldChecksum>().history()),
        None
    );
    assert_eq!(*replay.world().resource::<ClatterState>(), rack(&a));

    // The checksum sees the charges: nudge a landed, spent charge (nothing
    // else depends on it any more) and the next checkpoint differs.
    let quiet = || {
        let mut s = dive(2, &CreatureTuning::none(), in_a(0.0, 0.0), dark());
        s.act(PilotAction::Decoy);
        s.step(35 * HZ);
        assert!(rack(&s).charges[0].spent());
        s
    };
    let (mut x, mut y) = (quiet(), quiet());
    assert_eq!(x.checksums(), y.checksums());
    y.app.world_mut().resource_mut::<ClatterState>().charges[0]
        .pos
        .x += 0.01;
    x.step(2 * HZ);
    y.step(2 * HZ);
    assert_ne!(x.checksums().last(), y.checksums().last());
}

#[test]
fn fair_observations_never_say_where_the_charges_are() {
    let s = short_decoy_run(12);
    let charge = rack(&s).charges[0].clone();
    assert!(charge.armed(), "{charge:?}");
    let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    assert_eq!(obs.hud.as_ref().expect("hud").decoys, Some(2));
    let json = serde_json::to_string(&obs).expect("json");
    assert!(json.contains("\"decoys\":2"), "the count is fair");
    for word in [
        "sinking",
        "armed",
        "spent",
        "landed",
        "launched_tick",
        "next_click",
    ] {
        assert!(!json.contains(word), "{word} leaked: {json}");
    }
    for v in [charge.pos.x, charge.pos.y, charge.pos.z] {
        assert!(!json.contains(&v.to_string()), "a charge coordinate leaked");
    }
    // The oracle has it.
    let msg = message(s.app.world(), Channel::Oracle, &ObsConfig::default());
    let oracle = msg.oracle.expect("oracle");
    assert_eq!(oracle.decoys.len(), 1);
    let d = &oracle.decoys[0];
    assert_eq!(
        (d.x_m, d.y_m, d.z_m),
        (charge.pos.x, charge.pos.y, charge.pos.z)
    );
    assert_eq!(d.state, charge.state_label());
    assert_eq!(d.clicks_left, charge.clicks_left());
}

/// Writes the decoy run of seed `PINGER_CLATTER_SEED` (default 1) as a
/// `.pingrec` to `PINGER_CLATTER_DEMO` (default
/// `target/tmp/clatter-decoy.pingrec`), for watching
/// (`pinger --replay FILE`, `scripts/replay-video.sh FILE OUT.mp4`): it
/// replays from the seed, the tunables and the commands alone.
#[test]
#[ignore = "writes a demo replay: cargo test --release -p pinger --test ai_clatter -- --ignored ai_clatter_write_demo"]
fn ai_clatter_write_demo() {
    let seed = std::env::var("PINGER_CLATTER_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let path = std::env::var("PINGER_CLATTER_DEMO")
        .unwrap_or_else(|_| concat!(env!("CARGO_TARGET_TMPDIR"), "/clatter-decoy.pingrec").into());
    let (s, out) = encounter(seed, true);
    println!("seed {seed}: {out:?}");
    assert!(out.led_away());
    if let Some(dir) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(dir).expect("demo dir");
    }
    recording(s.app.world()).save(&path).expect("save");
    println!("wrote {path}");
}
