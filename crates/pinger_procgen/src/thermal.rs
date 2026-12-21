//! Thermoclines and SOFAR channels (P4-05).
//!
//! # Thermoclines
//! One per configured slot (the vertical slice has one). For each slot,
//! `thermal.depth_candidates` depths are drawn uniformly inside it, each with
//! an energy loss drawn from the slot's range (GDD 0.95–0.98). A candidate is
//! dropped if it lies inside some chamber's middle third (so the drop is a
//! deliberate move, never mid-chamber) or if no chimney crosses it. Of the
//! rest, the one under which the most chambers pass [`listener_ok`] wins; ties
//! go to the first drawn. The graph (P4-02, Q75) already keeps middle thirds
//! out of every slot and runs a shaft across the whole slot, so in practice
//! every candidate is allowed and the choice only maximises B8.
//!
//! # SOFAR channels
//! Off by default (`thermal.sofar.enabled`). When on, two neighbouring
//! thermoclines at most `max_thickness_m` apart bound a channel (GDD 6:
//! "thin depth bands trapped between two sharp thermoclines").
//!
//! # The Listener constraint (review B8)
//! P4-06 picks the Listener's patrol chambers; this module gives it the
//! predicate [`listener_ok`] (open question Q81): a chamber qualifies if a
//! thermocline lies at most `listener_reach_m` below its floor (the macro
//! chamber's `bottom_m`), or if a chimney from it crosses a thermocline. The
//! qualifying chambers are also in the metrics
//! ([`ThermalMetrics::listener_chambers`]).

use pinger_acoustics::ledger::SofarChannel;
use pinger_core::Seed;
use pinger_trench::Thermocline;
use serde::{Deserialize, Serialize};

use crate::config::GenConfig;
use crate::graph::{Draw, MacroGraph, PassageKind};
use crate::output::GenError;

/// What the thermal stage places.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Thermal {
    /// One per slot, shallowest first.
    pub thermoclines: Vec<Thermocline>,
    /// SOFAR channels, shallowest first (none unless enabled).
    pub sofar: Vec<SofarChannel>,
    /// Numbers for P4-06 and batch statistics.
    pub metrics: ThermalMetrics,
}

/// Numbers about the thermal layout.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ThermalMetrics {
    /// Chambers that may host a Listener patrol ([`listener_ok`]), ascending.
    pub listener_chambers: Vec<u32>,
}

/// Place the thermoclines (and SOFAR channels) for one sector from its
/// `"thermal"` stage seed. See the [module docs](self).
pub fn place_thermoclines(
    seed: Seed,
    cfg: &GenConfig,
    graph: &MacroGraph,
) -> Result<Thermal, GenError> {
    let t = &cfg.thermal;
    let mut draw = Draw::new(seed);
    let mut placed: Vec<Thermocline> = Vec::with_capacity(cfg.thermoclines.len());
    for (slot_index, slot) in cfg.thermoclines.iter().enumerate() {
        let mut best: Option<(usize, Thermocline)> = None;
        for _ in 0..t.depth_candidates {
            let candidate = Thermocline {
                depth_m: draw.span(slot.depth_m),
                energy_loss: draw.span(slot.energy_loss),
            };
            let mid_chamber = graph
                .chambers
                .iter()
                .any(|c| c.middle_third().contains(candidate.depth_m));
            if mid_chamber || graph.chimneys_across(candidate.depth_m).next().is_none() {
                continue;
            }
            let mut trial = placed.clone();
            trial.push(candidate);
            let score = listener_chambers(graph, &trial, t.listener_reach_m).len();
            if best.is_none_or(|(s, _)| score > s) {
                best = Some((score, candidate));
            }
        }
        let Some((_, chosen)) = best else {
            return Err(GenError::ThermoclinePlacement { slot: slot_index });
        };
        placed.push(chosen);
    }
    let sofar = if t.sofar.enabled {
        placed
            .windows(2)
            .filter(|w| w[1].depth_m - w[0].depth_m <= t.sofar.max_thickness_m)
            .map(|w| SofarChannel {
                top_m: w[0].depth_m,
                bottom_m: w[1].depth_m,
            })
            .collect()
    } else {
        Vec::new()
    };
    let metrics = ThermalMetrics {
        listener_chambers: listener_chambers(graph, &placed, t.listener_reach_m)
            .into_iter()
            .map(|i| i as u32)
            .collect(),
    };
    Ok(Thermal {
        thermoclines: placed,
        sofar,
        metrics,
    })
}

/// Review B8: whether chamber `chamber` may host a Listener patrol, so the
/// player there has a Thermocline Drop: a thermocline at most `reach_m` below
/// its floor, or a chimney from it through a thermocline.
pub fn listener_ok(
    graph: &MacroGraph,
    thermoclines: &[Thermocline],
    reach_m: f32,
    chamber: usize,
) -> bool {
    let floor = graph.chambers[chamber].bottom_m();
    let below = thermoclines
        .iter()
        .any(|t| (0.0..=reach_m).contains(&(t.depth_m - floor)));
    below
        || graph.passages.iter().any(|p| {
            p.kind == PassageKind::Chimney
                && (p.from == chamber || p.to == chamber)
                && thermoclines.iter().any(|t| p.crosses(t.depth_m))
        })
}

/// Every chamber that passes [`listener_ok`], ascending.
pub fn listener_chambers(
    graph: &MacroGraph,
    thermoclines: &[Thermocline],
    reach_m: f32,
) -> Vec<usize> {
    (0..graph.chambers.len())
        .filter(|&i| listener_ok(graph, thermoclines, reach_m, i))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Chamber, Passage};
    use pinger_core::TrenchPos;

    fn chamber(z: f32, h: f32) -> Chamber {
        Chamber {
            centre: TrenchPos::new(100.0, 100.0, z),
            radius_m: 40.0,
            half_height_m: h,
            room: crate::Room::Cavern,
        }
    }

    #[test]
    fn listener_needs_a_layer_close_below_or_a_chimney_through_one() {
        // 0: floor 3060; 1: floor 3150; 2: floor 3040, chimney 2-1 across 3100.
        let graph = MacroGraph {
            entry: 0,
            chambers: vec![
                chamber(3040.0, 20.0),
                chamber(3130.0, 20.0),
                chamber(3020.0, 20.0),
            ],
            passages: vec![Passage {
                from: 2,
                to: 1,
                a: TrenchPos::new(100.0, 100.0, 3020.0),
                b: TrenchPos::new(100.0, 100.0, 3130.0),
                radius_m: 9.0,
                kind: PassageKind::Chimney,
                width: crate::PassageWidth::Tunnel,
            }],
        };
        let layer = |d: f32| {
            vec![Thermocline {
                depth_m: d,
                energy_loss: 0.95,
            }]
        };
        // 3100 is 40 m below chamber 0's floor: allowed (edge included).
        assert!(listener_ok(&graph, &layer(3100.0), 40.0, 0));
        assert!(!listener_ok(&graph, &layer(3100.5), 40.0, 0));
        // Above the floor does not count.
        assert!(!listener_ok(&graph, &layer(3055.0), 40.0, 0));
        // Chambers 1 and 2 have the chimney across it.
        assert_eq!(
            listener_chambers(&graph, &layer(3100.0), 40.0),
            vec![0, 1, 2]
        );
        assert_eq!(listener_chambers(&graph, &layer(3100.5), 40.0), vec![1, 2]);
        // No thermocline, no Listener.
        assert!(listener_chambers(&graph, &[], 40.0).is_empty());
    }
}
