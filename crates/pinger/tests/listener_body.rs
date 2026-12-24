//! P3-06a: the Listener's body effects in a real dive (`headless-cpu`, and
//! `headless-gpu` for the `gpu_` test), driven through `build_app` and
//! `PendingCommands`, with the body moved by script (its brain comes later).
//!
//! * Acoustic absence: a body in the slice ahead of the sub swallows a Sweep
//!   (its skin glows, Q334: `creature_echoes.rs`) and leaves the wall behind
//!   it dark while the walls beside it light;
//!   moving it away restores the wall's echo.
//! * Ghost presence: a body 30 m below draws its projected outline in amber
//!   and gives a fathometer blip ~27 m down (its top face); 60 m below,
//!   neither.
//! * Contact: one heavy hull hit, then a cooldown.
//! * Determinism, replay, and the fair observation never carrying the body.
//!
//! `gpu_` tests need an adapter (`PINGER_GPU_TESTS=1 scripts/check.sh`);
//! `perf_` tests are `#[ignore]`d (`cargo test --release -p pinger --test
//! listener_body -- --ignored perf_ --nocapture`).

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use bevy::prelude::*;
use pinger::ai::{
    CreatureTuning, ListenerBody, ListenerBodySystems, ListenerBodyTuning, ListenerContact,
    ListenerOverlay, set_creature_tuning,
};
use pinger::command::PendingCommands;
use pinger::crt::CrtTuning;
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::perception::{EchoSurface, Fathometer, ImpactObservation, ImpactSeverity};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::trench::SliceStream;
use pinger::tuning::Tuned;
use pinger::vessel::{HullImpact, Vessel};
use pinger::wave::{CpuWave, PhosphorField, WaveTick};
use pinger::{AppState, LaunchOptions, SimTick};
use pinger_acoustics::phosphor::PhosphorTuning;
use pinger_agent_protocol::{PilotAction, PingKind};
use pinger_core::{CellCoord, MaterialId, TrenchPos};
use pinger_trench::shared_test_sector;

mod common;

/// Chamber A's centre (the spawn): open 3020-3060 m, radius 45 m.
fn chamber_a() -> TrenchPos {
    shared_test_sector().spawn
}

/// Chamber B's centre at 3055 m: open 3045-3095 m, so 40 m of water below.
fn chamber_b() -> TrenchPos {
    let c = shared_test_sector().chambers[1].centre;
    TrenchPos::new(c.x, c.y, 3055.0)
}

/// A dive with no creatures: these tests move their own body by script (the
/// default world's Listener, P3-06, would be a second body).
fn launch(mode: RuntimeMode, seed: u64) -> App {
    creature_free(headless_app_with(&LaunchOptions {
        mode,
        seed,
        dive: true,
        ..Default::default()
    }))
}

fn creature_free(mut app: App) -> App {
    set_creature_tuning(app.world_mut(), &CreatureTuning::none()).expect("creatures.ron");
    app
}

/// Enter the dive and put the sub at rest at `pos`, facing north, then let
/// the window and the slices settle.
fn dive_to(app: &mut App, pos: TrenchPos) {
    run_until(
        app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(app, 1);
    let mut q = app.world_mut().query::<&mut Vessel>();
    let mut v = q.single_mut(app.world_mut()).expect("one sub");
    v.state.pos = pos;
    v.state.vel = Vec3::ZERO;
    v.state.heading = 0.0;
    step_fixed(app, 5);
}

/// Put the sub at `pos`, at rest (keeps its heading).
fn place_sub(app: &mut App, pos: TrenchPos) {
    let mut q = app.world_mut().query::<&mut Vessel>();
    let mut v = q.single_mut(app.world_mut()).expect("one sub");
    v.state.pos = pos;
    v.state.vel = Vec3::ZERO;
}

fn ping(app: &mut App, kind: PingKind) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind,
            aim_deg: None,
        });
}

fn tuning(app: &App) -> ListenerBodyTuning {
    app.world().resource::<Tuned<ListenerBodyTuning>>().0
}

/// A body lying east-west, `ahead` metres north of `at` and `dz` below it.
fn body(app: &App, at: TrenchPos, ahead: f32, dz: f32) -> ListenerBody {
    ListenerBody::new(
        7,
        TrenchPos::new(at.x, at.y + ahead, at.z + dz),
        FRAC_PI_2,
        &tuning(app),
    )
}

fn set_body(app: &mut App, b: ListenerBody) {
    let mut q = app.world_mut().query::<&mut ListenerBody>();
    match q.single_mut(app.world_mut()) {
        Ok(mut old) => *old = b,
        Err(_) => {
            app.world_mut().spawn(b);
        }
    }
}

/// The brightest green each cell showed over `ticks` ticks (CPU backend),
/// keyed by world cell.
fn max_green(app: &mut App, ticks: u64) -> (u32, CellCoord, Vec<f32>) {
    let mut best: Option<(u32, CellCoord, Vec<f32>)> = None;
    for _ in 0..ticks {
        step_fixed(app, 1);
        let g = app
            .world()
            .resource::<PhosphorField>()
            .grid()
            .expect("CPU phosphor");
        let b = best.get_or_insert_with(|| (g.n(), g.origin(), vec![0.0; g.texels().len()]));
        assert_eq!(b.1, g.origin(), "the sub stays put");
        for (m, t) in b.2.iter_mut().zip(g.texels()) {
            *m = m.max(t.green);
        }
    }
    best.expect("ticks > 0")
}

/// Sum of `glow` over world cells `x0..x1` × `y0..y1`.
fn region(
    glow: &(u32, CellCoord, Vec<f32>),
    x: std::ops::Range<i32>,
    y: std::ops::Range<i32>,
) -> f32 {
    let (n, _, v) = glow;
    let mut sum = 0.0;
    for wy in y {
        for wx in x.clone() {
            sum += v[CellCoord::new(wx, wy).toroidal_index(*n)];
        }
    }
    sum
}

/// What a Sweep north from chamber A's centre lights over 1.5 s, with the
/// body (if any) placed first.
fn sweep_glow(b: Option<(f32, f32)>) -> ((u32, CellCoord, Vec<f32>), App) {
    let mut app = launch(RuntimeMode::HeadlessCpu, 1);
    // The creature holds still (Q303), so what the Sweep leaves dark can be
    // checked cell by cell.
    {
        let mut t = app.world_mut().resource_mut::<Tuned<ListenerBodyTuning>>();
        t.0.silhouette.swing_m = 0.0;
        t.0.silhouette.swim_idle_hz = 0.0;
    }
    dive_to(&mut app, chamber_a());
    if let Some((ahead, dz)) = b {
        let b = body(&app, chamber_a(), ahead, dz);
        set_body(&mut app, b);
    }
    step_fixed(&mut app, 2);
    ping(&mut app, PingKind::Sweep);
    (max_green(&mut app, 90), app)
}

/// Regions of chamber A (centre (110, 256), north wall at y ≈ 301):
/// the wall behind the body 24 m north (the thick part of the
/// creature, Q303: its thin tail to the west shadows little), and the walls
/// 25-40° to each side.
struct Regions {
    behind: f32,
    west: f32,
    east: f32,
}

/// Sum of `glow` over `cells`.
fn glow_over(glow: &(u32, CellCoord, Vec<f32>), cells: &[CellCoord]) -> f32 {
    let (n, _, v) = glow;
    cells.iter().map(|c| v[c.toroidal_index(*n)]).sum()
}

fn regions(glow: &(u32, CellCoord, Vec<f32>)) -> Regions {
    let c = chamber_a();
    let (cx, cy) = (c.x as i32, c.y as i32);
    Regions {
        // Wall cells straight behind it (its thick part lies from 4 m west to
        // 11 m east of the body's centre, the body heading east).
        behind: region(glow, cx - 1..cx + 9, cy + 38..cy + 47),
        west: region(glow, cx - 32..cx - 20, cy + 28..cy + 44),
        east: region(glow, cx + 20..cx + 32, cy + 28..cy + 44),
    }
}

/// A Sweep into a body in the slice: the wall behind it stays dark, the
/// body's own skin glows, the walls beside it light as without it.
#[test]
fn a_body_in_the_slice_swallows_the_sweep() {
    let (open, _) = sweep_glow(None);
    let (hidden, app) = sweep_glow(Some((24.0, 0.0)));
    let (o, h) = (regions(&open), regions(&hidden));
    let body = app
        .world()
        .resource::<ListenerOverlay>()
        .absence_cells()
        .to_vec();
    assert!(body.len() > 60, "{} body cells", body.len());
    let (o_inside, h_inside) = (glow_over(&open, &body), glow_over(&hidden, &body));
    eprintln!(
        "behind {:.2} -> {:.2}, inside {:.2} -> {:.2}, west {:.2} -> {:.2}, east {:.2} -> {:.2}",
        o.behind, h.behind, o_inside, h_inside, o.west, h.west, o.east, h.east
    );
    assert!(o.behind > 5.0, "the wall behind lights without the body");
    assert!(h.behind < 0.2 * o.behind, "the wall behind stays dark");
    assert!(o_inside > 0.5, "the open water there shows the front");
    assert!(h_inside > o_inside, "and its skin answers the ping (Q334)");
    for (a, b) in [(o.west, h.west), (o.east, h.east)] {
        assert!(a > 2.0 && b > 0.5 * a, "the walls beside it still light");
    }
    // The material in the CPU field is the absorber over the footprint.
    let grid = app
        .world()
        .resource::<CpuWave>()
        .grid()
        .expect("CPU grid")
        .clone();
    let c = chamber_a();
    let centre = CellCoord::new(c.x as i32, c.y as i32 + 24);
    assert_eq!(
        grid.cell(centre).map(|c| c.material),
        Some(MaterialId::Absorber as u8)
    );
}

/// Moving the body away gives the cells back their streamed material, and
/// the next Sweep lights the wall behind again.
#[test]
fn moving_the_body_away_restores_the_echo() {
    let (open, _) = sweep_glow(None);
    let (_, mut app) = sweep_glow(Some((24.0, 0.0)));
    // Away: 60 m deeper.
    let mut b = body(&app, chamber_a(), 24.0, 0.0);
    b.pos.z += 60.0;
    set_body(&mut app, b);
    step_fixed(&mut app, 1);
    let stream = app.world().resource::<SliceStream>();
    let pure = stream.active().expect("active").clone();
    let grid = app.world().resource::<CpuWave>().grid().expect("CPU grid");
    assert_eq!(
        grid.material(),
        &pure[..],
        "the CPU material is the stream's again"
    );
    assert!(
        app.world()
            .resource::<ListenerOverlay>()
            .absence_cells()
            .is_empty()
    );
    // Let the last glow die, then sweep again.
    step_fixed(&mut app, 150);
    ping(&mut app, PingKind::Sweep);
    let again = regions(&max_green(&mut app, 90));
    let o = regions(&open);
    eprintln!(
        "behind: open {:.2}, after moving away {:.2}",
        o.behind, again.behind
    );
    assert!(
        again.behind > 0.7 * o.behind,
        "the wall behind lights again"
    );
}

/// The CPU backend keeps the overlay through scrolls and depth resamples:
/// with the sub creeping and sinking and the body following, the CPU field's
/// material is always the tick's overlaid snapshot, with the absorber under
/// the body's centre.
#[test]
fn the_overlay_survives_scrolls_and_resamples_in_the_backend() {
    let mut app = launch(RuntimeMode::HeadlessCpu, 1);
    let mut sub = chamber_a();
    dive_to(&mut app, sub);
    let mut b = body(&app, sub, 22.0, 0.0);
    let (mut patched, resamples0) = (0, app.world().resource::<SliceStream>().stats().resamples);
    for _ in 0..120 {
        sub.x -= 0.04;
        sub.y += 0.03;
        sub.z += 0.015;
        b.pos = TrenchPos::new(b.pos.x + 0.02, b.pos.y + 0.03, sub.z);
        place_sub(&mut app, sub);
        set_body(&mut app, b);
        step_fixed(&mut app, 1);
        let w = app.world();
        let tick = w.resource::<WaveTick>();
        let s = tick.streamed.as_ref().expect("diving");
        patched += s.patched.len();
        let grid = w.resource::<CpuWave>().grid().expect("CPU grid");
        assert_eq!(grid.material(), &s.window[..]);
        let centre = CellCoord::from_world(Vec2::new(b.pos.x, b.pos.y));
        assert_eq!(
            grid.cell(centre).map(|c| c.material),
            Some(MaterialId::Absorber as u8)
        );
    }
    let stats = app.world().resource::<SliceStream>().stats();
    assert!(stats.resamples > resamples0 + 3, "{stats:?}");
    assert!(
        stats.scrolls >= 5 && patched > 10,
        "{stats:?}, {patched} patches"
    );
}

/// Count amber texels within `r` metres of `b`'s footprint (the creature's
/// outline lies inside it) and elsewhere (CPU backend, this tick).
fn amber_near(app: &App, b: &ListenerBody, r: f32) -> (usize, usize) {
    let g = app
        .world()
        .resource::<PhosphorField>()
        .grid()
        .expect("CPU phosphor");
    let (n, origin) = (g.n() as i32, g.origin());
    let fp = b.footprint();
    let (mut near, mut far) = (0, 0);
    for (i, t) in g.texels().iter().enumerate() {
        if t.amber <= 0.0 {
            continue;
        }
        let s = IVec2::new(i as i32 % n, i as i32 / n);
        let w = origin.0 + (s - origin.0).rem_euclid(IVec2::splat(n));
        let p = CellCoord(w).center();
        if fp.grown(r).contains(p) {
            near += 1;
        } else {
            far += 1;
        }
    }
    (near, far)
}

/// A ping from chamber B with a body `dz` m below, 20 m south: the amber
/// along its projected outline (most lit over 1.5 s) and the fathometer's
/// floor blips.
fn ghost_run(dz: f32) -> (usize, Vec<f32>, Vec<f32>) {
    let mut app = launch(RuntimeMode::HeadlessCpu, 1);
    let at = chamber_b();
    dive_to(&mut app, at);
    let b = body(&app, at, -20.0, dz);
    set_body(&mut app, b);
    step_fixed(&mut app, 2);
    let (before, _) = amber_near(&app, &b, 3.0);
    assert_eq!(before, 0, "nothing amber before the ping");
    ping(&mut app, PingKind::Tick);
    let mut near = 0;
    let mut floors = Vec::new();
    for _ in 0..90 {
        step_fixed(&mut app, 1);
        near = near.max(amber_near(&app, &b, 3.0).0);
        for blip in &app.world().resource::<Fathometer>().state().blips {
            if blip.surface == EchoSurface::Floor && !floors.contains(&blip.depth_m) {
                floors.push(blip.depth_m);
            }
        }
    }
    let sub_z = app.world().resource::<Fathometer>().state().depth_m;
    let offsets = floors.iter().map(|d| d - sub_z).collect();
    (near, floors, offsets)
}

/// The ghost acceptance: 30 m below, an amber outline and a blip ~27-30 m
/// down; 60 m below, neither.
#[test]
fn a_body_below_shows_as_a_ghost_outline_and_a_sounder_blip() {
    let (near, floors, offsets) = ghost_run(30.0);
    eprintln!(
        "30 m below: {near} amber texels on the outline; floor blips {floors:?} ({offsets:?} m)"
    );
    assert!(near > 20, "the projected outline is lit amber: {near}");
    assert!(
        offsets.iter().any(|o| (25.0..=31.0).contains(o)),
        "a blip at the body's depth: {offsets:?}"
    );
    let (near, floors, offsets) = ghost_run(60.0);
    eprintln!(
        "60 m below: {near} amber texels on the outline; floor blips {floors:?} ({offsets:?} m)"
    );
    assert_eq!(near, 0, "no outline");
    assert!(
        !offsets
            .iter()
            .any(|o| (25.0..=31.0).contains(o) || (55.0..=61.0).contains(o)),
        "no body blip: {offsets:?}"
    );
}

/// Q303: there is no depth at which a close body draws nothing. 8 m below
/// (just out of the slice, where it drew nothing before) it is an amber
/// outline like a body further off. (20 m to the side it is outside the
/// sounder's beam at that depth, so no blip; the beam is unit-tested.)
#[test]
fn a_body_just_out_of_the_slice_is_a_ghost_outline_too() {
    let (near, floors, offsets) = ghost_run(8.0);
    eprintln!(
        "8 m below: {near} amber texels on the outline; floor blips {floors:?} ({offsets:?} m)"
    );
    assert!(near > 20, "the projected outline is lit amber: {near}");
    assert!(
        !offsets.iter().any(|o| (3.0..=9.0).contains(o)),
        "outside the beam: {offsets:?}"
    );
}

#[derive(Resource, Default)]
struct Contacts(Vec<ListenerContact>, Vec<HullImpact>);

fn collect_contacts(
    mut c: MessageReader<ListenerContact>,
    mut h: MessageReader<HullImpact>,
    mut out: ResMut<Contacts>,
) {
    out.0.extend(c.read().copied());
    out.1.extend(h.read().copied());
}

/// One heavy hit, then nothing for the cooldown, then another; never from
/// beyond the depth band.
#[test]
fn contact_hits_once_per_cooldown() {
    let mut app = launch(RuntimeMode::HeadlessCpu, 1);
    // The breached sub stays in the dive past the second cooldown (P6-01:
    // the debrief would follow the 4 s death sequence).
    pinger::tuning::apply_tunable_text(app.world_mut(), "flow", "(death_sequence_s: 30.0)")
        .expect("flow override");
    // A test of the cooldown and the clamp: two hits breach the hull at 50 %
    // (the shipped 33 % is Q222).
    pinger::tuning::apply_tunable_text(
        app.world_mut(),
        "listener_body",
        "(contact_damage_pct: 50.0)",
    )
    .expect("listener_body override");
    app.init_resource::<Contacts>().add_systems(
        FixedUpdate,
        collect_contacts.after(ListenerBodySystems::Contact),
    );
    dive_to(&mut app, chamber_a());
    let t = tuning(&app);
    let hull = |app: &mut App| {
        let mut q = app.world_mut().query::<&Vessel>();
        q.single(app.world()).expect("sub").resources.hull_pct
    };
    // Just below the band: nothing.
    let b = body(&app, chamber_a(), 5.0, t.absence_band_m + 1.0);
    set_body(&mut app, b);
    step_fixed(&mut app, 30);
    assert_eq!(hull(&mut app), 100.0);
    assert!(app.world().resource::<Contacts>().0.is_empty());

    // Overlapping the bow, in the band.
    let b = body(&app, chamber_a(), 5.0, 2.0);
    set_body(&mut app, b);
    step_fixed(&mut app, 1);
    let tick = app.world().resource::<SimTick>().0;
    assert_eq!(hull(&mut app), 50.0, "one hit costs half the hull");
    let c = app.world().resource::<Contacts>();
    assert_eq!(c.0.len(), 1);
    assert_eq!(c.0[0].tick, tick);
    assert_eq!(c.0[0].damage_pct, 50.0);
    assert_eq!(c.1.len(), 1, "one hull impact");
    assert!(c.1[0].normal.y < -0.9, "from ahead: {:?}", c.1[0].normal);
    let felt = *app.world().resource::<ImpactObservation>();
    assert_eq!(felt.count, 1);
    let last = felt.last.expect("felt");
    assert_eq!(last.severity, ImpactSeverity::Damaging);
    assert_eq!(last.tick, tick);

    // Still overlapping: nothing more for the cooldown.
    let cooldown = t.cooldown_ticks();
    step_fixed(&mut app, cooldown - 1);
    assert_eq!(app.world().resource::<Contacts>().0.len(), 1);
    assert_eq!(hull(&mut app), 50.0);
    step_fixed(&mut app, 1);
    assert_eq!(
        app.world().resource::<Contacts>().0.len(),
        2,
        "again after the cooldown"
    );
    assert_eq!(hull(&mut app), 0.0);
    // Nothing left to lose: a third hit costs 0 (the hull clamps).
    step_fixed(&mut app, cooldown);
    let c = app.world().resource::<Contacts>();
    assert_eq!(c.0.len(), 3);
    assert_eq!(c.0[2].damage_pct, 0.0);
    assert_eq!(hull(&mut app), 0.0);
}

/// The scripted Listener for the determinism runs: appears on tick 40 in the
/// slice ahead of the sub, drifts east at 1.5 m/s, sinks 20 m from tick 200.
fn script(
    tick: Res<SimTick>,
    tuning: Res<Tuned<ListenerBodyTuning>>,
    mut commands: Commands,
    mut q: Query<&mut ListenerBody>,
) {
    let t = tick.0;
    let a = chamber_a();
    let dx = 1.5 * t.saturating_sub(40) as f32 / 60.0;
    let dz = if t >= 200 { 25.0 } else { 0.0 };
    let pos = TrenchPos::new(a.x - 20.0 + dx, a.y + 22.0, a.z + dz);
    match q.single_mut() {
        Ok(mut b) => b.pos = pos,
        Err(_) if t >= 40 => {
            commands.spawn(ListenerBody::new(3, pos, FRAC_PI_2 * 0.8, &tuning));
        }
        Err(_) => {}
    }
}

fn scripted(seed: u64, dive: bool) -> App {
    let mut app = creature_free(headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed,
        dive,
        ..Default::default()
    }));
    app.add_systems(
        FixedUpdate,
        script
            .run_if(in_state(AppState::Dive))
            .before(ListenerBodySystems::Contact),
    );
    app
}

/// Pings every 50 ticks while the scripted body drifts through the slice and
/// sinks into the ghost band.
fn drive(app: &mut App) -> Vec<pinger_agent_protocol::Checkpoint> {
    for block in 0..6 {
        ping(
            app,
            if block % 2 == 0 {
                PingKind::Sweep
            } else {
                PingKind::Tick
            },
        );
        step_fixed(app, 50);
    }
    app.world().resource::<WorldChecksum>().history().to_vec()
}

#[test]
fn determinism_and_replay_with_a_body() {
    let mut a = scripted(5, true);
    let ca = drive(&mut a);
    let cb = drive(&mut scripted(5, true));
    assert_eq!(ca.len(), 5);
    assert_eq!(
        ca, cb,
        "same seed, same commands, same body: same checksums"
    );
    let stats = a.world().resource::<ListenerOverlay>().stats();
    assert!(stats.rebuilds > 5 && stats.ghost_rebuilds > 0, "{stats:?}");
    // Without the body the checksums differ from its first tick on (40).
    let mut plain = creature_free(headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: 5,
        dive: true,
        ..Default::default()
    }));
    let cp = drive(&mut plain);
    assert!(ca.iter().zip(&cp).all(|(x, y)| x.checksum != y.checksum));

    // The recording replays with the same script.
    let rec = recording(a.world());
    let mut replay = scripted(rec.header.seed, false);
    let ticks = install_replay(&mut replay, &rec).expect("install replay");
    step_fixed(&mut replay, ticks);
    let got = replay
        .world()
        .resource::<WorldChecksum>()
        .history()
        .to_vec();
    assert_eq!(rec.first_divergence(&got), None);
}

/// The fair observation never carries the body: its coordinates appear
/// nowhere in the JSON, in the slice or in the ghost band.
#[test]
fn fair_observation_never_carries_the_body() {
    use pinger::agent::observe::observation;
    use pinger::perception::ScopeCapture;
    use pinger_agent_protocol::{Channel, ObsConfig};
    let mut app = launch(RuntimeMode::HeadlessCpu, 1);
    app.world_mut().insert_resource(ScopeCapture::EveryTick);
    let at = chamber_b();
    dive_to(&mut app, at);
    // Distinctive coordinates (exact in f32).
    let mut b = body(&app, at, -20.0, 0.0);
    b.pos.x = 301.8125;
    b.pos.y = 347.6875;
    let marks = ["301.81", "347.68", "3085.34", "3055.34"];
    for dz in [0.34375, 30.34375] {
        b.pos.z = at.z + dz;
        set_body(&mut app, b);
        step_fixed(&mut app, 2);
        ping(&mut app, PingKind::Sweep);
        step_fixed(&mut app, 60);
        let cfg = ObsConfig {
            scope: true,
            ..ObsConfig::default()
        };
        let json =
            serde_json::to_string(&observation(app.world(), Channel::Fair, &cfg)).expect("json");
        for m in marks {
            assert!(!json.contains(m), "{m} in the fair observation");
        }
        for key in ["listener", "absorber"] {
            assert!(
                !json.to_lowercase().contains(key),
                "{key} in the fair observation"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter)
// ---------------------------------------------------------------------------

/// `f16` bits to `f32` (the display texture is `rgba16float`).
fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((bits >> 10) & 0x1f);
    let frac = f32::from(bits & 0x3ff);
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 => {
            if frac == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => sign * (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

#[derive(Resource, Default, Clone)]
struct ReadbackData(Arc<std::sync::Mutex<Option<Vec<u8>>>>);

/// Read the phosphor display texture back (`[green, amber, contact]` per
/// storage cell: `PhosphorTexel::display`), stepping ticks with `step` until
/// it arrives.
fn read_display(app: &mut App, step: &mut impl FnMut(&mut App)) -> Vec<[f32; 3]> {
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    let image = app
        .world()
        .resource::<pinger::wave::WavePhosphorImage>()
        .0
        .clone();
    let slot = ReadbackData::default();
    let sink = slot.0.clone();
    let reader = app
        .world_mut()
        .spawn(Readback::texture(image))
        .observe(move |event: On<ReadbackComplete>| {
            *sink.lock().expect("lock") = Some(event.data.clone());
        })
        .id();
    for _ in 0..20 {
        step(app);
        if let Some(bytes) = slot.0.lock().expect("lock").take() {
            app.world_mut().despawn(reader);
            return bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|t| {
                    let r = u16::from_le_bytes([t[0], t[1]]);
                    let g = u16::from_le_bytes([t[2], t[3]]);
                    let b = u16::from_le_bytes([t[4], t[5]]);
                    [f16_to_f32(r), f16_to_f32(g), f16_to_f32(b)]
                })
                .collect();
        }
    }
    panic!("display texture readback never completed");
}

/// CPU and GPU agree with a body present: the body moves through the slice
/// (patches every few ticks) while the window scrolls and resamples and a
/// Sweep and a ping run, then sinks into
/// the ghost band (amber); the GPU display texture matches the CPU reference
/// run on the same tick inputs, within the P1-09 tolerance: the walls' green,
/// the amber, and the body's outline in its own channel (Q303).
#[test]
#[ignore = "needs a GPU"]
fn gpu_listener_body_matches_the_cpu_reference() {
    use pinger::wave::WaveClock;
    use pinger_acoustics::fdtd::FdtdParams;
    use pinger_acoustics::fixtures::test_cavern;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let name = "gpu_listener_body_matches_the_cpu_reference";
    let built = catch_unwind(AssertUnwindSafe(|| launch(RuntimeMode::HeadlessGpu, 1)));
    let mut app = match built {
        Ok(app)
            if app
                .world()
                .contains_resource::<bevy::render::renderer::RenderDevice>() =>
        {
            app
        }
        _ => {
            eprintln!("{name}: no GPU adapter; skipped");
            return;
        }
    };
    app.world_mut()
        .insert_resource(Tuned(CrtTuning::default().effects_off()));
    let at = chamber_a();
    dive_to(&mut app, at);
    let mut b = body(&app, at, 24.0, 0.0);
    set_body(&mut app, b);

    let w = app.world();
    let fdtd = w.resource::<Tuned<FdtdParams>>().0;
    let palette = w
        .resource::<Tuned<pinger_core::MaterialPalette>>()
        .0
        .clone();
    let tuning: PhosphorTuning = w.resource::<Tuned<PhosphorTuning>>().0;
    let cavern = test_cavern();
    let mut cpu = None;
    let mut patched = 0usize;
    let mut step = |app: &mut App| {
        step_fixed(app, 1);
        let t = app.world().resource::<WaveTick>().0.clone();
        patched += t.streamed.as_ref().map_or(0, |s| s.patched.len());
        common::CpuReference::apply(&mut cpu, &t, fdtd, &palette, &tuning, &cavern);
    };
    step(&mut app);
    ping(&mut app, PingKind::Sweep);
    let mut sub = at;
    for i in 0..90 {
        // The body drifts east at 3 m/s; the sub creeps east (scrolls) and
        // sinks 0.72 m/s (a depth resample every few ticks), the body with it.
        b.pos.x += 0.05;
        sub.x += 0.03;
        sub.z += 0.012;
        b.pos.z = sub.z;
        place_sub(&mut app, sub);
        set_body(&mut app, b);
        if i == 45 {
            ping(&mut app, PingKind::Sweep);
        }
        step(&mut app);
    }
    // Into the ghost band below, and a ping for the amber.
    b.pos.z += 30.0;
    set_body(&mut app, b);
    step(&mut app);
    ping(&mut app, PingKind::Sweep);
    for _ in 0..40 {
        step(&mut app);
    }
    app.world_mut().resource_mut::<WaveClock>().paused = true;
    for _ in 0..5 {
        step(&mut app);
    }
    let gpu = read_display(&mut app, &mut step);
    let cpu = cpu.expect("cpu ran");
    let tx = cpu.phosphor.texels();
    assert_eq!(gpu.len(), tx.len());
    let peak = tx.iter().fold(0.0f32, |m, t| m.max(t.green));
    let tol = 2e-3 * peak + 1e-3;
    let lit_green = tx.iter().filter(|t| t.green > tol).count();
    let lit_amber = tx.iter().filter(|t| t.amber > 0.0).count();
    let green_off = gpu
        .iter()
        .zip(tx)
        .filter(|(g, c)| (g[0] - c.wall_green()).abs() > tol)
        .count();
    let lit_contact = tx.iter().filter(|t| t.contact() > tol).count();
    let contact_off = gpu
        .iter()
        .zip(tx)
        .filter(|(g, c)| (g[2] - c.contact()).abs() > tol)
        .count();
    let amber_off = gpu
        .iter()
        .zip(tx)
        .filter(|(g, c)| (g[1] - c.amber).abs() > 2e-3 * c.amber.max(0.01))
        .count();
    eprintln!(
        "{name}: {patched} patches; peak green {peak}, {lit_green} green and {lit_amber} amber \
         texels on the CPU; {green_off} green and {amber_off} amber texels differ; \
         {lit_contact} outline texels, {contact_off} differ"
    );
    assert!(
        patched > 10,
        "the body moved through the slice: {patched} patches"
    );
    assert!(lit_green > 500 && lit_amber > 10, "something to compare");
    assert!(green_off <= 10, "{green_off} green texels differ");
    assert!(lit_contact > 20, "the body's outline glows: {lit_contact}");
    assert!(contact_off <= 2, "{contact_off} outline texels differ");
    assert!(
        amber_off <= lit_amber / 50 + 2,
        "{amber_off} amber texels differ"
    );
}

// ---------------------------------------------------------------------------
// Cost
// ---------------------------------------------------------------------------

/// What writing and restoring the overlay costs per tick (`--release`): the
/// overlay system (raster, snapshot copy) and the CPU backend's patch
/// (`set_cell` over the patched rectangle), with a 512² window, the sub
/// drifting and the body moving at 2 m/s through the slice.
#[test]
#[ignore]
fn perf_listener_overlay() {
    use pinger::wave::StreamedMaterial;
    use pinger_acoustics::fdtd::{FdtdParams, WaveGrid};
    use pinger_trench::window::CellRect;
    use std::time::Instant;

    const N: u32 = 512;
    let sector = shared_test_sector();
    let mut stream = SliceStream::new(Arc::new(sector.volume.clone()));
    let tuning = ListenerBodyTuning::default();
    let a = chamber_a();
    let mut sub = Vec2::new(a.x, a.y);
    let mut b = ListenerBody::new(1, TrenchPos::new(a.x - 15.0, a.y + 20.0, a.z), 1.2, &tuning);
    let origin = pinger::wave::WaveWindow::origin_for(sub, N);
    stream.advance(origin, a.z, N, true, true);
    let mut grid = WaveGrid::with_world(
        N,
        origin,
        &pinger_core::MaterialPalette::default(),
        FdtdParams::default(),
        &|c: CellCoord| stream.active().expect("active")[c.toroidal_index(N)],
    );
    let mut overlay = ListenerOverlay::default();
    let (mut t_overlay, mut t_patch, mut worst) = (0.0f64, 0.0f64, 0.0f64);
    let ticks = 600;
    let mut patched_cells = 0;
    for i in 0..ticks {
        sub += Vec2::new(0.02, 0.01);
        b.pos.x += 2.0 / 60.0;
        b.heading += 0.002;
        let origin = pinger::wave::WaveWindow::origin_for(sub, N);
        let step = stream.advance(origin, a.z, N, i == 0, true);
        let mut m = StreamedMaterial {
            window: stream.active().expect("active").clone(),
            resampled: false,
            patched: Vec::new(),
            ghosts: stream.ghosts().cloned(),
        };
        let _ = step;
        let t0 = Instant::now();
        overlay.apply(
            &pinger::ai::OverlayInput {
                stream: &stream,
                n: N,
                refill: i == 0,
                bodies: &[b],
                tuning: &tuning,
                pings: &[],
                marks: &[],
            },
            &mut m,
        );
        let dt_overlay = t0.elapsed().as_secs_f64();
        grid.scroll_to(origin, &|c: CellCoord| m.cell(c, N));
        let t1 = Instant::now();
        patched_cells += m.apply_patches(&mut grid);
        let dt_patch = t1.elapsed().as_secs_f64();
        t_overlay += dt_overlay;
        t_patch += dt_patch;
        worst = worst.max(dt_overlay + dt_patch);
        let _ = CellRect::window(origin, N);
    }
    let s = overlay.stats();
    eprintln!(
        "listener overlay (512², body at 2 m/s, sub drifting): {:.3} ms/tick overlay, {:.3} ms/tick \
         CPU patch, worst {:.3} ms; {} rebuilds, {} patches ({} cells in them, {} changed) over {ticks} ticks",
        t_overlay * 1e3 / f64::from(ticks),
        t_patch * 1e3 / f64::from(ticks),
        worst * 1e3,
        s.rebuilds,
        s.patches,
        s.patch_cells,
        patched_cells
    );
}
