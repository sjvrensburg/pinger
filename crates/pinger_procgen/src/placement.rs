//! Placement (P4-06): spawn, recorders, extraction buoy, wreckage and the
//! creatures' homes and patrol.
//!
//! Every placement is a [`Site`]: a point in open water, the chamber it is in
//! (if any) and the [`SectorNav`] node it maps to. Points are found by
//! marching straight down from inside a chamber's protected core (P4-03), so
//! the water between them and the core is open and the carving's reachability
//! guarantee covers them.
//!
//! * **Spawn**: the entry chamber's centre.
//! * **Recorders** (open question Q84): one site per non-entry chamber, a
//!   random point within `recorder_offset` radii of its centre,
//!   `recorder_above_floor_m` above the floor beneath. Then a random choice
//!   among every set of `recorders` chambers whose nav-graph paths (chamber
//!   centre to chamber centre) are all at least `recorder_min_path_m` long
//!   and with at least `recorders_below_thermocline` sites below the deepest
//!   thermocline. None: [`GenError::RecorderPlacement`].
//! * **Wreckage** (P4-04): beside each recorder, `wreck_pieces` debris pieces
//!   on the floor within `wreck_spread_m`, the first right under it; the
//!   material pass paints them metal.
//! * **Extraction buoy** (Q85): above the shallowest thermocline by
//!   `buoy_above_thermocline_m`, at the centre column of a non-entry chamber
//!   whose open water reaches that depth range with `buoy_clearance_m` to
//!   spare (as close to the thermocline as allowed; a random chamber among
//!   those). If none does, in the thermocline chimney's shaft.
//! * **Listener** (Q81, Q87): a patrol over `patrol_chambers` chambers that
//!   all pass [`listener_ok`] (review B8), joined by passages of the
//!   Listener's graph (no tunnel across a thermocline), at least one a
//!   chimney, never the entry chamber (`patrol_avoid_entry`). Preferred:
//!   walks whose chambers all lie at least `patrol_spawn_distance_m` (nav
//!   path) from the spawn, then loops; otherwise a path walked out and back. The patrol starts at the
//!   chamber farthest from the spawn, which is its home. If no such walk
//!   exists and `patrol_pair_fallback` is on, two qualifying chambers joined
//!   by a chimney, walked out and back (the `test_sector` Listener's shape:
//!   chamber, chimney, chamber). None: [`GenError::ListenerPatrol`].
//! * **Latcher** (Q87): the floor under each chamber's middle (within
//!   `latcher_basin_radius` radii) is sampled every 2 m; a chamber whose
//!   floor is at least `latcher_min_silt` silt is a **silt basin**. The
//!   siltiest basin off the Listener's patrol (else on it but not its home,
//!   never the entry); its home is a random silt column of it clear of the
//!   recorders' wreckage, `latcher_above_silt_m` above the silt. None:
//!   [`GenError::LatcherTerritory`].
//!
//! # Determinism
//! One `ChaCha8Rng` from the stage seed, drawn in this order: the recorder
//! site of every non-entry chamber (chamber order), the recorder set, the
//! buoy chamber, the patrol, the Latcher's column, then each recorder's
//! wreck pieces. Candidate lists are built in index order.

use glam::Vec3;
use pinger_core::units::{CELL_SIZE_M, SLICE_SPACING_M};
use pinger_core::{DensityField, MaterialId, Seed, StableHasher, TrenchPos};
use pinger_trench::{Thermocline, TrenchSectorVolume, lerp_cell};
use serde::{Deserialize, Serialize};

use crate::config::GenConfig;
use crate::graph::{Draw, MacroGraph, PassageKind};
use crate::materials::{Wreck, WreckPiece};
use crate::nav::{SectorNav, open_band};
use crate::output::GenError;
use crate::thermal::listener_ok;

/// Spacing of the floor samples for silt basins, metres.
const BASIN_STEP_M: f32 = 2.0;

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
    /// The Latcher, then the Listener (the game's creature id order).
    pub creatures: Vec<CreaturePlacement>,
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
        for c in &self.creatures {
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
            .write_u64(u64::from(self.patrol_choices));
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

/// Place everything. See the [module docs](self).
pub fn place(
    seed: Seed,
    cfg: &GenConfig,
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

    // Recorders.
    let mut sites: Vec<Option<(Site, f32)>> = vec![None; n];
    for (i, c) in graph.chambers.iter().enumerate() {
        if i == entry {
            continue;
        }
        let off = draw.direction() * (pc.recorder_offset * c.radius_m * draw.unit());
        let mut start = TrenchPos::new(c.centre.x + off.x, c.centre.y + off.y, c.centre.z);
        if volume.is_solid(start) {
            start = c.centre;
        }
        let floor = open_band(volume, start).1;
        let z = (floor - pc.recorder_above_floor_m).max(start.z);
        let at = TrenchPos::new(start.x, start.y, z);
        sites[i] = Some((chamber_site(i, at), floor));
    }
    let deepest = thermoclines
        .iter()
        .map(|t| t.depth_m)
        .fold(f32::NEG_INFINITY, f32::max);
    let below = |i: usize| sites[i].is_some_and(|(s, _)| s.at.z > deepest);
    let candidates: Vec<usize> = (0..n).filter(|&i| i != entry).collect();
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
    metrics.recorder_choices = sets.len() as u32;
    if sets.is_empty() {
        return Err(GenError::RecorderPlacement);
    }
    let chosen = sets[draw.index(sets.len())].clone();
    let recorders: Vec<(Site, f32)> = chosen
        .iter()
        .map(|&i| sites[i].expect("every non-entry chamber has a site"))
        .collect();
    metrics.recorder_min_path_m = chosen
        .iter()
        .enumerate()
        .flat_map(|(k, &a)| chosen[k + 1..].iter().map(move |&b| (a, b)))
        .map(|(a, b)| dist[a][b])
        .fold(f32::INFINITY, f32::min);
    metrics.recorders_below_thermocline = chosen.iter().filter(|&&i| below(i)).count() as u32;

    // Extraction buoy.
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
            buoys.push(chamber_site(i, TrenchPos::new(c.centre.x, c.centre.y, hi)));
        }
    }
    let extraction = if buoys.is_empty() {
        metrics.buoy_in_shaft = true;
        let at = shaft_point(graph, upper - above.min).ok_or(GenError::ExtractionPlacement)?;
        Site {
            at,
            chamber: None,
            node: nav.nearest(at),
        }
    } else {
        buoys[draw.index(buoys.len())]
    };
    metrics.buoy_above_thermocline_m = upper - extraction.at.z;

    // Listener patrol.
    let reach = cfg.thermal.listener_reach_m;
    let qualifies: Vec<bool> = (0..n)
        .map(|i| {
            listener_ok(graph, thermoclines, reach, i) && !(pc.patrol_avoid_entry && i == entry)
        })
        .collect();
    let mut walks = patrol_walks(
        graph,
        nav,
        &qualifies,
        pc.patrol_chambers.min,
        pc.patrol_chambers.max,
    );
    if walks.is_empty() && pc.patrol_pair_fallback {
        walks = patrol_walks(graph, nav, &qualifies, 2, 2);
    }
    // Preferences, in order: every chamber far from the spawn, then loops.
    let far: Vec<&Walk> = walks
        .iter()
        .filter(|w| {
            w.chambers
                .iter()
                .all(|&c| dist[entry][c] >= pc.patrol_spawn_distance_m)
        })
        .collect();
    let pool: Vec<&Walk> = if far.is_empty() {
        walks.iter().collect()
    } else {
        far
    };
    let loops: Vec<&Walk> = pool.iter().copied().filter(|w| w.closed).collect();
    metrics.patrol_far_from_spawn = pool.iter().all(|w| {
        w.chambers
            .iter()
            .all(|&c| dist[entry][c] >= pc.patrol_spawn_distance_m)
    });
    let pool = if loops.is_empty() { pool } else { loops };
    metrics.patrol_choices = pool.len() as u32;
    if pool.is_empty() {
        return Err(GenError::ListenerPatrol {
            qualifying: qualifies.iter().filter(|&&q| q).count() as u32,
        });
    }
    let walk = orient(pool[draw.index(pool.len())].clone(), &dist, entry);
    metrics.patrol_chambers = walk.chambers.len() as u32;
    metrics.patrol_is_loop = walk.closed;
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
        },
        metrics,
    ))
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
/// depth `z`.
fn shaft_point(graph: &MacroGraph, z: f32) -> Option<TrenchPos> {
    let p = graph
        .passages
        .iter()
        .find(|p| p.kind == PassageKind::Chimney && p.crosses(z))?;
    let (a, b) = (to_vec(p.a), to_vec(p.b));
    let q = a.lerp(b, ((z - a.z) / (b.z - a.z)).clamp(0.0, 1.0));
    Some(TrenchPos::new(q.x, q.y, z))
}

/// Every patrol candidate: simple paths and loops through chambers that
/// qualify, along passages of the Listener's graph, with `min..=max`
/// chambers and at least one chimney. Each walk appears once (paths with
/// the lower end first, loops from their lowest chamber, second chamber
/// below the last).
fn patrol_walks(
    graph: &MacroGraph,
    nav: &SectorNav,
    qualifies: &[bool],
    min: u32,
    max: u32,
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
        ps.iter()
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
    use crate::graph::{Chamber, Passage};
    use crate::nav::{NavPoint, SectorNav};

    fn chamber(x: f32) -> Chamber {
        Chamber {
            centre: TrenchPos::new(x, 100.0, 3050.0),
            radius_m: 30.0,
            half_height_m: 15.0,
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
        let walks = patrol_walks(&g, &nav, &all, 3, 4);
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
        assert!(patrol_walks(&g, &nav, &no3, 3, 4).is_empty());
        // Excluding tunnel 1-2 from the Listener's graph breaks the loop.
        let nav = nav_of(&g, vec![1]);
        let walks = patrol_walks(&g, &nav, &all, 3, 4);
        assert!(walks.iter().all(|w| !w.closed && !w.passages.contains(&1)));
        assert!(walks.iter().any(|w| w.chambers == vec![1, 4, 3, 2]));
        // The pair fallback: two chambers joined by the chimney.
        let pairs = patrol_walks(&g, &nav, &all, 2, 2);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].chambers, vec![2, 3]);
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
