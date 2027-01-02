//! Placement (P4-06): spawn, recorders, extraction buoy, wreckage and the
//! creatures' homes and patrol.
//!
//! Every placement is a [`Site`]: a point in open water, the chamber it is in
//! (if any) and the [`SectorNav`] node it maps to. Points are found by
//! marching straight down from inside a chamber's protected core (P4-03), so
//! the water between them and the core is open and the carving's reachability
//! guarantee covers them. (A recorder moved above the depth rating may start
//! outside the core, still in the chamber's open water at its centre's
//! depth; the placement tests flood-fill every site.)
//!
//! * **Spawn**: the entry chamber's centre.
//! * **Recorders** (open question Q84): one site per non-entry chamber, a
//!   random point within `recorder_offset` radii of its centre,
//!   `recorder_above_floor_m` above the floor beneath. A site must lie at
//!   least `recorder_rating_margin_m` above the vessel's depth rating (P4-12,
//!   Q160), and at most `recorder_max_drop` half heights below the
//!   chamber's centre (deeper, the column fell down a shaft under the
//!   chamber): a drawn site that breaks either rule is replaced by the
//!   nearest usable one within `recorder_shallow_offset` radii (columns
//!   every 2 m); a chamber with none holds no recorder. The recorder sets: every set of
//!   `recorders` chambers whose nav-graph paths (chamber centre to chamber
//!   centre) are all at least `recorder_min_path_m` long and with at least
//!   `recorders_below_thermocline` sites below the deepest thermocline.
//!   None: [`GenError::RecorderDepth`] if the depth rule removed them all,
//!   else [`GenError::RecorderPlacement`].
//! * **Wreckage** (P4-04): beside each recorder, `wreck_pieces` debris pieces
//!   on the floor within `wreck_spread_m`, the first right under it; the
//!   material pass paints them metal.
//! * **Extraction buoy** (Q85): above the shallowest thermocline by
//!   `buoy_above_thermocline_m`, at the centre column of a non-entry chamber
//!   whose open water reaches that depth range with `buoy_clearance_m` to
//!   spare (as close to the thermocline as allowed). If none does, in the
//!   thermocline chimney's shaft.
//! * **Listener** (Q81, Q87): a patrol over `patrol_chambers` chambers that
//!   all pass [`listener_ok`] (review B8), joined by passages of the
//!   Listener's graph (no tunnel across a thermocline), at least one a
//!   chimney, never the entry chamber (`patrol_avoid_entry`). If none fits
//!   (below) and `patrol_pair_fallback` is on: two qualifying chambers
//!   joined by a chimney, walked out and back (the `test_sector` Listener's
//!   shape: chamber, chimney, chamber); then, with `patrol_level_fallback`,
//!   walks of 2 to `patrol_chambers.max` qualifying chambers without a
//!   chimney. Paths are walked out and back; the patrol starts at the
//!   chamber farthest from the spawn, which is its home.
//! * **The objectives against the patrol** (P4-12, Q161): a walk *fits* a
//!   recorder set and a buoy when it keeps out of the buoy's chamber or shaft
//!   passage (`patrol_avoid_buoy`) and leaves at least
//!   `patrol_quiet_recorders` recorder chambers off its chambers. The
//!   recorder set and the buoy are drawn among the pairs that admit a
//!   fitting walk (first tier that has one), preferring pairs with a walk
//!   whose every node (chamber centres, passage joints) lies at least
//!   `patrol_buoy_distance_m` (nav path) from the buoy; the patrol is drawn
//!   among the fitting walks, preferring, in order: that distance from the
//!   buoy, every chamber at least `patrol_spawn_distance_m` from the spawn,
//!   loops. No pair at all: [`GenError::ListenerPatrol`] if no walk exists,
//!   else [`GenError::PatrolObjectives`].
//! * **The contract's length** (Q315): only recorder sets and buoys with the
//!   buoy at most `buoy_max_path_m` from the spawn and every recorder, and the
//!   whole tour at most `contract_max_path_m`, are drawn from; none:
//!   [`GenError::LongContract`].
//! * **Latcher** (Q87): the floor under each chamber's middle (within
//!   `latcher_basin_radius` radii) is sampled every 2 m; a chamber whose
//!   floor is at least `latcher_min_silt` silt is a **silt basin**. The
//!   siltiest basin off the Listener's patrol (else on it but not its home,
//!   never the entry); its home is a random silt column of it clear of the
//!   recorders' wreckage, `latcher_above_silt_m` above the silt. None:
//!   [`GenError::LatcherTerritory`].
//!
//! * **Chatterer swarms** (P6-12, Q215): up to `prey_swarms`, one per
//!   distinct chamber of the Listener's patrol other than the entry (its
//!   home chamber last), at the
//!   chamber's centre, grazing it and the middle of the walk's passage to
//!   the next chamber. No draws.
//!
//! * **Siltbacks** (Q356, [`place_siltbacks`]): after the wreckage is
//!   painted, so that what it lies in is silt in the finished sector.
//!
//! # Determinism
//! One `ChaCha8Rng` from the stage seed, drawn in this order: the recorder
//! site of every non-entry chamber (chamber order), the recorder set, the
//! buoy, the patrol, the Latcher's column, then each recorder's wreck
//! pieces. Candidate lists are built in index order. The Siltbacks have a
//! seed of their own (`"siltbacks"`), so they moved nothing else.

use glam::Vec3;
use pinger_core::units::{CELL_SIZE_M, SLICE_SPACING_M};
use pinger_core::{DensityField, MaterialId, Seed, StableHasher, TrenchPos};
use pinger_trench::{Thermocline, TrenchSectorVolume, lerp_cell};
use serde::{Deserialize, Serialize};

use crate::config::GenConfig;
use crate::graph::{Chamber, Draw, MacroGraph, PassageKind};
use crate::materials::{Wreck, WreckPiece};
use crate::nav::{SectorNav, open_band};
use crate::output::GenError;
use crate::thermal::listener_ok;

/// Spacing of the floor samples for silt basins, metres.
const BASIN_STEP_M: f32 = 2.0;

/// Spacing of the columns searched for a recorder site above the depth
/// rating, metres.
const RECORDER_STEP_M: f32 = 2.0;

/// A placed point.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Site {
    /// Where, metres (open water).
    pub at: TrenchPos,
    /// The chamber it is in; `None` in a passage.
    pub chamber: Option<usize>,
    /// The [`SectorNav`] node it maps to (its chamber's centre, or the nearest node).
    pub node: u32,
}

/// Which creature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CreatureKind {
    /// Rests on a silt bed and latches onto passing hulls.
    Latcher,
    /// Patrols a loop of chambers.
    Listener,
    /// A Chatterer swarm (P6-12): the Listener's prey, grazing between two
    /// nodes of its patrol.
    Chatterer,
    /// Lies in the silt until a hull hums close by (Q356).
    Siltback,
}

/// Where a creature starts and what it patrols; P4-10 turns these into the
/// game's `creatures.ron` spawn list (`species`, `at`, `patrol`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreaturePlacement {
    /// Which creature.
    pub kind: CreatureKind,
    /// Its home (open water).
    pub home: Site,
    /// Nav node names it loops through (empty: it rests at home).
    pub patrol: Vec<String>,
    /// The chambers of its territory (the Latcher's basin, the Listener's patrol).
    pub territory: Vec<usize>,
}

/// Where things go in the sector (P4-06).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Placements {
    /// Where the sub starts: the entry chamber's centre.
    pub spawn: Site,
    /// The acoustic recorders to recover, in chamber order.
    pub recorders: Vec<Site>,
    /// The extraction buoy.
    pub extraction: Site,
    /// Metal debris beside each recorder (painted by the material pass).
    pub wrecks: Vec<Wreck>,
    /// The Latcher, the Listener, then the Siltbacks (the game's creature id
    /// order).
    pub creatures: Vec<CreaturePlacement>,
    /// The Chatterer swarms (P6-12), in the game's prey id order.
    #[serde(default)]
    pub swarms: Vec<CreaturePlacement>,
}

impl Placements {
    /// The creature of this kind, if placed.
    pub fn creature(&self, kind: CreatureKind) -> Option<&CreaturePlacement> {
        self.creatures.iter().find(|c| c.kind == kind)
    }

    pub(crate) fn hash_into(&self, h: &mut StableHasher) {
        let site = |h: &mut StableHasher, s: &Site| {
            h.write_f32(s.at.x)
                .write_f32(s.at.y)
                .write_f32(s.at.z)
                .write_u64(s.chamber.map_or(u64::MAX, |c| c as u64))
                .write_u64(u64::from(s.node));
        };
        site(h, &self.spawn);
        site(h, &self.extraction);
        h.write_u64(self.recorders.len() as u64);
        for r in &self.recorders {
            site(h, r);
        }
        for w in &self.wrecks {
            h.write_u64(w.recorder as u64);
            for p in &w.pieces {
                h.write_f32(p.at.x)
                    .write_f32(p.at.y)
                    .write_f32(p.at.z)
                    .write_f32(p.radius_m);
            }
        }
        for c in self.creatures.iter().chain(&self.swarms) {
            h.write_u64(c.kind as u64);
            site(h, &c.home);
            for name in &c.patrol {
                h.write_str(name);
            }
            for &t in &c.territory {
                h.write_u64(t as u64);
            }
        }
    }
}

/// Numbers about the placement, for batch statistics.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlacementMetrics {
    /// Shortest nav path between two recorders' chambers, metres.
    pub recorder_min_path_m: f32,
    /// How many recorder sets satisfied the rules.
    pub recorder_choices: u32,
    /// Recorders below the deepest thermocline.
    pub recorders_below_thermocline: u32,
    /// The buoy's height above the shallowest thermocline, metres.
    pub buoy_above_thermocline_m: f32,
    /// Whether the buoy had to go in the chimney shaft.
    pub buoy_in_shaft: bool,
    /// Silt fraction of the Latcher basin's floor.
    pub latcher_silt_coverage: f32,
    /// Silt basins found (any chamber but the entry).
    pub silt_basins: u32,
    /// Chambers on the Listener's patrol.
    pub patrol_chambers: u32,
    /// Whether the patrol is a loop (else out and back).
    pub patrol_is_loop: bool,
    /// Whether every patrol chamber is at least `patrol_spawn_distance_m`
    /// from the spawn.
    pub patrol_far_from_spawn: bool,
    /// How many patrols satisfied the rules (of the preferred shape).
    pub patrol_choices: u32,
    /// How far the deepest recorder lies above the depth rating, metres.
    pub recorder_rating_margin_m: f32,
    /// Recorder chambers off the Listener's patrol.
    pub quiet_recorders: u32,
    /// Whether the patrol goes through a chimney (else the level fallback).
    pub patrol_has_chimney: bool,
    /// Shortest nav path from the buoy to the patrol (a chamber centre or a
    /// passage joint on it), metres.
    pub patrol_buoy_path_m: f32,
}

impl PlacementMetrics {
    pub(crate) fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32(self.recorder_min_path_m)
            .write_u64(u64::from(self.recorder_choices))
            .write_u64(u64::from(self.recorders_below_thermocline))
            .write_f32(self.buoy_above_thermocline_m)
            .write_u64(u64::from(self.buoy_in_shaft))
            .write_f32(self.latcher_silt_coverage)
            .write_u64(u64::from(self.silt_basins))
            .write_u64(u64::from(self.patrol_chambers))
            .write_u64(u64::from(self.patrol_is_loop))
            .write_u64(u64::from(self.patrol_far_from_spawn))
            .write_u64(u64::from(self.patrol_choices))
            .write_f32(self.recorder_rating_margin_m)
            .write_u64(u64::from(self.quiet_recorders))
            .write_u64(u64::from(self.patrol_has_chimney))
            .write_f32(self.patrol_buoy_path_m);
    }
}

/// A walk through chambers for the Listener's patrol.
#[derive(Debug, Clone, PartialEq)]
struct Walk {
    chambers: Vec<usize>,
    /// `passages[k]` joins `chambers[k]` and `chambers[k + 1]` (for a loop,
    /// the last one joins the last chamber back to the first).
    passages: Vec<usize>,
    closed: bool,
}

/// Where the extraction buoy may go: its site, the chamber the Listener
/// must keep out of (its own, or in the shaft its node's) and, in the
/// thermocline chimney's shaft, that passage.
#[derive(Debug, Clone, Copy)]
struct BuoySpot {
    site: Site,
    chamber: Option<usize>,
    shaft: Option<usize>,
}

/// Place everything. See the [module docs](self). `rated_depth_m` is the
/// vessel's depth rating (`resources.ron` `depth_rating_m`): recorders stay
/// `recorder_rating_margin_m` above it.
pub fn place(
    seed: Seed,
    cfg: &GenConfig,
    rated_depth_m: f32,
    graph: &MacroGraph,
    nav: &SectorNav,
    volume: &TrenchSectorVolume,
    thermoclines: &[Thermocline],
) -> Result<(Placements, PlacementMetrics), GenError> {
    let pc = &cfg.placement;
    let mut draw = Draw::new(seed);
    let mut metrics = PlacementMetrics::default();
    let full = nav.nav_graph();
    let n = graph.chambers.len();
    let entry = graph.entry;
    let chamber_site = |i: usize, at: TrenchPos| Site {
        at,
        chamber: Some(i),
        node: nav.chamber_node(i),
    };
    let spawn = chamber_site(entry, graph.chambers[entry].centre);

    // Chamber-to-chamber path lengths over the full graph.
    let dist: Vec<Vec<f32>> = (0..n)
        .map(|i| {
            (0..n)
                .map(|j| {
                    nav.path_length_m(&full, nav.chamber_node(i), nav.chamber_node(j))
                        .unwrap_or(f32::INFINITY)
                })
                .collect()
        })
        .collect();

    // Recorders: the drawn site of each chamber, or (when that is too deep
    // or down a shaft) the usable site nearest to it; `free` ignores the
    // rating, to tell a depth rejection from the others.
    let max_z = rated_depth_m - pc.recorder_rating_margin_m;
    let site_below = |start: TrenchPos| {
        let floor = open_band(volume, start).1;
        let z = (floor - pc.recorder_above_floor_m).max(start.z);
        (TrenchPos::new(start.x, start.y, z), floor)
    };
    let mut sites: Vec<Option<(Site, f32)>> = vec![None; n];
    let mut free: Vec<Option<(Site, f32)>> = vec![None; n];
    for (i, c) in graph.chambers.iter().enumerate() {
        if i == entry {
            continue;
        }
        let off = draw.direction() * (pc.recorder_offset * c.radius_m * draw.unit());
        let drawn = TrenchPos::new(c.centre.x + off.x, c.centre.y + off.y, c.centre.z);
        let start = if volume.is_solid(drawn) {
            c.centre
        } else {
            drawn
        };
        let drawn_site = site_below(start);
        // Usable: in the chamber (not down a shaft under it), and, for
        // `sites`, above the rating.
        let in_chamber =
            |at: TrenchPos| at.z - c.centre.z <= pc.recorder_max_drop * c.half_height_m;
        let shallow = |at: TrenchPos| in_chamber(at) && at.z <= max_z;
        let radius = pc.recorder_shallow_offset.max(pc.recorder_offset);
        let pick = |usable: &dyn Fn(TrenchPos) -> bool| {
            if usable(drawn_site.0) {
                Some(drawn_site)
            } else {
                nearest_site(volume, c, radius, drawn, usable, &site_below)
            }
            .map(|(at, floor)| (chamber_site(i, at), floor))
        };
        free[i] = pick(&in_chamber);
        sites[i] = pick(&shallow);
    }
    let deepest = thermoclines
        .iter()
        .map(|t| t.depth_m)
        .fold(f32::NEG_INFINITY, f32::max);
    let recorder_sets = |sites: &[Option<(Site, f32)>]| {
        let below = |i: usize| sites[i].is_some_and(|(s, _)| s.at.z > deepest);
        let candidates: Vec<usize> = (0..n).filter(|&i| sites[i].is_some()).collect();
        let mut sets = Vec::new();
        combinations(
            &candidates,
            pc.recorders as usize,
            &mut Vec::new(),
            &mut |set| {
                let spaced = set.iter().enumerate().all(|(k, &a)| {
                    set[k + 1..]
                        .iter()
                        .all(|&b| dist[a][b] >= pc.recorder_min_path_m)
                });
                let deep = set.iter().filter(|&&i| below(i)).count() as u32;
                if spaced && deep >= pc.recorders_below_thermocline {
                    sets.push(set.to_vec());
                }
            },
        );
        sets
    };
    let sets = recorder_sets(&sites);
    metrics.recorder_choices = sets.len() as u32;
    if sets.is_empty() {
        return Err(if recorder_sets(&free).is_empty() {
            GenError::RecorderPlacement
        } else {
            GenError::RecorderDepth
        });
    }

    // Extraction buoy candidates.
    let upper = thermoclines
        .iter()
        .map(|t| t.depth_m)
        .fold(f32::INFINITY, f32::min);
    let above = pc.buoy_above_thermocline_m;
    let mut buoys = Vec::new();
    for (i, c) in graph.chambers.iter().enumerate() {
        if i == entry || volume.is_solid(c.centre) {
            continue;
        }
        let (top, bottom) = open_band(volume, c.centre);
        let lo = (top + pc.buoy_clearance_m).max(upper - above.max);
        let hi = (bottom - pc.buoy_clearance_m).min(upper - above.min);
        if lo <= hi {
            buoys.push(BuoySpot {
                site: chamber_site(i, TrenchPos::new(c.centre.x, c.centre.y, hi)),
                chamber: Some(i),
                shaft: None,
            });
        }
    }
    if buoys.is_empty() {
        metrics.buoy_in_shaft = true;
        let (k, at) = shaft_point(graph, upper - above.min).ok_or(GenError::ExtractionPlacement)?;
        let node = nav.nearest(at);
        buoys.push(BuoySpot {
            site: Site {
                at,
                chamber: None,
                node,
            },
            chamber: nav.nodes[node as usize].chamber,
            shaft: Some(k),
        });
    }

    // Listener patrol candidates (review B8, Q87).
    let reach = cfg.thermal.listener_reach_m;
    let qualifies: Vec<bool> = (0..n)
        .map(|i| {
            listener_ok(graph, thermoclines, reach, i) && !(pc.patrol_avoid_entry && i == entry)
        })
        .collect();
    // Tiers, each used only where the ones before admit no patrol: walks
    // of the configured size through a chimney, chimney pairs, then (Q161)
    // level walks of 2 or more chambers without one.
    let mut tiers = vec![patrol_walks(
        graph,
        nav,
        &qualifies,
        pc.patrol_chambers.min,
        pc.patrol_chambers.max,
        true,
    )];
    if pc.patrol_pair_fallback {
        tiers.push(patrol_walks(graph, nav, &qualifies, 2, 2, true));
    }
    if pc.patrol_level_fallback {
        tiers.push(patrol_walks(
            graph,
            nav,
            &qualifies,
            2,
            pc.patrol_chambers.max,
            false,
        ));
    }
    if tiers.iter().all(Vec::is_empty) {
        return Err(GenError::ListenerPatrol {
            qualifying: qualifies.iter().filter(|&&q| q).count() as u32,
        });
    }

    // The objectives against the patrol (Q161): the walks a recorder set and
    // a buoy admit (from the first tier that has any), and how close each
    // comes to the buoy (nav path to its nearest chamber or passage joint).
    let joints: Vec<Vec<u32>> = (0..graph.passages.len())
        .map(|k| {
            (0..nav.nodes.len() as u32)
                .filter(|&i| nav.nodes[i as usize].passage == Some(k))
                .collect()
        })
        .collect();
    let from_buoy: Vec<Vec<f32>> = buoys
        .iter()
        .map(|b| {
            (0..nav.nodes.len() as u32)
                .map(|i| {
                    nav.path_length_m(&full, b.site.node, i)
                        .unwrap_or(f32::INFINITY)
                })
                .collect()
        })
        .collect();
    let buoy_path_m = |w: &Walk, b: usize| {
        let chambers = w.chambers.iter().map(|&c| nav.chamber_node(c));
        let passages = w.passages.iter().flat_map(|&k| joints[k].iter().copied());
        chambers
            .chain(passages)
            .map(|i| from_buoy[b][i as usize])
            .fold(f32::INFINITY, f32::min)
    };
    let fits = |w: &Walk, set: &[usize], b: &BuoySpot| {
        let clear = !pc.patrol_avoid_buoy
            || (b.chamber.is_none_or(|c| !w.chambers.contains(&c))
                && b.shaft.is_none_or(|k| !w.passages.contains(&k)));
        let quiet = set.iter().filter(|c| !w.chambers.contains(c)).count() as u32;
        clear && quiet >= pc.patrol_quiet_recorders
    };
    let admitted = |set: &[usize], b: usize| -> Vec<&Walk> {
        tiers
            .iter()
            .map(|tier| -> Vec<&Walk> { tier.iter().filter(|w| fits(w, set, &buoys[b])).collect() })
            .find(|ws| !ws.is_empty())
            .unwrap_or_default()
    };
    // The contract as Moss calls it: the nearest recorder next, then the buoy.
    let short_enough = |set: &[usize], b: usize| {
        let to_buoy = |i: usize| from_buoy[b][nav.chamber_node(i) as usize];
        let farthest = set
            .iter()
            .chain([&entry])
            .map(|&i| to_buoy(i))
            .fold(0.0, f32::max);
        let (mut here, mut left, mut tour) = (entry, set.to_vec(), 0.0);
        while let Some(k) =
            (0..left.len()).min_by(|&x, &y| dist[here][left[x]].total_cmp(&dist[here][left[y]]))
        {
            let next = left.remove(k);
            tour += dist[here][next];
            here = next;
        }
        farthest <= pc.buoy_max_path_m && tour + to_buoy(here) <= pc.contract_max_path_m
    };
    // Every (set, buoy) short enough that admits a patrol; preferably one that keeps
    // `patrol_buoy_distance_m` from the buoy.
    let mut combos: Vec<(usize, usize, bool)> = Vec::new();
    let mut any_short = false;
    for (si, set) in sets.iter().enumerate() {
        for b in 0..buoys.len() {
            if !short_enough(set, b) {
                continue;
            }
            any_short = true;
            let ws = admitted(set, b);
            if !ws.is_empty() {
                let distant = ws
                    .iter()
                    .any(|w| buoy_path_m(w, b) >= pc.patrol_buoy_distance_m);
                combos.push((si, b, distant));
            }
        }
    }
    if combos.iter().any(|c| c.2) {
        combos.retain(|c| c.2);
    }
    if combos.is_empty() {
        return Err(if any_short {
            GenError::PatrolObjectives
        } else {
            GenError::LongContract
        });
    }
    let mut set_choices: Vec<usize> = combos.iter().map(|c| c.0).collect();
    set_choices.dedup();
    let chosen_index = set_choices[draw.index(set_choices.len())];
    let chosen = sets[chosen_index].clone();
    let recorders: Vec<(Site, f32)> = chosen
        .iter()
        .map(|&i| sites[i].expect("every chamber of a recorder set has a site"))
        .collect();
    metrics.recorder_min_path_m = chosen
        .iter()
        .enumerate()
        .flat_map(|(k, &a)| chosen[k + 1..].iter().map(move |&b| (a, b)))
        .map(|(a, b)| dist[a][b])
        .fold(f32::INFINITY, f32::min);
    metrics.recorders_below_thermocline =
        recorders.iter().filter(|(s, _)| s.at.z > deepest).count() as u32;
    metrics.recorder_rating_margin_m = recorders
        .iter()
        .map(|(s, _)| rated_depth_m - s.at.z)
        .fold(f32::INFINITY, f32::min);
    let buoy_choices: Vec<usize> = combos
        .iter()
        .filter(|c| c.0 == chosen_index)
        .map(|c| c.1)
        .collect();
    let b = buoy_choices[draw.index(buoy_choices.len())];
    let extraction = buoys[b].site;
    metrics.buoy_above_thermocline_m = upper - extraction.at.z;

    // Listener patrol. Preferences, in order: far from the buoy, every
    // chamber far from the spawn, then loops.
    let admitted = admitted(&chosen, b);
    let (pool, _) = prefer(admitted, |w| buoy_path_m(w, b) >= pc.patrol_buoy_distance_m);
    let (pool, far) = prefer(pool, |w| {
        w.chambers
            .iter()
            .all(|&c| dist[entry][c] >= pc.patrol_spawn_distance_m)
    });
    metrics.patrol_far_from_spawn = far;
    let (pool, _) = prefer(pool, |w| w.closed);
    metrics.patrol_choices = pool.len() as u32;
    let walk = orient(pool[draw.index(pool.len())].clone(), &dist, entry);
    metrics.patrol_chambers = walk.chambers.len() as u32;
    metrics.patrol_is_loop = walk.closed;
    metrics.patrol_has_chimney = walk
        .passages
        .iter()
        .any(|&k| graph.passages[k].kind == PassageKind::Chimney);
    metrics.patrol_buoy_path_m = buoy_path_m(&walk, b);
    metrics.quiet_recorders = chosen.iter().filter(|c| !walk.chambers.contains(c)).count() as u32;
    let home_chamber = walk.chambers[0];
    let listener = CreaturePlacement {
        kind: CreatureKind::Listener,
        home: chamber_site(home_chamber, graph.chambers[home_chamber].centre),
        patrol: patrol_names(nav, &walk),
        territory: walk.chambers.clone(),
    };

    // Latcher: its silt column must lie clear of the wreckage that will be
    // painted around the recorders.
    let wreck_reach = cfg.materials.wreck_spread_m
        + cfg.materials.wreck_piece_radius_m.max
        + pc.latcher_above_silt_m;
    let basins: Vec<Basin> = (0..n)
        .map(|i| {
            if i == entry {
                return Basin::default();
            }
            let mut b = silt_basin(volume, graph, i, pc.latcher_basin_radius);
            b.silt.retain(|&((x, y), _, _)| {
                recorders
                    .iter()
                    .all(|(r, _)| (r.at.x - x).hypot(r.at.y - y) > wreck_reach)
            });
            b
        })
        .collect();
    let is_basin = |i: usize| {
        i != entry && !basins[i].silt.is_empty() && basins[i].coverage >= pc.latcher_min_silt
    };
    metrics.silt_basins = (0..n).filter(|&i| is_basin(i)).count() as u32;
    let off_patrol: Vec<usize> = (0..n)
        .filter(|&i| is_basin(i) && !walk.chambers.contains(&i))
        .collect();
    let tier = if off_patrol.is_empty() {
        (0..n)
            .filter(|&i| is_basin(i) && i != home_chamber)
            .collect()
    } else {
        off_patrol
    };
    if tier.is_empty() {
        return Err(GenError::LatcherTerritory);
    }
    // The siltiest basin of the tier (the lowest index on a tie).
    let basin = tier.iter().copied().fold(tier[0], |best, i| {
        if basins[i].coverage > basins[best].coverage {
            i
        } else {
            best
        }
    });
    let b = &basins[basin];
    metrics.latcher_silt_coverage = b.coverage;
    let (column, floor, start_z) = b.silt[draw.index(b.silt.len())];
    let latcher_at = TrenchPos::new(
        column.0,
        column.1,
        (floor - pc.latcher_above_silt_m).max(start_z),
    );
    let latcher = CreaturePlacement {
        kind: CreatureKind::Latcher,
        home: chamber_site(basin, latcher_at),
        patrol: Vec::new(),
        territory: vec![basin],
    };

    // Chatterer swarms (P6-12, Q215): no draws. One per distinct chamber of
    // the Listener's patrol other than the entry, its home chamber last (the
    // Listener starts there), at the chamber's centre, grazing it and the
    // middle of the passage to the next chamber of the walk.
    let mut order: Vec<usize> = (1..walk.chambers.len()).collect();
    order.push(0);
    let mut used: Vec<usize> = Vec::new();
    order.retain(|&i| {
        let c = walk.chambers[i];
        let fresh = c != entry && !used.contains(&c);
        used.push(c);
        fresh
    });
    let swarms: Vec<CreaturePlacement> = order
        .into_iter()
        .take(pc.prey_swarms as usize)
        .map(|i| {
            let c = walk.chambers[i];
            let k = walk
                .passages
                .get(i)
                .or(walk.passages.get(i.wrapping_sub(1)));
            let mut patrol = vec![nav.nodes[nav.chamber_node(c) as usize].name.clone()];
            if let Some(node) = k.and_then(|&k| nav.passage_mid(k)) {
                patrol.push(nav.nodes[node as usize].name.clone());
            }
            CreaturePlacement {
                kind: CreatureKind::Chatterer,
                home: chamber_site(c, graph.chambers[c].centre),
                patrol,
                territory: vec![c],
            }
        })
        .collect();

    // Wreckage beside each recorder.
    let m = &cfg.materials;
    let mut wrecks = Vec::new();
    for (k, (site, floor)) in recorders.iter().enumerate() {
        let count = draw.count(m.wreck_pieces);
        let mut pieces = Vec::new();
        for p in 0..count {
            let radius_m = draw.span(m.wreck_piece_radius_m);
            let off = draw.direction() * (m.wreck_spread_m * draw.unit());
            let at = if p == 0 {
                TrenchPos::new(site.at.x, site.at.y, *floor)
            } else {
                let start = TrenchPos::new(site.at.x + off.x, site.at.y + off.y, site.at.z);
                if volume.is_solid(start) {
                    continue;
                }
                TrenchPos::new(start.x, start.y, open_band(volume, start).1)
            };
            pieces.push(WreckPiece { at, radius_m });
        }
        wrecks.push(Wreck {
            recorder: k,
            pieces,
        });
    }

    Ok((
        Placements {
            spawn,
            recorders: recorders.iter().map(|(s, _)| *s).collect(),
            extraction,
            wrecks,
            creatures: vec![latcher, listener],
            swarms,
        },
        metrics,
    ))
}

/// The Siltbacks of sector `sector` (Q356), for `placements` that are
/// otherwise done and a `volume` whose materials are final. None in the
/// sectors before `siltbacks_from_sector`, and fewer than `siltbacks` where
/// too few chambers have the silt.
///
/// A chamber qualifies if it is a silt basin (as for the Latcher) and is
/// neither the entry nor the Latcher's. A bed is a column of it whose floor is
/// silt, with water for the body, `siltback_bed_m` all round. Beds
/// `siltback_recorder_m` from a recorder of the chamber come first: the pilot
/// has business there. One chamber is drawn per Siltback, then one of its beds.
pub fn place_siltbacks(
    seed: Seed,
    sector: u32,
    cfg: &GenConfig,
    graph: &MacroGraph,
    nav: &SectorNav,
    volume: &TrenchSectorVolume,
    placements: &Placements,
) -> Vec<CreaturePlacement> {
    let pc = &cfg.placement;
    if sector < pc.siltbacks_from_sector || pc.siltbacks == 0 {
        return Vec::new();
    }
    let latcher = placements.creature(CreatureKind::Latcher);
    let bed = |&((x, y), floor, _): &((f32, f32), f32, f32)| {
        let z = floor - pc.siltback_above_silt_m;
        let r = pc.siltback_bed_m;
        [(0.0, 0.0), (r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r)]
            .iter()
            .all(|(dx, dy)| {
                let p = TrenchPos::new(x + dx, y + dy, z);
                !volume.is_solid(p) && {
                    let floor = open_band(volume, p).1;
                    material_at(volume, TrenchPos::new(p.x, p.y, floor + 0.5)) == MaterialId::Silt
                }
            })
            .then_some(TrenchPos::new(x, y, z))
    };
    let mut beds: Vec<(usize, Vec<TrenchPos>)> = (0..graph.chambers.len())
        .filter(|i| *i != graph.entry && latcher.is_none_or(|l| !l.territory.contains(i)))
        .filter_map(|i| {
            let b = silt_basin(volume, graph, i, pc.latcher_basin_radius);
            let at: Vec<TrenchPos> = b.silt.iter().filter_map(bed).collect();
            (b.coverage >= pc.latcher_min_silt && !at.is_empty()).then_some((i, at))
        })
        .collect();
    let by_recorder = |i: usize, at: &TrenchPos| {
        placements
            .recorders
            .iter()
            .filter(|r| r.chamber == Some(i))
            .any(|r| {
                pc.siltback_recorder_m
                    .contains((r.at.x - at.x).hypot(r.at.y - at.y))
            })
    };
    let mut draw = Draw::new(seed);
    let mut out = Vec::new();
    while out.len() < pc.siltbacks as usize && !beds.is_empty() {
        let near: Vec<(usize, Vec<TrenchPos>)> = beds
            .iter()
            .map(|(i, at)| {
                let near = at.iter().copied().filter(|p| by_recorder(*i, p));
                (*i, near.collect::<Vec<_>>())
            })
            .filter(|(_, at)| !at.is_empty())
            .collect();
        let pool = if near.is_empty() { &beds } else { &near };
        let (chamber, at) = &pool[draw.index(pool.len())];
        let (chamber, at) = (*chamber, at[draw.index(at.len())]);
        beds.retain(|(i, _)| *i != chamber);
        out.push(CreaturePlacement {
            kind: CreatureKind::Siltback,
            home: Site {
                at,
                chamber: Some(chamber),
                node: nav.chamber_node(chamber),
            },
            patrol: Vec::new(),
            territory: vec![chamber],
        });
    }
    out
}

/// The walks of `pool` that `keep`, and `true`; none: all of `pool`, and
/// `false` (a preference, not a rule).
fn prefer(pool: Vec<&Walk>, keep: impl Fn(&Walk) -> bool) -> (Vec<&Walk>, bool) {
    let kept: Vec<&Walk> = pool.iter().copied().filter(|w| keep(w)).collect();
    if kept.is_empty() {
        (pool, false)
    } else {
        (kept, true)
    }
}

/// Every `k`-subset of `items` (in order), lexicographically.
fn combinations(
    items: &[usize],
    k: usize,
    current: &mut Vec<usize>,
    out: &mut impl FnMut(&[usize]),
) {
    if current.len() == k {
        out(current);
        return;
    }
    let start = items
        .iter()
        .position(|&i| current.last().is_none_or(|&l| i > l))
        .unwrap_or(items.len());
    for idx in start..items.len() {
        if items.len() - idx < k - current.len() {
            break;
        }
        current.push(items[idx]);
        combinations(items, k, current, out);
        current.pop();
    }
}

/// A point on the carved centreline of a chimney that crosses depth `z`, at
/// depth `z`, and that chimney's passage index.
fn shaft_point(graph: &MacroGraph, z: f32) -> Option<(usize, TrenchPos)> {
    let (k, p) = graph
        .passages
        .iter()
        .enumerate()
        .find(|(_, p)| p.kind == PassageKind::Chimney && p.crosses(z))?;
    let (a, b) = (to_vec(p.a), to_vec(p.b));
    let q = a.lerp(b, ((z - a.z) / (b.z - a.z)).clamp(0.0, 1.0));
    Some((k, TrenchPos::new(q.x, q.y, z)))
}

/// The `usable` recorder site of chamber `c` nearest to `drawn`: of the
/// open columns within `offset` radii of its centre (sampled every
/// [`RECORDER_STEP_M`]), the first in scan order on a tie. `site_below`
/// turns a start point into the site under it and its floor.
fn nearest_site(
    volume: &TrenchSectorVolume,
    c: &Chamber,
    offset: f32,
    drawn: TrenchPos,
    usable: &dyn Fn(TrenchPos) -> bool,
    site_below: &impl Fn(TrenchPos) -> (TrenchPos, f32),
) -> Option<(TrenchPos, f32)> {
    let r = offset * c.radius_m;
    let steps = (r / RECORDER_STEP_M).floor() as i32;
    let mut best: Option<(f32, (TrenchPos, f32))> = None;
    for dy in -steps..=steps {
        for dx in -steps..=steps {
            let (ox, oy) = (dx as f32 * RECORDER_STEP_M, dy as f32 * RECORDER_STEP_M);
            if ox * ox + oy * oy > r * r {
                continue;
            }
            let start = TrenchPos::new(c.centre.x + ox, c.centre.y + oy, c.centre.z);
            if volume.is_solid(start) {
                continue;
            }
            let (at, floor) = site_below(start);
            if !usable(at) {
                continue;
            }
            let d = (at.x - drawn.x).powi(2) + (at.y - drawn.y).powi(2);
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, (at, floor)));
            }
        }
    }
    best.map(|(_, site)| site)
}

/// Every patrol candidate: simple paths and loops through chambers that
/// qualify, along passages of the Listener's graph, with `min..=max`
/// chambers and (if `through_chimney`) at least one chimney. Each walk
/// appears once (paths with the lower end first, loops from their lowest
/// chamber, second chamber below the last).
fn patrol_walks(
    graph: &MacroGraph,
    nav: &SectorNav,
    qualifies: &[bool],
    min: u32,
    max: u32,
    through_chimney: bool,
) -> Vec<Walk> {
    let n = graph.chambers.len();
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (k, p) in graph.passages.iter().enumerate() {
        if qualifies[p.from] && qualifies[p.to] && !nav.listener_excluded.contains(&k) {
            adj[p.from].push((p.to, k));
            adj[p.to].push((p.from, k));
        }
    }
    for list in &mut adj {
        list.sort_unstable();
    }
    let (min, max) = (min as usize, max as usize);
    let chimney = |ps: &[usize]| {
        !through_chimney
            || ps
                .iter()
                .any(|&k| graph.passages[k].kind == PassageKind::Chimney)
    };
    let mut out = Vec::new();
    for s in (0..n).filter(|&s| qualifies[s]) {
        let mut stack = vec![(vec![s], Vec::<usize>::new())];
        while let Some((chambers, passages)) = stack.pop() {
            let last = *chambers.last().expect("walks start with a chamber");
            let len = chambers.len();
            if len >= min && len <= max && chambers[0] < last && chimney(&passages) {
                out.push(Walk {
                    chambers: chambers.clone(),
                    passages: passages.clone(),
                    closed: false,
                });
            }
            // Close a loop back to the start, counted once: from its lowest
            // chamber, in the direction whose second chamber is the lower.
            let lowest = chambers.iter().all(|&c| c >= s);
            if lowest && len >= 3.max(min) && len <= max && chambers[1] < last {
                for &(next, k) in &adj[last] {
                    if next == s && !passages.contains(&k) {
                        let mut ps = passages.clone();
                        ps.push(k);
                        if chimney(&ps) {
                            out.push(Walk {
                                chambers: chambers.clone(),
                                passages: ps,
                                closed: true,
                            });
                        }
                    }
                }
            }
            if len == max {
                continue;
            }
            for &(next, k) in adj[last].iter().rev() {
                if chambers.contains(&next) {
                    continue;
                }
                let mut c = chambers.clone();
                c.push(next);
                let mut p = passages.clone();
                p.push(k);
                stack.push((c, p));
            }
        }
    }
    // A canonical order, whatever order the search found them in.
    out.sort_by(|a, b| {
        (a.closed, &a.chambers, &a.passages).cmp(&(b.closed, &b.chambers, &b.passages))
    });
    out.dedup();
    out
}

/// Start the walk at the chamber farthest (by nav path) from the entry: a
/// loop is rotated, a path reversed if its other end is farther.
fn orient(mut w: Walk, dist: &[Vec<f32>], entry: usize) -> Walk {
    let far = |c: usize| dist[entry][c];
    if w.closed {
        let start = (0..w.chambers.len())
            .max_by(|&a, &b| {
                far(w.chambers[a])
                    .total_cmp(&far(w.chambers[b]))
                    .then(b.cmp(&a))
            })
            .unwrap_or(0);
        w.chambers.rotate_left(start);
        w.passages.rotate_left(start);
    } else {
        let last = w.chambers.len() - 1;
        if far(w.chambers[last]) > far(w.chambers[0]) {
            w.chambers.reverse();
            w.passages.reverse();
        }
    }
    w
}

/// The patrol's node names: each chamber, then the middle of the passage to
/// the next. A path is walked out and back.
fn patrol_names(nav: &SectorNav, w: &Walk) -> Vec<String> {
    let chamber = |c: usize| nav.nodes[nav.chamber_node(c) as usize].name.clone();
    let mid = |k: usize| {
        let node = nav
            .passage_mid(k)
            .expect("every passage has at least one joint node");
        nav.nodes[node as usize].name.clone()
    };
    let mut names = Vec::new();
    for (i, &c) in w.chambers.iter().enumerate() {
        names.push(chamber(c));
        if let Some(&k) = w.passages.get(i) {
            names.push(mid(k));
        }
    }
    if !w.closed {
        for i in (0..w.passages.len()).rev() {
            names.push(mid(w.passages[i]));
            if i > 0 {
                names.push(chamber(w.chambers[i]));
            }
        }
    }
    names
}

/// The floor under the middle of a chamber.
#[derive(Debug, Clone, Default)]
struct Basin {
    /// Silt columns over columns with a floor (before any are set aside).
    coverage: f32,
    /// Silt columns: (x, y), floor depth, start depth.
    silt: Vec<((f32, f32), f32, f32)>,
}

/// Sample the floor under chamber `i` within `radius` of its radii.
fn silt_basin(volume: &TrenchSectorVolume, graph: &MacroGraph, i: usize, radius: f32) -> Basin {
    let c = &graph.chambers[i];
    let r = radius * c.radius_m;
    let steps = (r / BASIN_STEP_M).floor() as i32;
    let mut floors = 0u32;
    let mut silt = Vec::new();
    for dy in -steps..=steps {
        for dx in -steps..=steps {
            let (ox, oy) = (dx as f32 * BASIN_STEP_M, dy as f32 * BASIN_STEP_M);
            if ox * ox + oy * oy > r * r {
                continue;
            }
            let start = TrenchPos::new(c.centre.x + ox, c.centre.y + oy, c.centre.z);
            if volume.is_solid(start) {
                continue;
            }
            let floor = open_band(volume, start).1;
            if floor >= volume.z_bottom() {
                continue;
            }
            floors += 1;
            if material_at(volume, TrenchPos::new(start.x, start.y, floor + 0.5))
                == MaterialId::Silt
            {
                silt.push(((start.x, start.y), floor, start.z));
            }
        }
    }
    Basin {
        coverage: if floors == 0 {
            0.0
        } else {
            silt.len() as f32 / floors as f32
        },
        silt,
    }
}

/// The material slice interpolation gives at `p` (the densest of the two
/// slices' cells).
pub fn material_at(volume: &TrenchSectorVolume, p: TrenchPos) -> MaterialId {
    let u = (p.z - volume.z_origin()) / SLICE_SPACING_M;
    let s = u.floor();
    let (x, y) = (
        (p.x / CELL_SIZE_M).floor() as i32,
        (p.y / CELL_SIZE_M).floor() as i32,
    );
    let lower = volume.get(x, y, s as i32);
    let upper = volume.get(x, y, s as i32 + 1);
    lerp_cell(lower, upper, u - s)
        .material_id()
        .unwrap_or(MaterialId::Rock)
}

fn to_vec(p: TrenchPos) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Passage;
    use crate::nav::{NavPoint, SectorNav};

    fn chamber(x: f32) -> Chamber {
        Chamber {
            centre: TrenchPos::new(x, 100.0, 3050.0),
            radius_m: 30.0,
            half_height_m: 15.0,
            room: crate::Room::Cavern,
        }
    }

    fn passage(from: usize, to: usize, kind: PassageKind) -> Passage {
        Passage {
            from,
            to,
            a: TrenchPos::new(0.0, 0.0, 3050.0),
            b: TrenchPos::new(0.0, 0.0, 3050.0),
            radius_m: 9.0,
            kind,
            width: crate::PassageWidth::Tunnel,
        }
    }

    /// Chambers 0..5; a square 1-2-3-4 (2-3 a chimney) and a spur 0-1.
    fn square() -> MacroGraph {
        MacroGraph {
            entry: 0,
            chambers: (0..5).map(|i| chamber(100.0 * i as f32)).collect(),
            passages: vec![
                passage(0, 1, PassageKind::Tunnel),
                passage(1, 2, PassageKind::Tunnel),
                passage(2, 3, PassageKind::Chimney),
                passage(3, 4, PassageKind::Tunnel),
                passage(4, 1, PassageKind::Tunnel),
            ],
        }
    }

    /// A nav with one node per chamber and one joint per passage.
    fn nav_of(graph: &MacroGraph, excluded: Vec<usize>) -> SectorNav {
        let point = |name: String, chamber, passage| NavPoint {
            name,
            pos: TrenchPos::default(),
            top_m: 0.0,
            bottom_m: 0.0,
            chamber,
            passage,
            cleft: false,
        };
        let mut nodes: Vec<NavPoint> = (0..graph.chambers.len())
            .map(|i| point(format!("chamber {i}"), Some(i), None))
            .collect();
        nodes.extend((0..graph.passages.len()).map(|k| point(format!("p{k}"), None, Some(k))));
        SectorNav {
            nodes,
            listener_excluded: excluded,
            ..SectorNav::default()
        }
    }

    #[test]
    fn combinations_are_lexicographic_k_subsets() {
        let mut out = Vec::new();
        combinations(&[1, 2, 4, 6, 7], 3, &mut Vec::new(), &mut |s| {
            out.push(s.to_vec())
        });
        assert_eq!(out.len(), 10);
        assert_eq!(out[0], vec![1, 2, 4]);
        assert_eq!(out[9], vec![4, 6, 7]);
        assert!(out.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn patrol_walks_need_qualifying_chambers_and_a_chimney() {
        let g = square();
        let nav = nav_of(&g, vec![]);
        let all = [false, true, true, true, true];
        let walks = patrol_walks(&g, &nav, &all, 3, 4, true);
        // One loop 1-2-3-4, counted once.
        let loops: Vec<&Walk> = walks.iter().filter(|w| w.closed).collect();
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].chambers, vec![1, 2, 3, 4]);
        assert_eq!(loops[0].passages, vec![1, 2, 3, 4]);
        // Paths all contain the chimney 2-3 and are listed once.
        for w in walks.iter().filter(|w| !w.closed) {
            assert!(w.passages.contains(&2), "{w:?}");
            assert!(w.chambers[0] < *w.chambers.last().expect("non-empty"));
        }
        assert!(walks.iter().any(|w| w.chambers == vec![1, 2, 3]));
        // The entry (0) never appears: it does not qualify here.
        assert!(walks.iter().all(|w| !w.chambers.contains(&0)));
        // Chamber 3 not qualifying: no walk can use the chimney.
        let no3 = [false, true, true, false, true];
        assert!(patrol_walks(&g, &nav, &no3, 3, 4, true).is_empty());
        // Excluding tunnel 1-2 from the Listener's graph breaks the loop.
        let nav = nav_of(&g, vec![1]);
        let walks = patrol_walks(&g, &nav, &all, 3, 4, true);
        assert!(walks.iter().all(|w| !w.closed && !w.passages.contains(&1)));
        assert!(walks.iter().any(|w| w.chambers == vec![1, 4, 3, 2]));
        // The pair fallback: two chambers joined by the chimney.
        let pairs = patrol_walks(&g, &nav, &all, 2, 2, true);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].chambers, vec![2, 3]);
    }

    #[test]
    fn level_walks_need_no_chimney_and_preferences_fall_back() {
        let g = square();
        let nav = nav_of(&g, vec![]);
        // Chamber 3 not qualifying: no walk can use the chimney 2-3, but the
        // level fallback walks 1, 2 and 4 by tunnels.
        let no3 = [false, true, true, false, true];
        let level = patrol_walks(&g, &nav, &no3, 2, 4, false);
        assert!(level.iter().all(|w| !w.passages.contains(&2)));
        assert!(level.iter().any(|w| w.chambers == vec![2, 1, 4]));
        assert!(level.iter().any(|w| w.chambers == vec![1, 2]));
        // A preference keeps what matches, or everything when nothing does.
        let pool: Vec<&Walk> = level.iter().collect();
        let (kept, met) = prefer(pool.clone(), |w| w.chambers.len() == 3);
        assert!(met && kept.iter().all(|w| w.chambers.len() == 3));
        let (all, met) = prefer(pool.clone(), |w| w.closed);
        assert!(!met);
        assert_eq!(all, pool);
    }

    #[test]
    fn patrols_start_far_from_the_entry_and_name_their_nodes() {
        let g = square();
        let nav = nav_of(&g, vec![]);
        // Distance from the entry grows with the chamber index.
        let dist: Vec<Vec<f32>> = (0..5)
            .map(|i| (0..5).map(|j| (i as f32 - j as f32).abs()).collect())
            .collect();
        let path = Walk {
            chambers: vec![3, 2, 1],
            passages: vec![2, 1],
            closed: false,
        };
        let w = orient(path, &dist, 0);
        assert_eq!(w.chambers, vec![3, 2, 1], "3 is already the far end");
        let w = orient(
            Walk {
                chambers: vec![1, 2, 3],
                passages: vec![1, 2],
                closed: false,
            },
            &dist,
            0,
        );
        assert_eq!(
            (w.chambers, w.passages.clone()),
            (vec![3, 2, 1], vec![2, 1])
        );
        let names = patrol_names(
            &nav,
            &Walk {
                chambers: vec![3, 2, 1],
                passages: vec![2, 1],
                closed: false,
            },
        );
        assert_eq!(
            names,
            [
                "chamber 3",
                "p2",
                "chamber 2",
                "p1",
                "chamber 1",
                "p1",
                "chamber 2",
                "p2"
            ]
        );
        let ring = orient(
            Walk {
                chambers: vec![1, 2, 3, 4],
                passages: vec![1, 2, 3, 4],
                closed: true,
            },
            &dist,
            0,
        );
        assert_eq!(ring.chambers, vec![4, 1, 2, 3]);
        assert_eq!(ring.passages, vec![4, 1, 2, 3]);
        assert_eq!(
            patrol_names(&nav, &ring),
            [
                "chamber 4",
                "p4",
                "chamber 1",
                "p1",
                "chamber 2",
                "p2",
                "chamber 3",
                "p3"
            ]
        );
    }
}
