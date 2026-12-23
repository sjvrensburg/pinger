//! A route chart for a generated sector (open question Q180): the
//! contract's tour on paper, for the fair bots.
//!
//! The tour is the one [`mapscore`](crate::mapscore) scores: from the spawn
//! to each recorder, nearest first by the way through the passages, then to
//! the extraction buoy. It follows the sector's navigation graph
//! ([`SectorNav`]): open water inside a chamber is a transit leg, a link
//! along a tunnel a passage leg, and a link along a chimney a shaft leg
//! when it is near enough upright ([`SHAFT_RUN_M`]) and a (steep) passage
//! leg otherwise. Each recorder and the buoy end a transit leg that carries
//! the task ([`LegTask`]).
//!
//! Like the test sector's briefing, the chart gives bearings, distances and
//! depths in whole degrees and metres, never coordinates. Each leg is
//! measured from where the legs so far put the pilot, so the rounding does
//! not add up along the tour.
//!
//! [`accepted`] makes the sector the game dives for a campaign seed: the
//! first attempt the generator accepts ([`attempt_seed`]).

use pinger_bots::{Briefing, Leg, LegKind, LegTask, Xy};
use pinger_core::{Seed, TrenchPos};
use pinger_fauna::NodeId;
use pinger_trench::fixtures::TestSector;

use crate::config::GenConfig;
use crate::nav::LinkKind;
use crate::output::{GenError, GeneratedSector};
use crate::placement::Site;

/// A chimney link that runs at most this far sideways is charted as a
/// shaft (the pilot holds station over it and sinks or rises); a longer
/// run is a steep passage. Metres.
pub const SHAFT_RUN_M: f32 = 4.0;

/// A leg shorter than this (both across and in depth) is left out, metres.
const MIN_LEG_M: f32 = 1.5;

/// The seed of generation attempt `attempt` (0: the campaign itself; `n`:
/// `campaign.derive("retry/<n>")`). The game retries a rejected seed with
/// these.
pub fn attempt_seed(campaign: Seed, attempt: u32) -> Seed {
    if attempt == 0 {
        campaign
    } else {
        campaign.derive(&format!("retry/{attempt}"))
    }
}

/// The sector the game dives for `campaign` and `sector` with up to
/// `retries` retries, and the attempt that was accepted; `Ok(None)` when
/// every attempt was rejected (the game then dives the test sector).
pub fn accepted(
    campaign: Seed,
    sector: u32,
    cfg: &GenConfig,
    retries: u32,
) -> Result<Option<(GeneratedSector, u32)>, GenError> {
    cfg.validate()?;
    // Once, so a retry keeps the sector's character (Q315).
    let cfg = &cfg.for_sector(campaign, sector);
    for attempt in 0..=retries {
        match crate::generate(attempt_seed(campaign, attempt), sector, cfg) {
            Ok(s) => return Ok(Some((s, attempt))),
            Err(e @ GenError::Config(_)) => return Err(e),
            Err(_) => {}
        }
    }
    Ok(None)
}

/// Builds the legs, keeping the charted position.
struct Plotter {
    /// Where the legs so far put the pilot (true frame, metres).
    at: Xy,
    depth_m: f32,
    legs: Vec<Leg>,
}

impl Plotter {
    fn leg(&mut self, name: String, kind: LegKind, to: TrenchPos) -> Option<&mut Leg> {
        let off = Xy::new(to.x - self.at.x, to.y - self.at.y);
        let depth_m = to.z.round();
        if off.length() < MIN_LEG_M && (depth_m - self.depth_m).abs() < MIN_LEG_M {
            return None;
        }
        let bearing_deg = off.bearing_deg().round().rem_euclid(360.0);
        let distance_m = off.length().round();
        self.at += Xy::from_bearing(bearing_deg, distance_m);
        self.depth_m = depth_m;
        self.legs.push(Leg {
            name,
            kind,
            bearing_deg,
            distance_m,
            depth_m,
            arrives_in: None,
            radius_m: None,
            task: None,
        });
        self.legs.last_mut()
    }

    fn shaft(&mut self, name: String, to_depth_m: f32, radius_m: f32) {
        self.depth_m = to_depth_m.round();
        self.legs.push(Leg {
            name,
            kind: LegKind::Shaft,
            bearing_deg: 0.0,
            distance_m: 0.0,
            depth_m: self.depth_m,
            arrives_in: None,
            radius_m: Some(radius_m.round()),
            task: None,
        });
    }
}

/// The contract's tour of `sector` as a briefing: spawn, each recorder
/// (nearest first), the buoy. `None` when a stop cannot be reached over the
/// navigation graph (an accepted sector's always can).
pub fn contract_chart(sector: &GeneratedSector) -> Option<Briefing> {
    let nav = &sector.nav;
    let graph = nav.nav_graph();
    let p = &sector.placements;
    let mut plot = Plotter {
        at: Xy::new(p.spawn.at.x, p.spawn.at.y),
        depth_m: p.spawn.at.z.round(),
        legs: Vec::new(),
    };
    let start_depth_m = plot.depth_m;

    let mut here = p.spawn.node;
    let mut left: Vec<(usize, &Site)> = p.recorders.iter().enumerate().collect();
    let mut stops: Vec<(String, &Site, LegTask)> = Vec::new();
    while !left.is_empty() {
        let mut best: Option<(f32, usize)> = None;
        for (k, (_, site)) in left.iter().enumerate() {
            let d = nav.path_length_m(&graph, here, site.node)?;
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, k));
            }
        }
        let (i, site) = left.remove(best?.1);
        here = site.node;
        stops.push((format!("recorder {}", i + 1), site, LegTask::Recover));
    }
    stops.push(("the buoy".to_string(), &p.extraction, LegTask::Extract));

    let mut here = p.spawn.node;
    for (what, site, task) in stops {
        let path = graph.path(NodeId(here), NodeId(site.node))?;
        // Back to the node the last stop hangs off, then along the links.
        let first = nav.nodes.get(here as usize)?;
        plot.leg(
            format!("back to {}", first.name),
            LegKind::Transit,
            first.pos,
        );
        for w in path.nodes.windows(2) {
            let (a, b) = (w[0].0, w[1].0);
            let link = nav
                .links
                .iter()
                .find(|l| (l.a == a && l.b == b) || (l.a == b && l.b == a))?;
            let (na, nb) = (nav.nodes.get(a as usize)?, nav.nodes.get(b as usize)?);
            let run = Xy::new(nb.pos.x - na.pos.x, nb.pos.y - na.pos.y).length();
            let name = format!("{} to {}", na.name, nb.name);
            let chamber = nb.chamber.map(|c| format!("chamber {c}"));
            match link.kind {
                LinkKind::Chimney if run <= SHAFT_RUN_M => {
                    let radius = sector
                        .graph
                        .passages
                        .get(link.passage)
                        .map_or(10.0, |p| p.radius_m);
                    plot.shaft(name, nb.pos.z, radius);
                }
                kind => {
                    let kind = match kind {
                        LinkKind::Chamber => LegKind::Transit,
                        LinkKind::Tunnel | LinkKind::Chimney | LinkKind::Squeeze => {
                            LegKind::Passage
                        }
                    };
                    plot.leg(name, kind, nb.pos);
                }
            }
            if let Some(leg) = plot.legs.last_mut() {
                leg.arrives_in = chamber;
            }
        }
        // The stop itself: the task goes on the last leg into it (a stop
        // on its node gets a leg of its own to carry it).
        if plot
            .leg(format!("to {what}"), LegKind::Transit, site.at)
            .is_none()
        {
            let depth_m = plot.depth_m;
            plot.legs.push(Leg {
                name: format!("to {what}"),
                kind: LegKind::Transit,
                bearing_deg: 0.0,
                distance_m: 0.0,
                depth_m,
                arrives_in: None,
                radius_m: None,
                task: None,
            });
        }
        if let Some(leg) = plot.legs.last_mut() {
            leg.task = Some(task);
        }
        here = site.node;
    }

    Some(Briefing {
        name: format!(
            "sector {} of campaign {:#018x}: the contract",
            sector.sector, sector.campaign.0
        ),
        start: "centre of the entry chamber".to_string(),
        start_depth_m,
        thermoclines_m: sector.thermoclines.iter().map(|t| t.depth_m).collect(),
        legs: plot.legs,
    })
}

/// The contract in the hand-built test sector, as a briefing: the ring
/// route (A, tunnel, B, chimney, C, tunnel, D, ramp, A) with a stop at each
/// recorder and the buoy at the end. The recorders and the buoy are where
/// the game ships them ([`mapscore::test_sector`](crate::mapscore::test_sector)).
/// The like-for-like of [`contract_chart`], for comparing the hand-built
/// map with generated ones.
pub fn test_sector_contract(s: &TestSector) -> Briefing {
    use crate::mapscore::test_sector::{BUOY, RECORDERS};
    let [_, b, c, d] = &s.chambers;
    let [rec_b, rec_c, rec_d] = RECORDERS;
    let mut plot = Plotter {
        at: Xy::new(s.spawn.x, s.spawn.y),
        depth_m: s.spawn.z.round(),
        legs: Vec::new(),
    };
    let start_depth_m = plot.depth_m;
    let mut go = |name: &str, kind: LegKind, to: TrenchPos, into: Option<&str>, task| {
        if let Some(leg) = plot.leg(name.to_string(), kind, to) {
            leg.arrives_in = into.map(str::to_string);
            leg.task = task;
        }
    };
    let (ab, ch, cd, ramp) = (&s.tunnel_ab, &s.chimney, &s.tunnel_cd, &s.ramp);
    let recover = Some(LegTask::Recover);
    go("A to tunnel A-B", LegKind::Transit, ab.a, None, None);
    go(ab.name, LegKind::Passage, ab.b, Some(b.name), None);
    go("to recorder B", LegKind::Transit, rec_b, None, recover);
    go("B to the chimney", LegKind::Transit, ch.a, None, None);
    plot.shaft(
        "chimney B-C".to_string(),
        (c.ceiling_m + c.floor_m) / 2.0,
        ch.radius_m,
    );
    if let Some(leg) = plot.legs.last_mut() {
        leg.arrives_in = Some(c.name.to_string());
    }
    let mut go = |name: &str, kind: LegKind, to: TrenchPos, into: Option<&str>, task| {
        if let Some(leg) = plot.leg(name.to_string(), kind, to) {
            leg.arrives_in = into.map(str::to_string);
            leg.task = task;
        }
    };
    go("to recorder C", LegKind::Transit, rec_c, None, recover);
    go("C to tunnel C-D", LegKind::Transit, cd.a, None, None);
    go(cd.name, LegKind::Passage, cd.b, Some(d.name), None);
    go("to recorder D", LegKind::Transit, rec_d, None, recover);
    go("D to the ramp", LegKind::Transit, ramp.a, None, None);
    go(
        ramp.name,
        LegKind::Passage,
        ramp.b,
        Some(s.chambers[0].name),
        None,
    );
    go(
        "to the buoy",
        LegKind::Transit,
        BUOY,
        None,
        Some(LegTask::Extract),
    );
    Briefing {
        name: "test sector: the contract".to_string(),
        start: format!("centre of {}", s.chambers[0].name),
        start_depth_m,
        thermoclines_m: vec![s.thermocline.depth_m],
        legs: plot.legs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate;

    fn sector(seed: u64) -> GeneratedSector {
        let cfg = GenConfig::default();
        accepted(Seed(seed), 0, &cfg, 8)
            .expect("the default config is valid")
            .expect("one of nine attempts is accepted")
            .0
    }

    #[test]
    fn attempt_zero_is_the_campaign_seed() {
        assert_eq!(attempt_seed(Seed(7), 0), Seed(7));
        assert_ne!(attempt_seed(Seed(7), 1), Seed(7));
        assert_ne!(attempt_seed(Seed(7), 1), attempt_seed(Seed(7), 2));
    }

    #[test]
    fn accepted_is_the_first_attempt_generate_accepts() {
        let cfg = GenConfig::default().for_sector(Seed(3), 0);
        let (s, attempt) = accepted(Seed(3), 0, &cfg, 8)
            .expect("valid config")
            .expect("accepted");
        for earlier in 0..attempt {
            assert!(generate(attempt_seed(Seed(3), earlier), 0, &cfg).is_err());
        }
        let again = generate(attempt_seed(Seed(3), attempt), 0, &cfg).expect("accepted");
        assert_eq!(s.content_hash(), again.content_hash());
    }

    /// Flown on paper, the chart passes within a metre or two of every
    /// stop, in the tour's order, and ends at the buoy.
    #[test]
    fn the_chart_visits_every_recorder_and_ends_at_the_buoy() {
        for seed in [1, 2, 5] {
            let s = sector(seed);
            let chart = contract_chart(&s).expect("an accepted sector has a tour");
            let p = &s.placements;
            assert!(chart.is_contract());
            let spawn = Xy::new(p.spawn.at.x, p.spawn.at.y);
            let mut recorders = 0;
            for wp in chart.waypoints() {
                let Some(task) = wp.leg.task else { continue };
                let end = spawn + wp.to;
                let near = |site: &Site| {
                    end.distance(Xy::new(site.at.x, site.at.y)) < 2.0
                        && (wp.leg.depth_m - site.at.z).abs() <= 0.5
                };
                match task {
                    LegTask::Recover => {
                        assert!(p.recorders.iter().any(near), "seed {seed}: {:?}", wp.leg);
                        recorders += 1;
                    }
                    LegTask::Extract => assert!(near(&p.extraction), "seed {seed}"),
                    LegTask::TakeAir => panic!("seed {seed}: no chart knows the drone"),
                }
            }
            assert_eq!(recorders, p.recorders.len(), "seed {seed}");
            let last = chart.legs.last().expect("legs");
            assert_eq!(last.task, Some(LegTask::Extract));
        }
    }

    #[test]
    fn the_test_sector_contract_stops_at_its_recorders_and_the_buoy() {
        use crate::mapscore::test_sector::{BUOY, RECORDERS};
        let s = pinger_trench::fixtures::test_sector();
        let chart = test_sector_contract(&s);
        assert!(chart.is_contract());
        let spawn = Xy::new(s.spawn.x, s.spawn.y);
        let stops: Vec<(LegTask, Xy, f32)> = chart
            .waypoints()
            .iter()
            .filter_map(|w| w.leg.task.map(|t| (t, spawn + w.to, w.leg.depth_m)))
            .collect();
        assert_eq!(stops.len(), 4);
        for (k, want) in RECORDERS.iter().chain([&BUOY]).enumerate() {
            let (task, at, depth) = stops[k];
            assert_eq!(task == LegTask::Extract, k == 3);
            assert!(at.distance(Xy::new(want.x, want.y)) < 2.0, "stop {k}");
            assert!((depth - want.z).abs() <= 0.5, "stop {k}");
        }
        assert_eq!(
            chart
                .legs
                .iter()
                .filter(|l| l.kind == LegKind::Shaft)
                .count(),
            1
        );
    }

    #[test]
    fn the_chart_is_the_same_every_time() {
        let a = contract_chart(&sector(4)).expect("chart");
        let b = contract_chart(&sector(4)).expect("chart");
        assert_eq!(a, b);
        assert!(a.legs.len() >= 4);
    }
}
