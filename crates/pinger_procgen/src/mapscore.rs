//! Map scores (open question Q241): what a sector's layout alone says about
//! two things playtests complained of, measured with the game's own hearing
//! model ([`Ledger`]) on the sector's own navigation graph.
//!
//! # Quiet play
//! The contract's tour: spawn, each recorder (nearest next, by path), the
//! buoy. Two pilots fly it:
//!
//! * the **fast** pilot takes the shortest path at `fast.throttle`, with the
//!   scrubber and heater on;
//! * the **quiet** pilot runs silent (crawl throttle, the silent-running
//!   thruster level, scrubber and heater off) and takes, leg by leg, the
//!   path on which the Listener hears it for the shortest time.
//!
//! The Listener is somewhere on its patrol walk, every stretch of it equally
//! likely (it is a patrol: no reaction to what it hears is modelled). For a
//! point of a route, the **hearing chance** is the share of patrol points
//! from which the Listener's ear hears at least one of the pilot's sounds
//! there (thrusters, scrubber, heater, and the hull's creak below the depth
//! rating), by [`Ledger::hear`]: spreading, absorption, thermoclines and
//! rock. A route's **exposure** is the sum over its points of the time spent
//! there times the hearing chance: the seconds the Listener is expected to
//! hear the pilot. `quiet_payoff = quiet exposure / fast exposure`: below 1
//! the layout rewards the quiet pilot, above 1 it punishes it (a crawl
//! spends longer inside earshot than it gains by being quieter).
//!
//! Left out on purpose: pings, pumps, the manipulator, prey, and everything
//! the Listener does after it hears something. The score says what the
//! layout offers, not how a dive ends; bot matrices say that.
//!
//! ## Checked against play (Q243, 2026-12-16)
//! **The fast pilot's exposure (`fast.exposure_s`) is the score to read.**
//! The `stealthy` bot (at speed, dark while it hears the Listener, leaving
//! on its warning call: the intended play) flew generated sectors 1 to 50.
//! The Listener's strikes per dive rise with the sector's fast exposure
//! (Spearman +0.45; +0.47 for a second variant of the bot). By thirds of
//! the sectors: up to 67 s heard, 0.5 strikes a dive and no deaths in 16
//! dives; 70 to 117 s, 1.75 strikes and 3 deaths in 16; 119 s and more,
//! 1.9 strikes and 5 deaths in 18. Tour length does not predict strikes
//! (+0.12). Adding the prey swarms' routes to where the Listener is tried
//! does not improve it (+0.44).
//!
//! The generator steers by it ([`crate::threat`], Q245). Held to the same
//! tunables, sectors chosen for a low fast exposure are struck less, but
//! by less than the thirds above suggest (1.02 against 1.38 strikes a dive
//! over 40 sectors): the thirds were cut from the data they describe.
//!
//! `quiet_payoff` does **not** predict how a dive ends, for any bot: the
//! `quiet` bot (this module's quiet pilot) dies more often than the fast
//! ones, because a tour three times as long gives a Listener that roams
//! after prey three times the passes, and a sub at the crawl cannot leave
//! when warned (Q241). Do not accept or reject sectors by it.
//!
//! # Wayfinding
//! Along the fast pilot's tour, at every chamber it passes through (the
//! entry chamber apart: the tutorial is there):
//!
//! * the **depth change** from the mouth it came in by to the open water at
//!   the mouth it leaves by (0: the exit shows on the scope at the depth
//!   the pilot arrives at; the scope is a slice at the sub's depth);
//! * whether the exit is a **shaft** (found with the fathometer, not the
//!   scope).
//!
//! And at the start of every leg, whether a dark, still sub **hears the
//! beacon** of the leg's objective (a recorder's, the buoy's): a sound to
//! steer by.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use pinger_acoustics::ledger::{
    AcousticEnv, HearingSpec, Ledger, LedgerTuning, Listener, OcclusionField, SofarChannel,
};
use pinger_acoustics::timing::WaveTiming;
use pinger_core::{Band, Emission, EmissionKind, TrenchPos};
use pinger_fauna::nav::NodeKind;
use pinger_fauna::{EdgeKind, FaunaTuning, NavGraph, NodeId};
use pinger_trench::Thermocline;
use pinger_trench::fixtures::TestSector;
use pinger_vessel::{MotionTuning, NoiseTuning, ResourceTuning};
use serde::{Deserialize, Serialize};

use pinger_trench::TrenchSectorVolume;

use crate::nav::SectorNav;
use crate::placement::Placements;
use crate::{CreatureKind, GeneratedSector};

/// How a pilot flies, for the exposure model.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PilotProfile {
    /// Throttle, `(0, 1]`.
    pub throttle: f32,
    /// Silent running (the quieter thruster level; the throttle is the
    /// caller's to cap).
    pub silent_running: bool,
    /// Scrubber on.
    pub scrubber: bool,
    /// Heater on.
    pub heater: bool,
}

/// A locator beacon's sound.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BeaconSound {
    /// Source level, dB at 1 m.
    pub level_db: f32,
    /// Its band.
    pub band: Band,
}

/// The scoring model's constants. The defaults are the shipped tunables
/// (`noise.ron`, `motion.ron`, `fauna.ron`, `acoustics.ron`, `resources.ron`,
/// `hearing.ron`, `recorders.ron`); the game crate's tests pin the copies
/// here that live in the game crate (hydrophone, beacons).
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreConfig {
    /// The ledger's constants.
    pub ledger: LedgerTuning,
    /// The Listener's ear.
    pub listener: HearingSpec,
    /// The sub's noise.
    pub noise: NoiseTuning,
    /// The sub's speeds.
    pub motion: MotionTuning,
    /// The depth rating, metres (creaks below it).
    pub depth_rating_m: f32,
    /// The fast pilot.
    pub fast: PilotProfile,
    /// The quiet pilot.
    pub quiet: PilotProfile,
    /// The sub's hydrophone, running dark (for the beacons).
    pub hydrophone: HearingSpec,
    /// A recorder's beacon.
    pub recorder_beacon: BeaconSound,
    /// The buoy's beacon.
    pub buoy_beacon: BeaconSound,
    /// Spacing of the points a route is scored at, metres.
    pub route_step_m: f32,
    /// Spacing of the points the Listener is tried at, metres.
    pub patrol_step_m: f32,
}

impl Default for ScoreConfig {
    fn default() -> Self {
        let ledger = LedgerTuning::default();
        let motion = MotionTuning::default();
        let listener = FaunaTuning::default()
            .listener
            .hearing
            .unwrap_or(ledger.default_listener);
        Self {
            listener,
            noise: NoiseTuning::default(),
            depth_rating_m: ResourceTuning::default().depth_rating_m,
            fast: PilotProfile {
                // The waypoint pilot's cruise.
                throttle: 0.75,
                silent_running: false,
                scrubber: true,
                heater: true,
            },
            quiet: PilotProfile {
                throttle: motion.crawl_fraction,
                silent_running: true,
                scrubber: false,
                heater: false,
            },
            hydrophone: HearingSpec {
                threshold_db: 55.0,
                snr_min_db: 6.0,
                ambient_db: ledger.default_listener.ambient_db,
            },
            recorder_beacon: BeaconSound {
                level_db: 94.0,
                band: Band::High,
            },
            buoy_beacon: BeaconSound {
                level_db: 105.0,
                band: Band::High,
            },
            route_step_m: 5.0,
            patrol_step_m: 8.0,
            motion,
            ledger,
        }
    }
}

/// A sector, as the scorer sees it.
pub struct ScoreInputs<'a> {
    /// Rock, for occlusion.
    pub field: &'a dyn OcclusionField,
    /// The sector's thermoclines.
    pub thermoclines: &'a [Thermocline],
    /// Its SOFAR channels.
    pub sofar: &'a [SofarChannel],
    /// The graph the sub may fly (every passage).
    pub nav: &'a NavGraph,
    /// The spawn's node.
    pub spawn: NodeId,
    /// The recorders: where each lies and its node.
    pub recorders: Vec<(TrenchPos, NodeId)>,
    /// The buoy: where it is and its node.
    pub buoy: (TrenchPos, NodeId),
    /// The Listener's patrol as a closed walk of points (empty: no Listener).
    pub patrol: Vec<TrenchPos>,
}

/// One pilot's tour.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TourScore {
    /// Length, metres.
    pub length_m: f32,
    /// Time, seconds.
    pub time_s: f32,
    /// Expected seconds the Listener hears the pilot.
    pub exposure_s: f32,
    /// Share of the length where the Listener cannot hear the pilot from
    /// anywhere on its patrol.
    pub unheard_share: f32,
    /// Share of the length below the depth rating.
    pub below_rating_share: f32,
}

/// A sector's scores. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MapScores {
    /// The fast pilot on the shortest tour.
    pub fast: TourScore,
    /// The quiet pilot on the same (shortest) tour.
    pub quiet_direct: TourScore,
    /// The quiet pilot on its least-heard tour.
    pub quiet: TourScore,
    /// `quiet.exposure_s / fast.exposure_s` (`None`: the fast pilot is
    /// never heard).
    pub quiet_payoff: Option<f32>,
    /// Chambers passed through after the entry chamber.
    pub transits: u32,
    /// Of those, the ones whose exit does not show at the arrival depth.
    pub hidden_exits: u32,
    /// Of those, the ones left by a shaft.
    pub shaft_exits: u32,
    /// Mean depth change to an exit's open water over the transits, metres.
    pub mean_exit_depth_change_m: f32,
    /// The largest such change, metres.
    pub max_exit_depth_change_m: f32,
    /// The same change for the entry chamber's exit (the tutorial's), metres.
    pub entry_exit_depth_change_m: f32,
    /// Legs of the tour (recorders + the buoy).
    pub legs: u32,
    /// Legs whose objective's beacon a dark sub hears at the leg's start.
    pub beacon_legs: u32,
}

#[derive(PartialEq)]
struct Open {
    cost: f32,
    node: u32,
}

impl Eq for Open {}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap on cost; ties by node id for a stable order.
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.node.cmp(&self.node))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The cheapest path from `from` to `to` by `cost` per edge (edge index),
/// as node ids, `None` if unreachable.
fn cheapest(nav: &NavGraph, from: NodeId, to: NodeId, cost: &[f32]) -> Option<Vec<NodeId>> {
    let n = nav.nodes().len();
    let mut best = vec![f32::INFINITY; n];
    let mut prev: Vec<Option<NodeId>> = vec![None; n];
    let mut open = BinaryHeap::new();
    *best.get_mut(from.0 as usize)? = 0.0;
    open.push(Open {
        cost: 0.0,
        node: from.0,
    });
    while let Some(Open { cost: c, node }) = open.pop() {
        if c > best[node as usize] {
            continue;
        }
        if node == to.0 {
            break;
        }
        for (next, edge) in nav.neighbours(NodeId(node)) {
            let e = nav
                .edges()
                .iter()
                .position(|k| std::ptr::eq(k, edge))
                .expect("a neighbour's edge is one of the graph's");
            let through = c + cost[e];
            if through < best[next.0 as usize] {
                best[next.0 as usize] = through;
                prev[next.0 as usize] = Some(NodeId(node));
                open.push(Open {
                    cost: through,
                    node: next.0,
                });
            }
        }
    }
    best.get(to.0 as usize)?.is_finite().then(|| {
        let mut path = vec![to];
        while let Some(p) = prev[path[path.len() - 1].0 as usize] {
            path.push(p);
        }
        path.reverse();
        path
    })
}

fn lerp(a: TrenchPos, b: TrenchPos, t: f32) -> TrenchPos {
    TrenchPos::new(
        a.x + (b.x - a.x) * t,
        a.y + (b.y - a.y) * t,
        a.z + (b.z - a.z) * t,
    )
}

fn dist(a: TrenchPos, b: TrenchPos) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// Points along a polyline about `step` apart (the midpoints of equal
/// pieces of each segment), each with the length it stands for.
fn sample(points: &[TrenchPos], step: f32) -> Vec<(TrenchPos, f32)> {
    let mut out = Vec::new();
    for w in points.windows(2) {
        let len = dist(w[0], w[1]);
        if len <= 0.0 {
            continue;
        }
        let n = (len / step.max(0.1)).ceil().max(1.0) as usize;
        for k in 0..n {
            let t = (k as f32 + 0.5) / n as f32;
            out.push((lerp(w[0], w[1], t), len / n as f32));
        }
    }
    out
}

struct Model<'a> {
    cfg: &'a ScoreConfig,
    inputs: &'a ScoreInputs<'a>,
    /// Where the Listener is tried.
    ears: Vec<TrenchPos>,
}

impl Model<'_> {
    fn env(&self) -> AcousticEnv<'_> {
        AcousticEnv {
            field: self.inputs.field,
            thermoclines: self.inputs.thermoclines,
            sofar: self.inputs.sofar,
            timing: WaveTiming::default(),
        }
    }

    /// The sounds `pilot` makes all the time at `pos`.
    fn sounds(&self, pilot: &PilotProfile, pos: TrenchPos) -> Vec<Emission> {
        let n = &self.cfg.noise;
        let sound = |kind, level_db, band| Emission {
            kind,
            pos,
            t: 0.0,
            source_level_db: level_db,
            band,
            duration_s: 1.0,
            directivity: None,
        };
        let mut out = vec![sound(
            EmissionKind::Thrusters,
            n.thruster_level_db_in(pilot.throttle, pilot.silent_running),
            n.thrusters.band,
        )];
        if pilot.scrubber {
            out.push(sound(
                EmissionKind::Scrubber,
                n.scrubber.level_db,
                n.scrubber.band,
            ));
        }
        if pilot.heater {
            out.push(sound(
                EmissionKind::HeaterTick,
                n.heater.level_db,
                n.heater.band,
            ));
        }
        let rating = self.cfg.depth_rating_m;
        if pos.z > rating {
            let over = (pos.z - rating) / rating;
            out.push(sound(
                EmissionKind::HullCreak,
                n.creak_level_db(over),
                n.creak.band,
            ));
        }
        out
    }

    /// The share of the patrol from which the Listener hears `pilot` at `pos`.
    fn hearing_chance(&self, pilot: &PilotProfile, pos: TrenchPos) -> f32 {
        if self.ears.is_empty() {
            return 0.0;
        }
        let ledger = Ledger::new(&self.cfg.ledger);
        let env = self.env();
        let sounds = self.sounds(pilot, pos);
        let heard = self
            .ears
            .iter()
            .filter(|&&ear| {
                let listener = Listener::new(ear, &self.cfg.listener);
                sounds
                    .iter()
                    .any(|s| ledger.hear(s, &listener, &env).audible)
            })
            .count();
        heard as f32 / self.ears.len() as f32
    }

    fn speed(&self, pilot: &PilotProfile) -> f32 {
        self.cfg.motion.speed_at_throttle(pilot.throttle).max(0.01)
    }

    /// `pilot` along `points`.
    fn tour(&self, pilot: &PilotProfile, points: &[TrenchPos]) -> TourScore {
        let speed = self.speed(pilot);
        let mut s = TourScore::default();
        let (mut unheard, mut deep) = (0.0, 0.0);
        for (p, len) in sample(points, self.cfg.route_step_m) {
            let chance = self.hearing_chance(pilot, p);
            s.length_m += len;
            s.exposure_s += chance * len / speed;
            if chance == 0.0 {
                unheard += len;
            }
            if p.z > self.cfg.depth_rating_m {
                deep += len;
            }
        }
        s.time_s = s.length_m / speed;
        if s.length_m > 0.0 {
            s.unheard_share = unheard / s.length_m;
            s.below_rating_share = deep / s.length_m;
        }
        s
    }

    /// Whether a dark sub at `at` hears `beacon` from `from`.
    fn hears_beacon(&self, beacon: &BeaconSound, from: TrenchPos, at: TrenchPos) -> bool {
        let ledger = Ledger::new(&self.cfg.ledger);
        let ping = Emission {
            kind: EmissionKind::RecorderBeacon,
            pos: from,
            t: 0.0,
            source_level_db: beacon.level_db,
            band: beacon.band,
            duration_s: 0.1,
            directivity: None,
        };
        ledger
            .hear(&ping, &Listener::new(at, &self.cfg.hydrophone), &self.env())
            .audible
    }
}

/// Score a sector. `None` if an objective cannot be reached on `nav`.
pub fn score(inputs: &ScoreInputs, cfg: &ScoreConfig) -> Option<MapScores> {
    let nav = inputs.nav;
    let pos = |id: NodeId| nav.node(id).map(|n| n.pos);
    let mut closed = inputs.patrol.clone();
    if let Some(&first) = closed.first() {
        closed.push(first);
    }
    let model = Model {
        cfg,
        inputs,
        ears: sample(&closed, cfg.patrol_step_m)
            .into_iter()
            .map(|(p, _)| p)
            .collect(),
    };

    // Edge costs: length for the fast pilot, exposure for the quiet one (and
    // a little of the length, so unheard edges still prefer the short way).
    let quiet_speed = model.speed(&cfg.quiet);
    let by_length: Vec<f32> = nav.edges().iter().map(|e| e.length_m).collect();
    let by_exposure: Vec<f32> = nav
        .edges()
        .iter()
        .map(|e| {
            let (a, b) = (pos(e.a)?, pos(e.b)?);
            let exposure: f32 = sample(&[a, b], cfg.route_step_m)
                .into_iter()
                .map(|(p, len)| model.hearing_chance(&cfg.quiet, p) * len / quiet_speed)
                .sum();
            Some(exposure + 1e-3 * e.length_m / quiet_speed)
        })
        .collect::<Option<_>>()?;

    // The tour's order: nearest recorder next (by path), then the buoy.
    let mut left = inputs.recorders.clone();
    let mut stops: Vec<(TrenchPos, NodeId, BeaconSound)> = Vec::new();
    let mut at = inputs.spawn;
    while !left.is_empty() {
        let lengths: Vec<f32> = left
            .iter()
            .map(|&(_, node)| nav.path(at, node).map(|p| p.length_m))
            .collect::<Option<_>>()?;
        let next = (0..left.len()).min_by(|&a, &b| lengths[a].total_cmp(&lengths[b]))?;
        let (site, node) = left.remove(next);
        stops.push((site, node, cfg.recorder_beacon));
        at = node;
    }
    stops.push((inputs.buoy.0, inputs.buoy.1, cfg.buoy_beacon));

    // Both tours, leg by leg: nodes for wayfinding, points for exposure.
    let mut s = MapScores::default();
    let (mut fast_points, mut quiet_points) = (vec![pos(inputs.spawn)?], vec![pos(inputs.spawn)?]);
    let mut fast_nodes = vec![inputs.spawn];
    let mut at = inputs.spawn;
    let mut here = pos(inputs.spawn)?;
    for &(site, node, beacon) in &stops {
        s.legs += 1;
        if model.hears_beacon(&beacon, site, here) {
            s.beacon_legs += 1;
        }
        let fast = cheapest(nav, at, node, &by_length)?;
        let quiet = cheapest(nav, at, node, &by_exposure)?;
        for &n in fast.iter().skip(1) {
            fast_points.push(pos(n)?);
            fast_nodes.push(n);
        }
        for &n in quiet.iter().skip(1) {
            quiet_points.push(pos(n)?);
        }
        // Out to the site and back to its node.
        for points in [&mut fast_points, &mut quiet_points] {
            points.push(site);
            points.push(pos(node)?);
        }
        at = node;
        here = site;
    }
    s.fast = model.tour(&cfg.fast, &fast_points);
    s.quiet_direct = model.tour(&cfg.quiet, &fast_points);
    s.quiet = model.tour(&cfg.quiet, &quiet_points);
    s.quiet_payoff = (s.fast.exposure_s > 0.0).then(|| s.quiet.exposure_s / s.fast.exposure_s);

    // Wayfinding: every chamber the fast tour passes through.
    let is_chamber = |id: NodeId| nav.node(id).is_some_and(|n| n.kind == NodeKind::Chamber);
    let mut changes = Vec::new();
    for (i, w) in fast_nodes.windows(3).enumerate() {
        let (from, through, to) = (w[0], w[1], w[2]);
        if !is_chamber(through) || from == to {
            continue;
        }
        let (Some(a), Some(b)) = (nav.node(from), nav.node(to)) else {
            continue;
        };
        let change = (a.pos.z - b.band.clamp(a.pos.z)).abs();
        changes.push((i, change, shaft_beyond(nav, through, to)));
    }
    // The entry chamber's exit: from the spawn itself.
    if let (Some(&first), Some(spawn)) = (fast_nodes.get(1), nav.node(inputs.spawn))
        && let Some(exit) = nav.node(first)
    {
        s.entry_exit_depth_change_m = (spawn.pos.z - exit.band.clamp(spawn.pos.z)).abs();
    }
    let later: Vec<&(usize, f32, bool)> = changes
        .iter()
        .filter(|(i, _, _)| fast_nodes[*i + 1] != inputs.spawn)
        .collect();
    s.transits = later.len() as u32;
    s.hidden_exits = later.iter().filter(|(_, c, _)| *c > 0.0).count() as u32;
    s.shaft_exits = later.iter().filter(|(_, _, shaft)| *shaft).count() as u32;
    if !later.is_empty() {
        s.mean_exit_depth_change_m =
            later.iter().map(|(_, c, _)| c).sum::<f32>() / later.len() as f32;
        s.max_exit_depth_change_m = later.iter().map(|(_, c, _)| *c).fold(0.0, f32::max);
    }
    Some(s)
}

/// Whether the passage entered from chamber `through` at `mouth` is a shaft
/// (the edge leading on from the mouth is a chimney).
fn shaft_beyond(nav: &NavGraph, through: NodeId, mouth: NodeId) -> bool {
    nav.neighbours(mouth)
        .any(|(n, e)| n != through && e.kind == EdgeKind::Chimney)
}

/// The points of the closed walk through `names` on `graph` (the Listener's
/// patrol: shortest paths from each named node to the next, and back to the
/// first). Unknown names are skipped.
pub fn patrol_walk(graph: &NavGraph, names: &[String]) -> Vec<TrenchPos> {
    let ids: Vec<NodeId> = names.iter().filter_map(|n| graph.find(n)).collect();
    let mut out = Vec::new();
    for (i, &from) in ids.iter().enumerate() {
        let to = ids[(i + 1) % ids.len()];
        if let Some(path) = graph.path(from, to) {
            let keep = path.nodes.len().saturating_sub(1).max(1);
            out.extend(
                path.nodes
                    .iter()
                    .take(keep)
                    .filter_map(|&n| graph.node(n).map(|n| n.pos)),
            );
        }
    }
    out
}

/// Score a generated sector.
pub fn score_generated(sector: &GeneratedSector, cfg: &ScoreConfig) -> Option<MapScores> {
    score_placements(
        &sector.volume,
        &sector.thermoclines,
        &sector.sofar,
        &sector.nav,
        &sector.placements,
        cfg,
    )
}

/// Score `placements` in a sector's rock and passages (the generator scores
/// each placement it tries, before the sector is assembled: [`crate::threat`]).
pub fn score_placements(
    volume: &TrenchSectorVolume,
    thermoclines: &[Thermocline],
    sofar: &[SofarChannel],
    sector_nav: &SectorNav,
    p: &Placements,
    cfg: &ScoreConfig,
) -> Option<MapScores> {
    let nav = sector_nav.nav_graph();
    let patrol = p
        .creature(CreatureKind::Listener)
        .map(|c| patrol_walk(&sector_nav.listener_nav_graph(), &c.patrol))
        .unwrap_or_default();
    score(
        &ScoreInputs {
            field: volume,
            thermoclines,
            sofar,
            nav: &nav,
            spawn: NodeId(p.spawn.node),
            recorders: p.recorders.iter().map(|s| (s.at, NodeId(s.node))).collect(),
            buoy: (p.extraction.at, NodeId(p.extraction.node)),
            patrol,
        },
        cfg,
    )
}

/// The hand-built test sector's objectives and patrol, as the game ships
/// them (`recorders.ron` `test_sector`, `creatures.ron`; the game crate's
/// tests pin these copies).
pub mod test_sector {
    use pinger_core::TrenchPos;

    /// The recorders (B, C, D).
    pub const RECORDERS: [TrenchPos; 3] = [
        TrenchPos {
            x: 300.0,
            y: 350.0,
            z: 3092.0,
        },
        TrenchPos {
            x: 335.0,
            y: 300.0,
            z: 3149.0,
        },
        TrenchPos {
            x: 384.0,
            y: 128.0,
            z: 3182.0,
        },
    ];
    /// The extraction buoy.
    pub const BUOY: TrenchPos = TrenchPos {
        x: 100.0,
        y: 250.0,
        z: 3030.0,
    };
    /// The Listener's patrol (nav node names).
    pub const PATROL: [&str; 2] = ["D wreck hall", "chimney B-C mid"];
}

/// Score the hand-built test sector.
pub fn score_test_sector(sector: &TestSector, cfg: &ScoreConfig) -> Option<MapScores> {
    let passages = sector.passages();
    let nav = pinger_fauna::test_sector::nav_from_layout(
        &sector.chambers,
        &passages,
        sector.volume.thermoclines(),
    )
    .ok()?;
    let listener = pinger_fauna::test_sector_nav(sector);
    let names: Vec<String> = test_sector::PATROL.iter().map(|s| s.to_string()).collect();
    let node = |p: TrenchPos| nav.nearest(p);
    score(
        &ScoreInputs {
            field: &sector.volume,
            thermoclines: sector.volume.thermoclines(),
            sofar: &[],
            nav: &nav,
            spawn: node(sector.spawn)?,
            recorders: test_sector::RECORDERS
                .iter()
                .map(|&p| Some((p, node(p)?)))
                .collect::<Option<_>>()?,
            buoy: (test_sector::BUOY, node(test_sector::BUOY)?),
            patrol: patrol_walk(&listener, &names),
        },
        cfg,
    )
}

#[cfg(test)]
mod tests {
    use pinger_acoustics::ledger::OpenWater;
    use pinger_fauna::DepthBand;

    use super::*;

    /// Two ways from the spawn to a recorder 300 m east: straight through a
    /// middle node, or round by a node far to the north. The Listener walks
    /// up and down beside the middle node.
    fn fork() -> (NavGraph, [NodeId; 4]) {
        let mut g = NavGraph::new(&[]);
        let mut node = |name: &str, x: f32, y: f32| {
            g.add_node(
                name,
                TrenchPos::new(x, y, 3000.0),
                DepthBand::new(2990.0, 3010.0),
                NodeKind::Passage,
            )
        };
        let ids = [
            node("spawn", 0.0, 0.0),
            node("middle", 150.0, 0.0),
            node("north", 150.0, 400.0),
            node("goal", 300.0, 0.0),
        ];
        for (a, b) in [(0, 1), (1, 3), (0, 2), (2, 3)] {
            g.add_edge(ids[a], ids[b], EdgeKind::Tunnel).expect("edge");
        }
        (g, ids)
    }

    fn inputs<'a>(g: &'a NavGraph, ids: &[NodeId; 4], patrol: Vec<TrenchPos>) -> ScoreInputs<'a> {
        let goal = g.node(ids[3]).expect("goal").pos;
        ScoreInputs {
            field: &OpenWater,
            thermoclines: &[],
            sofar: &[],
            nav: g,
            spawn: ids[0],
            recorders: vec![(goal, ids[3])],
            buoy: (goal, ids[3]),
            patrol,
        }
    }

    #[test]
    fn no_listener_no_exposure() {
        let (g, ids) = fork();
        let s = score(&inputs(&g, &ids, vec![]), &ScoreConfig::default()).expect("scores");
        assert_eq!(s.fast.exposure_s, 0.0);
        assert_eq!(s.quiet.exposure_s, 0.0);
        assert_eq!(s.quiet_payoff, None);
        assert_eq!(s.fast.unheard_share, 1.0);
        assert!((s.fast.length_m - 300.0).abs() < 1.0, "{}", s.fast.length_m);
    }

    #[test]
    fn the_quiet_pilot_goes_round_a_listener_the_fast_pilot_flies_past() {
        let (g, ids) = fork();
        // The Listener beside the middle node.
        let patrol = vec![
            TrenchPos::new(150.0, 10.0, 3000.0),
            TrenchPos::new(150.0, 30.0, 3000.0),
        ];
        let cfg = ScoreConfig::default();
        let s = score(&inputs(&g, &ids, patrol), &cfg).expect("scores");
        // The fast pilot is heard on the straight way ...
        assert!(s.fast.exposure_s > 10.0, "{:?}", s.fast);
        assert!((s.fast.length_m - 300.0).abs() < 1.0);
        // ... the quiet one on it too, for longer than it is quieter ...
        assert!(s.quiet_direct.exposure_s > 0.0, "{:?}", s.quiet_direct);
        // ... so it goes round, unheard, at the price of time.
        assert!(s.quiet.length_m > 800.0, "{:?}", s.quiet);
        assert!(
            s.quiet.exposure_s < 0.1 * s.fast.exposure_s,
            "{:?}",
            s.quiet
        );
        assert!(s.quiet.time_s > s.fast.time_s);
        assert!(s.quiet_payoff.expect("payoff") < 0.1);
    }

    #[test]
    fn exposure_grows_with_the_noise() {
        let (g, ids) = fork();
        let patrol = vec![
            TrenchPos::new(150.0, 250.0, 3000.0),
            TrenchPos::new(150.0, 270.0, 3000.0),
        ];
        let mut cfg = ScoreConfig::default();
        let quiet = score(&inputs(&g, &ids, patrol.clone()), &cfg).expect("scores");
        cfg.noise.thrusters.level_db += 20.0;
        let loud = score(&inputs(&g, &ids, patrol), &cfg).expect("scores");
        assert!(loud.fast.exposure_s > quiet.fast.exposure_s);
        assert!(loud.quiet_direct.exposure_s >= quiet.quiet_direct.exposure_s);
    }

    #[test]
    fn a_thermocline_between_them_hides_the_pilot() {
        let (g, ids) = fork();
        let above = vec![
            TrenchPos::new(150.0, 10.0, 2960.0),
            TrenchPos::new(150.0, 30.0, 2960.0),
        ];
        let cfg = ScoreConfig::default();
        let open = score(&inputs(&g, &ids, above.clone()), &cfg).expect("scores");
        let layer = [Thermocline {
            depth_m: 2980.0,
            energy_loss: 0.95,
        }];
        let mut with_layer = inputs(&g, &ids, above);
        with_layer.thermoclines = &layer;
        let hidden = score(&with_layer, &cfg).expect("scores");
        assert!(open.fast.exposure_s > 0.0);
        assert!(
            hidden.fast.exposure_s < open.fast.exposure_s,
            "{} vs {}",
            hidden.fast.exposure_s,
            open.fast.exposure_s
        );
    }

    #[test]
    fn the_test_sector_scores() {
        let s = score_test_sector(pinger_trench::shared_test_sector(), &ScoreConfig::default())
            .expect("the test sector is scored");
        assert_eq!(s.legs, 4);
        assert!(s.fast.length_m > 300.0, "{:?}", s.fast);
        // Two of its three recorders lie on the Listener's patrol.
        assert!(s.fast.exposure_s > 0.0);
        // The third recorder (3182 m) is below the 3150 m rating.
        assert!(s.fast.below_rating_share > 0.0);
    }

    #[test]
    fn a_generated_sector_scores_and_is_deterministic() {
        let cfg = crate::GenConfig::default();
        let sector = (1..20)
            .find_map(|seed| crate::generate(pinger_core::Seed(seed), 0, &cfg).ok())
            .expect("a seed is accepted");
        let a = score_generated(&sector, &ScoreConfig::default()).expect("scores");
        let b = score_generated(&sector, &ScoreConfig::default()).expect("scores");
        assert_eq!(a, b);
        assert_eq!(a.legs, sector.placements.recorders.len() as u32 + 1);
        assert!(a.fast.length_m > 0.0 && a.quiet.length_m >= a.fast.length_m - 1.0);
    }
}
