//! The threat dial (open question Q245): the generator steers how often the
//! Listener will come for the pilot, by where it puts things.
//!
//! The measure is the map score's **fast exposure**
//! ([`crate::mapscore`], `fast.exposure_s`): the seconds a pilot flying the
//! contract at speed is expected to be heard from the Listener's patrol.
//! Against play it predicts the Listener's strikes per dive (diagnosis
//! section 18: up to 67 s, 0.5 strikes a dive; 119 s and more, 1.9). The
//! dial's own effect, same tunables with and without it, is smaller
//! (section 19: 1.02 against 1.38 strikes a dive over 40 sectors).
//!
//! [`ThreatConfig::exposure_s`] lists the wanted exposure by sector index
//! (the campaign's progress; the last entry holds for every later sector).
//! The cave is carved once. Then the placement stage runs up to
//! [`ThreatConfig::attempts`] times, each with its own seed
//! (`"placement"`, `"placement/1"`, ...): recorders, buoy, patrol and prey
//! land elsewhere each time, and each result is scored. The first one whose
//! exposure is inside the wanted span is kept; if none is, the one nearest
//! to it. With [`ThreatConfig::reject`] a sector whose best placement is
//! still outside the span is rejected ([`GenError::Threat`]) and the caller
//! tries the next seed, as for any rejected sector: about two caves in five
//! cannot be made quiet enough for the first span by placement alone.
//! Without it the nearest placement stands, and [`ThreatMetrics`] says so.
//!
//! Off (`enabled: false`, or no spans): the first placement, unscored, as
//! before the dial.

use pinger_acoustics::ledger::SofarChannel;
use pinger_core::{Seed, StableHasher};
use pinger_trench::{Thermocline, TrenchSectorVolume};
use serde::{Deserialize, Serialize};

use crate::config::{GenConfig, Span};
use crate::graph::MacroGraph;
use crate::mapscore::{ScoreConfig, score_placements};
use crate::nav::SectorNav;
use crate::output::GenError;
use crate::placement::{PlacementMetrics, Placements, place};

/// The threat dial's settings (`procgen.ron` `threat`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreatConfig {
    /// Steer at all.
    pub enabled: bool,
    /// Placements tried per sector, at least 1.
    pub attempts: u32,
    /// Reject a sector whose best placement is outside the wanted span.
    pub reject: bool,
    /// The wanted fast exposure, seconds, by sector index; the last entry
    /// holds for later sectors. Empty: no steering.
    pub exposure_s: Vec<Span<f32>>,
}

impl Default for ThreatConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            attempts: 12,
            reject: true,
            exposure_s: vec![
                Span::new(15.0, 70.0),
                Span::new(60.0, 120.0),
                Span::new(110.0, 400.0),
            ],
        }
    }
}

impl ThreatConfig {
    /// The wanted span for sector `index`, if the dial is on.
    pub fn wanted(&self, index: u32) -> Option<Span<f32>> {
        if !self.enabled {
            return None;
        }
        self.exposure_s
            .get(index as usize)
            .or(self.exposure_s.last())
            .copied()
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if self.attempts == 0 {
            return Err("threat.attempts must be >= 1".into());
        }
        for s in &self.exposure_s {
            if !(s.min.is_finite() && s.max.is_finite() && 0.0 <= s.min && s.min <= s.max) {
                return Err(format!(
                    "threat.exposure_s spans need 0 <= min <= max, got {}..{}",
                    s.min, s.max
                ));
            }
        }
        Ok(())
    }
}

/// What the dial did for a sector.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ThreatMetrics {
    /// The kept placement's fast exposure, seconds (`None`: not scored, the
    /// dial is off or the contract's tour could not be scored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_exposure_s: Option<f32>,
    /// The wanted span, seconds (`None`: the dial is off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wanted_s: Option<Span<f32>>,
    /// Which placement attempt was kept (0: the first).
    pub attempt: u32,
    /// How many were tried.
    pub tried: u32,
    /// The kept one is inside the wanted span.
    pub in_span: bool,
}

impl ThreatMetrics {
    pub(crate) fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32(self.fast_exposure_s.unwrap_or(-1.0))
            .write_f32(self.wanted_s.map_or(-1.0, |s| s.min))
            .write_f32(self.wanted_s.map_or(-1.0, |s| s.max))
            .write_u64(u64::from(self.attempt))
            .write_u64(u64::from(self.tried))
            .write_u64(u64::from(self.in_span));
    }
}

/// How far `x` lies outside `span` (0 inside).
fn outside(span: Span<f32>, x: f32) -> f32 {
    (span.min - x).max(x - span.max).max(0.0)
}

/// The rock and passages a placement is tried in.
pub struct Cave<'a> {
    /// The campaign's macro graph.
    pub graph: &'a MacroGraph,
    /// Its navigation points.
    pub nav: &'a SectorNav,
    /// The carved volume.
    pub volume: &'a TrenchSectorVolume,
    /// Its thermoclines.
    pub thermoclines: &'a [Thermocline],
    /// Its SOFAR channels.
    pub sofar: &'a [SofarChannel],
}

/// Run the placement stage for sector `index` under the dial. `seed_of`
/// gives the seed of a stage name. See the [module docs](self).
pub fn place_for_threat(
    seed_of: &dyn Fn(&str) -> Seed,
    index: u32,
    cfg: &GenConfig,
    rated_depth_m: f32,
    cave: &Cave,
) -> Result<(Placements, PlacementMetrics, ThreatMetrics), GenError> {
    let try_place = |attempt: u32| {
        let stage = if attempt == 0 {
            "placement".to_owned()
        } else {
            format!("placement/{attempt}")
        };
        place(
            seed_of(&stage),
            cfg,
            rated_depth_m,
            cave.graph,
            cave.nav,
            cave.volume,
            cave.thermoclines,
        )
    };
    let Some(wanted) = cfg.threat.wanted(index) else {
        let (p, m) = try_place(0)?;
        return Ok((
            p,
            m,
            ThreatMetrics {
                tried: 1,
                ..ThreatMetrics::default()
            },
        ));
    };
    let score_cfg = ScoreConfig::default();
    let mut best: Option<(f32, Placements, PlacementMetrics, ThreatMetrics)> = None;
    let mut first_error = None;
    let mut tried = 0;
    for attempt in 0..cfg.threat.attempts {
        tried += 1;
        let (p, m) = match try_place(attempt) {
            Ok(ok) => ok,
            Err(e) => {
                first_error.get_or_insert(e);
                continue;
            }
        };
        let exposure = score_placements(
            cave.volume,
            cave.thermoclines,
            cave.sofar,
            cave.nav,
            &p,
            &score_cfg,
        )
        .map(|s| s.fast.exposure_s);
        // An unscorable tour is as far outside as can be.
        let miss = exposure.map_or(f32::INFINITY, |x| outside(wanted, x));
        if best.as_ref().is_none_or(|b| miss < b.0) {
            let metrics = ThreatMetrics {
                fast_exposure_s: exposure,
                wanted_s: Some(wanted),
                attempt,
                tried,
                in_span: miss == 0.0,
            };
            best = Some((miss, p, m, metrics));
        }
        if miss == 0.0 {
            break;
        }
    }
    match best {
        Some((_, p, m, mut t)) => {
            t.tried = tried;
            if cfg.threat.reject && !t.in_span {
                return Err(GenError::Threat {
                    exposure_s: t.fast_exposure_s.unwrap_or(f32::NAN),
                    min_s: wanted.min,
                    max_s: wanted.max,
                });
            }
            Ok((p, m, t))
        }
        None => Err(first_error.expect("at least one attempt, and it failed")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate;
    use crate::mapscore::score_generated;

    #[test]
    fn the_span_follows_the_sector_index_and_the_last_one_holds() {
        let t = ThreatConfig::default();
        assert_eq!(t.wanted(0), Some(Span::new(15.0, 70.0)));
        assert_eq!(t.wanted(1), Some(Span::new(60.0, 120.0)));
        assert_eq!(t.wanted(2), t.wanted(9));
        let off = ThreatConfig {
            enabled: false,
            ..t.clone()
        };
        assert_eq!(off.wanted(0), None);
        let none = ThreatConfig {
            exposure_s: vec![],
            ..t
        };
        assert_eq!(none.wanted(0), None);
    }

    #[test]
    fn bad_settings_are_rejected() {
        let mut cfg = GenConfig::default();
        cfg.threat.attempts = 0;
        assert!(cfg.validate().is_err());
        let mut cfg = GenConfig::default();
        cfg.threat.exposure_s = vec![Span::new(50.0, 10.0)];
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn outside_is_the_distance_to_the_span() {
        let s = Span::new(10.0, 20.0);
        assert_eq!(outside(s, 15.0), 0.0);
        assert_eq!(outside(s, 4.0), 6.0);
        assert_eq!(outside(s, 26.0), 6.0);
    }

    /// The kept placement's recorded exposure is the finished sector's
    /// score, and the dial moves it: an early sector is quieter than the
    /// same cave placed for a late one.
    #[test]
    fn the_dial_steers_the_exposure() {
        let mut quiet = GenConfig::default();
        quiet.threat.reject = false;
        quiet.threat.exposure_s = vec![Span::new(0.0, 60.0)];
        let mut loud = GenConfig::default();
        loud.threat.reject = false;
        loud.threat.exposure_s = vec![Span::new(120.0, 400.0)];
        let (mut moved, mut n) = (0, 0);
        for seed in 1..=6u64 {
            let (Ok(q), Ok(l)) = (
                generate(Seed(seed), 0, &quiet),
                generate(Seed(seed), 0, &loud),
            ) else {
                continue;
            };
            n += 1;
            for s in [&q, &l] {
                let t = s.metrics.threat;
                let scored = score_generated(s, &ScoreConfig::default())
                    .expect("scored")
                    .fast
                    .exposure_s;
                assert_eq!(t.fast_exposure_s, Some(scored), "seed {seed}");
                let w = t.wanted_s.expect("the dial is on");
                assert_eq!(t.in_span, outside(w, scored) == 0.0);
                assert!(t.tried >= 1 && t.attempt < t.tried);
            }
            // The same cave either way.
            assert_eq!(q.volume.slice_count(), l.volume.slice_count());
            assert_eq!(q.graph.chambers.len(), l.graph.chambers.len());
            let (eq, el) = (
                q.metrics.threat.fast_exposure_s.expect("scored"),
                l.metrics.threat.fast_exposure_s.expect("scored"),
            );
            assert!(eq <= el, "seed {seed}: quiet {eq} s, loud {el} s");
            if el - eq > 20.0 {
                moved += 1;
            }
        }
        assert!(n >= 3, "only {n} seeds generated");
        assert!(moved * 2 >= n, "the dial moved {moved} of {n} sectors");
    }

    #[test]
    fn a_sector_outside_the_span_is_rejected_or_kept_by_the_switch() {
        let mut cfg = GenConfig::default();
        // No sector is heard for less than a second and more than none.
        cfg.threat.exposure_s = vec![Span::new(0.001, 0.002)];
        cfg.threat.attempts = 2;
        assert!(matches!(
            generate(Seed(2), 0, &cfg),
            Err(GenError::Threat { .. })
        ));
        cfg.threat.reject = false;
        let s = generate(Seed(2), 0, &cfg).expect("kept");
        assert!(!s.metrics.threat.in_span);
        assert_eq!(s.metrics.threat.tried, 2);
    }

    #[test]
    fn off_is_the_first_placement_unscored() {
        let mut off = GenConfig::default();
        off.threat.enabled = false;
        let s = generate(Seed(2), 0, &off).expect("generates");
        let t = s.metrics.threat;
        assert_eq!((t.attempt, t.tried, t.fast_exposure_s), (0, 1, None));
        assert!(!t.in_span && t.wanted_s.is_none());
    }
}
