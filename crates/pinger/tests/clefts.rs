//! Q353 in the whole game: a sub at the end of a cleft is out of the
//! Listener's reach however much noise it makes, and one in front of it is not.

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use ai_scenario::*;
use bevy::prelude::*;
use pinger::ai::{Creature, CreatureTuning, Species};
use pinger::command::PendingCommands;
use pinger::perception::GuidanceTuning;
use pinger::perception::guidance::{Clearance, clear_way, next_leg};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::trench::sector::find_sector;
use pinger::trench::{CurrentSector, SectorChoice, SectorRequest};
use pinger::tuning::{Tunable, Tuned, apply_tunable_text};
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{PilotAction, PingKind};
use pinger_core::{Seed, TrenchPos};
use pinger_fauna::{FaunaTuning, NavGraph, NodeId};
use pinger_procgen::{Cleft, GenConfig, generate};

const HZ: u64 = 60;
const RUN: u64 = 7;

/// A generated dive, and the clefts of its sector.
fn dive() -> (Scenario, Vec<Cleft>) {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: RUN,
        dive: true,
        sector: Some(SectorChoice::generated(0)),
        ..Default::default()
    });
    Scenario::prepare(&mut app, &CreatureTuning::default().no_prey());
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(idle());
    let started = |w: &World| *w.resource::<State<AppState>>().get() == AppState::Dive;
    run_until(&mut app, started, 10).expect("dive entered");
    step_fixed(&mut app, 1);
    // No knock before the bite (Q316): this is about where it can bite.
    let world = app.world_mut();
    let mut fauna = world.resource::<Tuned<FaunaTuning>>().0.clone();
    fauna.listener.brain.warn_before_strike_m = None;
    fauna.listener.brain.warning_release_m = None;
    let text = ron::to_string(&fauna).expect("RON");
    apply_tunable_text(world, FaunaTuning::NAME, &text).expect("fauna");

    let request = SectorRequest::new(SectorChoice::generated(0), Seed(RUN), &GenConfig::default());
    let (sector, _) = find_sector(&request).sector.expect("a sector");
    assert_eq!(
        sector.volume,
        *app.world().resource::<CurrentSector>().volume,
        "the sector that is dived"
    );
    (Scenario { app }, sector.carving.clefts)
}

/// The Listener at `at`, whatever it was doing.
fn place_listener(s: &mut Scenario, at: TrenchPos) -> u32 {
    let w = s.app.world_mut();
    let mut q = w.query::<&mut Creature>();
    let mut c = q
        .iter_mut(w)
        .find(|c| c.species == Species::Listener)
        .expect("a Listener");
    c.body.pos = at;
    c.body.vel = Vec3::ZERO;
    c.id.0
}

fn distance(a: TrenchPos, b: TrenchPos) -> f32 {
    (a.x - b.x).hypot(a.y - b.y).hypot(a.z - b.z)
}

/// A minute of a sub at `sub` that sweeps every 3 s, the Listener starting at
/// `listener`: how often it bit, and the nearest its centre came, metres.
fn noisy_minute(s: &mut Scenario, sub: TrenchPos, listener: TrenchPos) -> (usize, f32) {
    let before = s.contacts().len();
    let id = place_listener(s, listener);
    let mut nearest = f32::INFINITY;
    for t in 0..60 * HZ {
        s.place_sub(sub);
        if t % (3 * HZ) == 0 {
            s.act(PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: None,
            });
        }
        s.step(1);
        nearest = nearest.min(s.range(id));
        if s.contacts().len() > before {
            break;
        }
    }
    (s.contacts().len() - before, nearest)
}

/// The same noise: in the open a Listener coming from the next cleft along
/// bites, and behind the bend one that starts in front of the mouth does not.
#[test]
fn a_loud_sub_is_bitten_in_front_of_a_cleft_and_not_inside_it() {
    let (_, clefts) = dive();
    assert!(clefts.len() >= 8, "only {} clefts", clefts.len());
    let from = |c: &Cleft| {
        clefts
            .iter()
            .map(|o| (distance(o.root, c.root), o.root))
            .filter(|(d, _)| (35.0..90.0).contains(d))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, at)| at)
    };
    let pairs: Vec<(&Cleft, TrenchPos)> = clefts
        .iter()
        .step_by(3)
        .filter_map(|c| Some((c, from(c)?)))
        .take(4)
        .collect();
    let run = |&(c, listener): &(&Cleft, TrenchPos)| {
        [(c.root, listener), (c.end, c.root)]
            .map(|(sub, listener)| noisy_minute(&mut dive().0, sub, listener))
    };
    // Two dives at a time.
    let runs: Vec<[(usize, f32); 2]> = pairs
        .chunks(2)
        .flat_map(|few| {
            std::thread::scope(|scope| {
                let few: Vec<_> = few.iter().map(|p| scope.spawn(|| run(p))).collect();
                few.into_iter()
                    .map(|r| r.join().expect("run"))
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let mut bitten = 0;
    for ((c, _), [open, hidden]) in pairs.iter().zip(&runs) {
        println!(
            "in front {} bites, {:.1} m; inside {} bites, {:.1} m",
            open.0, open.1, hidden.0, hidden.1
        );
        assert_eq!(hidden.0, 0, "bitten at the end of {c:?}");
        bitten += usize::from(open.0 > 0);
    }
    // (Now and then it does not find its way to the sub within the minute.)
    assert!(bitten * 2 > runs.len(), "only {bitten} of {}", runs.len());
}

/// `nav` as it would be had the clefts never been cut.
fn without_clefts(nav: &NavGraph, thermoclines: &[pinger_trench::Thermocline]) -> NavGraph {
    let mut out = NavGraph::new(thermoclines);
    let mut kept = Vec::new();
    for n in nav.nodes() {
        kept.push(
            (!n.name.starts_with("cleft"))
                .then(|| out.add_node(n.name.clone(), n.pos, n.band, n.kind)),
        );
    }
    for e in nav.edges() {
        let (NodeId(a), NodeId(b)) = (e.a, e.b);
        if let (Some(a), Some(b)) = (kept[a as usize], kept[b as usize]) {
            out.add_edge(a, b, e.kind).expect("edge");
        }
    }
    out
}

/// A sub on its way is led as if there were no clefts: they are no way to
/// anywhere. One in a cleft is led out of it.
#[test]
fn moss_leads_past_the_clefts_and_out_of_them() {
    let t = GuidanceTuning::default();
    let config = GenConfig::default();
    let (mut asked, mut other, mut inside, mut out) = (0, 0, 0, 0);
    for (seed, index) in [(1, 0), (2, 0), (4, 1), (5, 2), (6, 1)] {
        let config = config.for_sector(Seed(seed), index);
        let sector = generate(Seed(seed), index, &config).expect("sector");
        let nav = sector.nav.nav_graph();
        let plain = without_clefts(&nav, &sector.thermoclines);
        let field = &sector.volume;
        let clear = |a: TrenchPos, b: TrenchPos, wide: bool| {
            let room = if wide {
                Clearance {
                    side_m: t.clearance_m,
                    vertical_m: t.clearance_vertical_m,
                }
            } else {
                Clearance::NONE
            };
            clear_way(field, a, b, room, t.sight_step_m)
        };
        let leg = |nav: &NavGraph, at: TrenchPos, site: TrenchPos| {
            next_leg(
                nav,
                at,
                &[site],
                None,
                t.arrive_m,
                t.keep_leg_m,
                None,
                &clear,
            )
            .expect("a leg")
            .pos
        };
        for site in &sector.placements.recorders {
            for path in &sector.carving.paths {
                for w in path.points.windows(2) {
                    for k in 0..4 {
                        let f = k as f32 / 4.0;
                        let at = TrenchPos::new(
                            w[0].x + (w[1].x - w[0].x) * f,
                            w[0].y + (w[1].y - w[0].y) * f,
                            w[0].z + (w[1].z - w[0].z) * f,
                        );
                        asked += 1;
                        other += usize::from(leg(&nav, at, site.at) != leg(&plain, at, site.at));
                    }
                }
            }
            for c in &sector.carving.clefts {
                inside += 1;
                let to = leg(&nav, c.end, site.at);
                out += usize::from(clear(c.end, to, false));
            }
        }
    }
    println!("{other} of {asked} legs differ; {out} of {inside} lead out of a cleft");
    assert_eq!(other, 0, "of {asked} legs on the way");
    assert_eq!(out, inside);
}
