//! Q253: creatures show on the scope where a ping's front passes them, and
//! only there (`headless-cpu`, driven through `build_app` and
//! `PendingCommands`).
//!
//! * The Listener: a Sweep lights its skin, in the contact colour (the
//!   texel's `body` flag), brightest where the skin is square to the ping
//!   and hardly at all on the far side (Q334). What is drawn is the swimming
//!   creature's silhouette (Q303), not the footprint ellipse.
//! * A Chatterer shoal and a Latcher of the default world: body cells in the
//!   wave window near the sub; a Tick lights the water around them brighter
//!   than the same dive with the echoes switched off; without a ping nothing
//!   shows.
//! * The body cells never change the game: the two dives keep the same
//!   creatures in the same places, and the dive replays.

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;
use pinger::ai::{
    Creature, CreatureTuning, ListenerBody, ListenerBodyTuning, ListenerOverlay, Prey, Species,
    set_creature_tuning,
};
use pinger::command::PendingCommands;
use pinger::determinism::WorldChecksum;
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::tuning::Tuned;
use pinger::vessel::Vessel;
use pinger::wave::PhosphorField;
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{PilotAction, PingKind};
use pinger_core::{Cell, CellCoord, MaterialId, TrenchPos};
use pinger_trench::shared_test_sector;
use pinger_trench::window::CellRect;

fn launch() -> App {
    headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: 1,
        dive: true,
        ..Default::default()
    })
}

fn enter_dive(app: &mut App) {
    run_until(
        app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(app, 1);
}

/// Put the sub at rest at `pos`, facing north.
fn place_sub(app: &mut App, pos: TrenchPos) {
    let mut q = app.world_mut().query::<&mut Vessel>();
    let mut v = q.single_mut(app.world_mut()).expect("one sub");
    v.state.pos = pos;
    v.state.vel = Vec3::ZERO;
    v.state.heading = 0.0;
}

fn ping(app: &mut App, kind: PingKind) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind,
            aim_deg: None,
        });
}

/// The brightest green each cell showed over `ticks` ticks, by world cell,
/// with the sub held at `hold`; and the brightest of it that was a
/// creature's outline (Q303).
struct Glow {
    n: u32,
    v: Vec<f32>,
    contact: Vec<f32>,
}

impl Glow {
    fn at(&self, c: CellCoord) -> f32 {
        self.v[c.toroidal_index(self.n)]
    }

    fn contact_at(&self, c: CellCoord) -> f32 {
        self.contact[c.toroidal_index(self.n)]
    }
}

fn max_green(app: &mut App, ticks: u64, hold: TrenchPos) -> Glow {
    let mut best: Option<(CellCoord, Glow)> = None;
    for _ in 0..ticks {
        place_sub(app, hold);
        step_fixed(app, 1);
        let g = app
            .world()
            .resource::<PhosphorField>()
            .grid()
            .expect("CPU phosphor");
        let (origin, b) = best.get_or_insert_with(|| {
            (
                g.origin(),
                Glow {
                    n: g.n(),
                    v: vec![0.0; g.texels().len()],
                    contact: vec![0.0; g.texels().len()],
                },
            )
        });
        assert_eq!(*origin, g.origin(), "the sub stays put");
        for (i, t) in g.texels().iter().enumerate() {
            b.v[i] = b.v[i].max(t.green);
            b.contact[i] = b.contact[i].max(t.contact());
        }
    }
    best.expect("ticks > 0").1
}

/// A Sweep north from chamber A at a Listener's body lying across the beam,
/// 24 m ahead: the skin the ping meets lights several times brighter than
/// the open water there, in the contact colour and unevenly, and the far
/// side stays in shadow. What shows is its silhouette, not the footprint's
/// ellipse (Q303).
#[test]
fn a_sweep_outlines_the_listener() {
    let run = |with_body: bool| {
        let mut app = launch();
        set_creature_tuning(app.world_mut(), &CreatureTuning::none()).expect("creatures.ron");
        // Hold the creature still, so the outline can be checked cell by cell.
        {
            let mut t = app.world_mut().resource_mut::<Tuned<ListenerBodyTuning>>();
            t.0.silhouette.swing_m = 0.0;
            t.0.silhouette.swim_idle_hz = 0.0;
        }
        enter_dive(&mut app);
        let at = shared_test_sector().spawn;
        place_sub(&mut app, at);
        step_fixed(&mut app, 5);
        if with_body {
            let tuning = app.world().resource::<Tuned<ListenerBodyTuning>>().0;
            app.world_mut().spawn(ListenerBody::new(
                7,
                TrenchPos::new(at.x, at.y + 24.0, at.z),
                FRAC_PI_2,
                &tuning,
            ));
        }
        step_fixed(&mut app, 2);
        let body = app
            .world()
            .resource::<ListenerOverlay>()
            .absence_cells()
            .to_vec();
        ping(&mut app, PingKind::Sweep);
        (max_green(&mut app, 90, at), body)
    };
    let ((open, none), (lit, body)) = (run(false), run(true));
    assert!(none.is_empty());
    let at = shared_test_sector().spawn;
    // The creature lies in its footprint (30 m by 12 m) and is not all of it.
    let tuning = ListenerBodyTuning::default();
    let fp = ListenerBody::new(
        7,
        TrenchPos::new(at.x, at.y + 24.0, at.z),
        FRAC_PI_2,
        &tuning,
    )
    .footprint();
    let clip = CellRect::window(CellCoord::new(at.x as i32 - 30, at.y as i32), 60);
    let ellipse = fp.cells(clip).len();
    assert!(
        body.len() > ellipse / 5 && body.len() < ellipse * 2 / 3,
        "{} body cells, {ellipse} in the footprint",
        body.len()
    );
    // Its skin: body cells with water beside them, on the side the ping came
    // from and on the other.
    let skin = |towards_sub: bool| -> Vec<CellCoord> {
        let water = |c: &CellCoord, dy: i32| !body.contains(&CellCoord::new(c.0.x, c.0.y + dy));
        body.iter()
            .filter(|c| {
                if towards_sub {
                    water(c, -1)
                } else {
                    water(c, 1) && !water(c, -1)
                }
            })
            .copied()
            .collect()
    };
    let (near, far) = (skin(true), skin(false));
    assert!(near.len() > 20, "{} skin cells", near.len());
    let sum = |g: &Glow, cells: &[CellCoord]| cells.iter().map(|c| g.at(*c)).sum::<f32>();
    let contact = |cells: &[CellCoord]| cells.iter().map(|c| lit.contact_at(*c)).sum::<f32>();
    let (near_open, near_lit) = (sum(&open, &near), sum(&lit, &near));
    eprintln!(
        "near skin {near_open:.2} -> {near_lit:.2} over {} cells, far skin {:.2} over {}; body {:.2}",
        near.len(),
        contact(&far),
        far.len(),
        contact(&body),
    );
    assert!(near_open > 0.0, "the open water there shows the front");
    assert!(near_lit > 2.0 * near_open, "the body stands out");
    // It answers where the ping meets it, not on its far side.
    let mean = |cells: &[CellCoord]| contact(cells) / cells.len().max(1) as f32;
    assert!(
        mean(&near) > 3.0 * mean(&far),
        "the far side is in its own shadow: {} against {}",
        mean(&near),
        mean(&far)
    );
    // Not evenly: skin square to the ping glints, skin at a slant hardly shows.
    let lit_skin: Vec<f32> = near.iter().map(|c| lit.contact_at(*c)).collect();
    let (dim, bright) = lit_skin
        .iter()
        .fold((f32::MAX, 0.0_f32), |(a, b), v| (a.min(*v), b.max(*v)));
    assert!(bright > 2.0 * dim, "glints: {dim} to {bright}");
    // The glow is a contact, not a wall; open water and rock never are, and
    // nor is the water beside a body that holds still.
    assert!(
        contact(&near) > 0.9 * near_lit,
        "the body glows in the contact colour: {} of {near_lit}",
        contact(&near)
    );
    assert_eq!(
        open.contact.iter().sum::<f32>(),
        0.0,
        "no creature, no contact"
    );
    let all: f32 = lit.contact.iter().sum();
    assert!(
        (all - contact(&body)).abs() < 1e-3,
        "only the body is a contact: {all} against {}",
        contact(&body)
    );
}

/// Which small creature a dive is flown next to.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    Shoal,
    Latcher,
}

fn target_pos(app: &mut App, target: Target) -> TrenchPos {
    match target {
        Target::Shoal => {
            let mut q = app.world_mut().query::<&Prey>();
            let mut all: Vec<&Prey> = q.iter(app.world()).collect();
            all.sort_by_key(|p| p.id);
            all.first().expect("a shoal in the default world").body.pos
        }
        Target::Latcher => {
            let mut q = app.world_mut().query::<&Creature>();
            q.iter(app.world())
                .find(|c| c.species == Species::Latcher)
                .expect("a Latcher in the default world")
                .body
                .pos
        }
    }
}

struct Seen {
    /// Body cells of `material` in the overlay when the ping went out.
    marks: Vec<CellCoord>,
    /// Glow before any ping (must be nothing).
    silent: f32,
    /// The glow over 1.5 s after a Tick.
    glow: Glow,
    target: TrenchPos,
    checksum: Vec<pinger_agent_protocol::Checkpoint>,
}

/// A default-world dive with the sub parked 10 m south of the first shoal
/// (or the Latcher), in its slice; wait, then Tick.
fn fly_next_to(target: Target, echoes: bool) -> Seen {
    let mut app = launch();
    if !echoes {
        let mut t = app.world_mut().resource_mut::<Tuned<ListenerBodyTuning>>();
        t.0.echoes.shoal_radius_m = 0.0;
        t.0.echoes.latcher_radius_m = 0.0;
    }
    enter_dive(&mut app);
    let first = target_pos(&mut app, target);
    let hold = TrenchPos::new(first.x, first.y - 10.0, first.z);
    let silent = max_green(&mut app, 30, hold);
    let material = match target {
        Target::Shoal => MaterialId::Shoal,
        Target::Latcher => MaterialId::Absorber,
    };
    let marks: Vec<CellCoord> = app
        .world()
        .resource::<ListenerOverlay>()
        .mark_cells()
        .iter()
        .filter(|(_, cell): &&(CellCoord, Cell)| cell.material == material as u8)
        .map(|(c, _)| *c)
        .collect();
    let target_now = target_pos(&mut app, target);
    ping(&mut app, PingKind::Tick);
    let glow = max_green(&mut app, 90, hold);
    // Past the first checkpoint, so the checksum covers the dive.
    step_fixed(&mut app, 200);
    let history = app.world().resource::<WorldChecksum>().history().to_vec();
    assert!(!history.is_empty(), "a checkpoint was taken");
    Seen {
        marks,
        silent: silent.v.iter().sum(),
        glow,
        target: target_now,
        checksum: history,
    }
}

/// The glow summed over the cells within `r` cells of `at`.
fn around(g: &Glow, at: TrenchPos, r: i32) -> f32 {
    let c = CellCoord::from_world(Vec2::new(at.x, at.y));
    let mut sum = 0.0;
    for dy in -r..=r {
        for dx in -r..=r {
            sum += g.at(CellCoord::new(c.0.x + dx, c.0.y + dy));
        }
    }
    sum
}

fn a_tick_shows(target: Target, min_marks: usize) {
    let (on, off) = (fly_next_to(target, true), fly_next_to(target, false));
    assert_eq!(on.silent, 0.0, "nothing shows before the ping");
    assert_eq!(off.silent, 0.0);
    assert!(
        on.marks.len() >= min_marks,
        "{target:?}: {} body cells",
        on.marks.len()
    );
    assert!(off.marks.is_empty());
    // The body cells never change the game: same creature, same place.
    assert_eq!(on.target, off.target);
    let (lit, plain) = (
        around(&on.glow, on.target, 8),
        around(&off.glow, off.target, 8),
    );
    eprintln!(
        "{target:?}: {} body cells, glow around it {plain:.2} -> {lit:.2}",
        on.marks.len()
    );
    assert!(plain > 0.0, "the Tick's front reaches it");
    // A body cell is dark and its neighbours are bright.
    for c in &on.marks {
        assert_eq!(on.glow.at(*c), 0.0, "a body cell is dark at {c:?}");
    }
    let brightest = |s: &Seen| {
        on.marks
            .iter()
            .flat_map(|c| {
                [(-1, 0), (1, 0), (0, -1), (0, 1)]
                    .map(|(dx, dy)| s.glow.at(CellCoord::new(c.0.x + dx, c.0.y + dy)))
            })
            .fold(0.0f32, f32::max)
    };
    assert!(
        brightest(&on) > 2.0 * brightest(&off),
        "{target:?}: edge {:.3} against open water {:.3}",
        brightest(&on),
        brightest(&off)
    );
    // Two identical dives agree (the marks are hashed gameplay-side state).
    assert_eq!(on.checksum, fly_next_to(target, true).checksum);
}

#[test]
fn a_tick_shows_a_shoal_as_a_cloud_of_specks() {
    a_tick_shows(Target::Shoal, 8);
}

#[test]
fn a_tick_shows_a_latcher() {
    a_tick_shows(Target::Latcher, 1);
}
