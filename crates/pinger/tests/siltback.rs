//! The Siltback (Q356) in the full game (`headless-cpu`, driven through
//! `PendingCommands`), and how silt answers the sonar.
//!
//! * It lies still and silent until machinery runs close above, comes up with
//!   a rush, takes hold, and drains the hull; dark and still shakes it off, a
//!   loud hull tires it, and either way the sub has time to leave.
//! * Lying, it is a lump of **silt**: to a ping far weaker than the same lump
//!   of rock, and in the walls' colour. Risen, it is flesh, in the contact
//!   colour. Nothing the pilot is given names it.
//! * A silt floor reads differently on the fathometer from a rock one.

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use ai_scenario::{Scenario, dark, idle};
use bevy::prelude::*;
use pinger::acoustics::SoundsInFlight;
use pinger::agent::observe::observation;
use pinger::ai::creature::obstruction;
use pinger::ai::listener_body::ABSORBER_CELL;
use pinger::ai::siltback::LYING_CELL;
use pinger::ai::{
    Creature, CreatureEventKind, CreatureTuning, ListenerOverlay, SiltbackTuning, SpawnPoint,
    Species,
};
use pinger::perception::Fathometer;
use pinger::trench::sector::resolve;
use pinger::trench::{SectorRequest, SliceStream};
use pinger::vessel::{DiveEnded, Vessel};
use pinger::wave::{PhosphorField, StreamedMaterial};
use pinger_agent_protocol::{Channel, ObsConfig, PilotAction, PingKind};
use pinger_core::{Cell, CellCoord, EmissionKind, MaterialId, Seed, TrenchPos};
use pinger_procgen::GenConfig;
use pinger_trench::{column, shared_test_sector};

const HZ: u64 = 60;

/// On chamber C's silt bed, well away from its walls: a Siltback's home, its
/// belly 0.1 m off the silt.
fn bed() -> TrenchPos {
    let v = &shared_test_sector().volume;
    let (x, y) = (292.5, 305.5);
    let col = column(v, CellCoord::from_world(Vec2::new(x, y)));
    assert_eq!(col.floor_material(3140.0), Some(MaterialId::Silt));
    let at = TrenchPos::new(x, y, col.floor_depth(3140.0).expect("a bed") - 1.1);
    let body = *CreatureTuning::default().body(Species::Siltback);
    assert!(obstruction(v, at, body.extent()).is_none(), "{at:?}");
    at
}

/// Only a Siltback, at `at`.
fn siltback_at(at: TrenchPos) -> CreatureTuning {
    CreatureTuning {
        spawn: true,
        spawns: vec![SpawnPoint {
            species: Species::Siltback,
            at,
            patrol: Vec::new(),
        }],
        ..CreatureTuning::default().no_prey()
    }
}

/// A Siltback on its bed and the sub, dark, `east` and `up` metres from it.
/// An idling sub is faint, and its ears are a Latcher's: with the odd seed (7)
/// either of them searches beside the sub and misses it.
fn beside(east: f32, up: f32) -> (Scenario, TrenchPos) {
    let at = bed();
    let mut s = Scenario::new_with(9, &siltback_at(at), dark());
    let sub = TrenchPos::new(at.x + east, at.y, at.z - up);
    s.place_sub(sub);
    s.step(2);
    (s, sub)
}

fn rushes(s: &Scenario) -> bool {
    s.app
        .world()
        .resource::<SoundsInFlight>()
        .emitted_on(s.tick())
        .any(|f| f.emission.kind == EmissionKind::SiltbackRush)
}

fn holds(s: &Scenario) -> usize {
    s.events()
        .iter()
        .filter(|e| e.kind == CreatureEventKind::Attached)
        .count()
}

fn hull(s: &Scenario) -> f64 {
    s.sub().resources.hull_pct
}

fn cues(s: &Scenario) -> Vec<(String, bool)> {
    let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    let heard = obs.heard.expect("hearing");
    heard
        .active
        .iter()
        .map(|c| (c.signature_id.clone(), c.bearing_deg.is_some()))
        .collect()
}

#[test]
fn it_rises_at_a_loud_sub_takes_hold_and_drains_the_hull() {
    let (mut s, _) = beside(6.0, 12.0);
    s.step(10 * HZ);
    assert!(!rushes(&s) && holds(&s) == 0, "a dark sub is let be");
    assert!(s.creature(1).body.speed() < 0.5);
    s.pilot(idle());
    s.run_until(rushes, 20 * HZ).expect("it rises");
    s.run_until(
        |s| cues(s).contains(&("siltback.rush".into(), true)),
        3 * HZ,
    )
    .expect("the pilot hears it, with a bearing");
    s.run_until(|s| holds(s) == 1, 30 * HZ).expect("it holds");
    let before = hull(&s);
    for _ in 0..5 * HZ {
        s.step(1);
        assert!(!rushes(&s), "holding on, it only scrapes");
    }
    assert!(cues(&s).iter().any(|(id, _)| id == "latcher.scrape"));
    let lost = before - hull(&s);
    let want = f64::from(SiltbackTuning::default().drain_hull_pct_s) * 5.0;
    assert!((lost - want).abs() < 0.05, "lost {lost} %, want {want} %");
}

#[test]
fn far_above_it_never_stirs() {
    let (mut s, _) = beside(6.0, 32.0);
    s.pilot(idle());
    for _ in 0..30 {
        s.step(HZ);
        assert!(!rushes(&s));
    }
    assert_eq!(holds(&s), 0);
}

#[test]
fn it_tires_of_a_loud_hull_and_leaves_time_to_go() {
    let (mut s, _) = beside(4.0, 10.0);
    s.pilot(idle());
    s.run_until(|s| holds(s) == 1, 60 * HZ).expect("it holds");
    let before = hull(&s);
    let held = s
        .run_until(|s| s.creature(1).attached.is_none(), 60 * HZ)
        .expect("it lets go of a loud hull");
    assert!((held as f32 / HZ as f32 - 30.0).abs() < 0.3, "{held} ticks");
    let lost = before - hull(&s);
    assert!((lost - 12.0).abs() < 0.3, "lost {lost} %");
    let regrip = SiltbackTuning::default().regrip_after_s as u64;
    s.step((regrip - 1) * HZ);
    assert_eq!(holds(&s), 1, "not again at once");
}

#[test]
fn shaken_off_in_the_dark_it_goes_home() {
    let (mut s, _) = beside(4.0, 10.0);
    s.pilot(idle());
    s.run_until(|s| holds(s) == 1, 60 * HZ).expect("it holds");
    s.pilot(dark());
    s.run_until(|s| s.creature(1).attached.is_none(), 30 * HZ)
        .expect("it lets go of a silent hull");
    s.step(90 * HZ);
    let home = bed();
    let off = gap(s.creature(1).body.pos, home);
    assert!(off < 1.3, "{off} m from home");
    assert_eq!(holds(&s), 1);
    // And it is silt again, to a sub that comes by.
    s.place_sub(TrenchPos::new(home.x + 12.0, home.y, home.z - 3.0));
    s.step(2);
    let lump = marks(&s);
    assert!(!lump.is_empty() && lump.iter().all(|(_, c)| *c == LYING_CELL));
}

/// It does not take to following a sub: one grip and it swims home, however
/// loud the hull beside it is on the way.
#[test]
fn carried_off_it_lets_go_once_and_swims_home() {
    let (mut s, _) = beside(4.0, 10.0);
    s.pilot(idle());
    s.run_until(|s| holds(s) == 1, 60 * HZ).expect("it holds");
    let home = bed();
    let away = TrenchPos::new(home.x + 20.0, home.y, home.z - 10.0);
    s.place_sub(away);
    s.run_until(|s| s.creature(1).attached.is_none(), 60 * HZ)
        .expect("it lets go");
    let let_go = gap(s.creature(1).body.pos, home);
    assert!(let_go > 15.0, "carried {let_go} m");
    let home_again = s.run_until(|s| !s.creature(1).going_home, 120 * HZ);
    // Past the time after which it might have taken hold again on the way.
    let took = home_again.expect("home again") / HZ;
    assert!(took >= SiltbackTuning::default().regrip_after_s as u64);
    assert_eq!(holds(&s), 1);
    assert!(gap(s.creature(1).body.pos, home) < 2.1);
    assert!(gap(s.sub().state.pos, away) < 10.0, "beside its way home");
}

/// A sub that keeps going is left alone: it turns back at the end of its leash.
#[test]
fn it_turns_back_at_the_end_of_its_leash() {
    let at = bed();
    let mut t = siltback_at(at);
    t.siltback.leash_m = 8.0;
    let mut s = Scenario::new_with(9, &t, dark());
    s.place_sub(TrenchPos::new(at.x + 16.0, at.y, at.z - 10.0));
    s.step(2);
    s.pilot(idle());
    s.run_until(rushes, 30 * HZ).expect("it rises");
    s.run_until(|s| s.creature(1).going_home, 60 * HZ)
        .expect("it turns back");
    let mut furthest = 0.0f32;
    s.run_until(
        |s| {
            furthest = furthest.max(gap(s.creature(1).body.pos, at));
            !s.creature(1).going_home
        },
        180 * HZ,
    )
    .expect("home again");
    assert!(furthest > 8.0, "it came after the sub: {furthest} m");
    assert_eq!(holds(&s), 0);
}

fn gap(a: TrenchPos, b: TrenchPos) -> f32 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z).length()
}

/// The drain can end the dive, like every other loss of hull.
#[test]
fn it_can_break_a_hull_that_is_nearly_gone() {
    let (mut s, _) = beside(4.0, 10.0);
    s.pilot(idle());
    s.run_until(|s| holds(s) == 1, 60 * HZ).expect("it holds");
    {
        let w = s.app.world_mut();
        let mut q = w.query::<&mut Vessel>();
        q.single_mut(w).expect("one sub").resources.hull_pct = 1.0;
    }
    let ended = s.run_until(|s| s.app.world().contains_resource::<DiveEnded>(), 5 * HZ);
    assert!(ended.is_some(), "a hull at 0 % ends the dive");
}

fn marks(s: &Scenario) -> Vec<(CellCoord, Cell)> {
    s.app
        .world()
        .resource::<ListenerOverlay>()
        .mark_cells()
        .to_vec()
}

fn window_cell(s: &Scenario, c: CellCoord) -> Cell {
    let w = &s.app.world().resource::<StreamedMaterial>().window;
    w[c.toroidal_index((w.len() as f64).sqrt() as u32)]
}

/// Hold the sub and the creature where they are told to be.
fn pin(s: &mut Scenario, sub: TrenchPos, creature: TrenchPos) {
    let w = s.app.world_mut();
    let mut q = w.query::<&mut Vessel>();
    let mut v = q.single_mut(w).expect("one sub");
    v.state.pos = sub;
    v.state.vel = Vec3::ZERO;
    let mut q = w.query::<&mut Creature>();
    for mut c in q.iter_mut(w) {
        c.body.pos = creature;
        c.body.vel = Vec3::ZERO;
    }
}

/// How a lump looks.
#[derive(Clone, Copy, Debug)]
enum Lump {
    Silt,
    Flesh,
}

/// Ping at it: the brightest green and contact colour its cells and the water
/// beside them showed, summed.
fn look(lump: Lump) -> (f32, f32) {
    let (mut s, _) = beside(12.0, 3.0);
    let home = bed();
    let sub = TrenchPos::new(home.x + 12.0, home.y, home.z - 3.0);
    let at = match lump {
        Lump::Silt => home,
        Lump::Flesh => TrenchPos::new(home.x, home.y, home.z - 2.5),
    };
    pin(&mut s, sub, at);
    s.step(2);
    let cells = marks(&s);
    assert!(cells.len() > 10, "{lump:?}: {} cells", cells.len());
    let want = match lump {
        Lump::Silt => LYING_CELL,
        Lump::Flesh => ABSORBER_CELL,
    };
    for (c, cell) in &cells {
        assert_eq!(*cell, want, "{lump:?}");
        assert_eq!(window_cell(&s, *c), want, "{lump:?}");
    }
    s.act(PilotAction::Ping {
        kind: PingKind::Tick,
        aim_deg: None,
    });
    let mut around: Vec<CellCoord> = cells
        .iter()
        .flat_map(|(c, _)| {
            [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)]
                .map(|(dx, dy)| CellCoord::new(c.0.x + dx, c.0.y + dy))
        })
        .collect();
    around.sort_by_key(|c| (c.0.y, c.0.x));
    around.dedup();
    let mut best = vec![(0.0f32, 0.0f32); around.len()];
    for _ in 0..HZ {
        pin(&mut s, sub, at);
        s.step(1);
        let g = s.app.world().resource::<PhosphorField>();
        let g = g.grid().expect("CPU phosphor");
        for (b, c) in best.iter_mut().zip(&around) {
            let t = &g.texels()[c.toroidal_index(g.n())];
            b.0 = b.0.max(t.green);
            b.1 = b.1.max(t.contact());
        }
    }
    let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    let text = serde_json::to_string(&obs).expect("json").to_lowercase();
    assert!(!text.contains("siltback"), "the pilot is never told");
    best.iter()
        .fold((0.0, 0.0), |sum, b| (sum.0 + b.0, sum.1 + b.1))
}

#[test]
fn lying_it_is_a_dim_lump_of_silt_and_risen_it_is_a_contact() {
    let (silt, flesh) = (look(Lump::Silt), look(Lump::Flesh));
    eprintln!("lying {silt:?}, risen {flesh:?}");
    assert!(silt.0 > 0.2, "a ping does show it: {silt:?}");
    assert_eq!(silt.1, 0.0, "in the walls' colour");
    assert!(flesh.1 > 0.5, "risen, in the contact colour: {flesh:?}");
}

#[test]
fn the_overlay_gives_the_wave_back_its_water() {
    // The lump goes when the Siltback does: the window is the trench's again.
    let (mut s, sub) = beside(12.0, 3.0);
    let cells: Vec<CellCoord> = marks(&s).iter().map(|(c, _)| *c).collect();
    assert!(!cells.is_empty());
    let away = TrenchPos::new(sub.x, sub.y, sub.z - 40.0);
    pin(&mut s, sub, away);
    s.step(1);
    let m = s.app.world().resource::<StreamedMaterial>();
    assert!(
        m.resampled,
        "solid cells went: the backends take the window"
    );
    assert!(marks(&s).is_empty());
    let stream = s.app.world().resource::<SliceStream>();
    let active = stream.active().expect("a window");
    assert_eq!(**active, *m.window);
    for c in cells {
        assert!(window_cell(&s, c).density < 128, "water again");
    }
}

/// Silt under the sub is a soft floor, rock a hard one: on the trace, for the
/// ping's own echo and ahead.
#[test]
fn the_fathometer_tells_silt_from_rock() {
    let v = &shared_test_sector().volume;
    let on = |at: TrenchPos| {
        let mut s = Scenario::new_with(1, &CreatureTuning::none(), dark());
        s.place_sub(at);
        s.step(12);
        s.act(PilotAction::Ping {
            kind: PingKind::Tick,
            aim_deg: None,
        });
        s.step(HZ);
        let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
        (
            s.app.world().resource::<Fathometer>().state().clone(),
            obs.fathometer.expect("a fathometer"),
        )
    };
    let home = bed();
    let (state, frame) = on(TrenchPos::new(home.x, home.y, home.z - 8.0));
    assert!(state.latest().expect("a sounding").floor_soft);
    assert!(frame.trace.last().expect("a sounding").floor_soft);
    let floor = |b: &&pinger_agent_protocol::FathometerBlip| {
        b.surface == pinger_agent_protocol::EchoSurface::Floor
    };
    assert!(frame.blips.iter().find(floor).expect("an echo").soft);
    assert!(frame.ahead.expect("ahead").samples[0].floor_soft);

    let spawn = shared_test_sector().spawn;
    let col = column(v, CellCoord::from_world(Vec2::new(spawn.x, spawn.y)));
    assert_eq!(col.floor_material(spawn.z), Some(MaterialId::Rock));
    let (state, frame) = on(spawn);
    let last = state.latest().expect("a sounding");
    assert!(last.floor_m.is_some() && !last.floor_soft);
    assert!(!frame.blips.iter().find(floor).expect("an echo").soft);
    let text = serde_json::to_string(&frame).expect("json");
    assert!(!text.contains("soft"), "a hard floor costs no bytes");
}

/// The first sector of a game has none; the later two have one each, lying on
/// silt, and it is the last creature in the list, so the others keep their ids.
#[test]
fn later_sectors_have_one_on_their_silt() {
    for campaign in [1u64, 7] {
        for index in 0..3 {
            let layout = resolve(&SectorRequest::Generated {
                campaign: Seed(campaign),
                index,
                retries: 8,
                config: Box::new(GenConfig::default()),
            });
            let list = layout.creatures.as_ref().expect("creatures");
            let n = list
                .iter()
                .filter(|c| c.species == Species::Siltback)
                .count();
            assert_eq!(n, usize::from(index > 0), "{campaign}/{index}");
            if let Some(last) = list.last().filter(|_| index > 0) {
                assert_eq!(last.species, Species::Siltback);
                let col = column(
                    &layout.volume,
                    CellCoord::from_world(Vec2::new(last.at.x, last.at.y)),
                );
                assert_eq!(col.floor_material(last.at.z), Some(MaterialId::Silt));
            }
        }
    }
}
