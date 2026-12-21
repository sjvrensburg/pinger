//! P4-04 and P4-06 acceptance over fixed seeds: material proportions inside
//! their configured ranges and no vents in the spawn chamber; spawn,
//! recorders, buoy, Latcher and Listener where the rules say; every
//! placement reachable through the carved water and on the nav graph; the
//! nav graph connected and the Listener's patrol routable on its own graph;
//! the whole thing deterministic and independent of the thread count.
//!
//! `PLACEMENT_SWEEP_SEEDS=N` widens the sweep (run it with `--release`; the
//! gate uses 12 seeds). Over seeds 0–255 (`--release`, 2026-12-13, P4-12):
//! 188 accepted (73.4 %); rejected: 43 `RecorderDepth` (no recorder set
//! above the depth rating), 23 `PatrolObjectives` (the only chimney is the
//! buoy's), 2 `RecorderPlacement`; 23 accepted patrols have no chimney.
//! Before P4-12: 254 (99.2 %).

use std::collections::VecDeque;

use pinger_core::units::{SLICE_SPACING_M, SOLID_DENSITY_THRESHOLD};
use pinger_core::{Cell, DensityField, MaterialId, Seed, TrenchPos};
use pinger_fauna::NodeId;
use pinger_procgen::{
    CreatureKind, EntryZone, GenConfig, GenError, GeneratedSector, LinkKind, PassageKind,
    PassageWidth, Site, generate, listener_ok, material_at,
};
use pinger_trench::TrenchSectorVolume;

fn sweep_seeds() -> u64 {
    std::env::var("PLACEMENT_SWEEP_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12)
}

/// Breadth-first flood fill of water cells (6-connected), independent of
/// the generator's.
fn reachable(v: &TrenchSectorVolume, start: (i32, i32, i32)) -> Vec<bool> {
    let (w, h, n) = (v.width() as i32, v.height() as i32, v.slice_count() as i32);
    let index = |x: i32, y: i32, s: i32| ((s * h + y) * w + x) as usize;
    let water = |x: i32, y: i32, s: i32| v.get(x, y, s).density_f32() < SOLID_DENSITY_THRESHOLD;
    let mut seen = vec![false; (w * h * n) as usize];
    let mut queue = VecDeque::new();
    if water(start.0, start.1, start.2) {
        seen[index(start.0, start.1, start.2)] = true;
        queue.push_back(start);
    }
    while let Some((x, y, s)) = queue.pop_front() {
        for (dx, dy, ds) in [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, 1),
            (0, 0, -1),
        ] {
            let (a, b, c) = (x + dx, y + dy, s + ds);
            if v.contains(a, b, c) && !seen[index(a, b, c)] && water(a, b, c) {
                seen[index(a, b, c)] = true;
                queue.push_back((a, b, c));
            }
        }
    }
    seen
}

/// Whether `p` is open water whose surrounding cells (the trilinear corners)
/// include one the flood fill reached.
fn reached(v: &TrenchSectorVolume, seen: &[bool], p: TrenchPos) -> bool {
    if v.is_solid(p) {
        return false;
    }
    let (w, h) = (v.width() as i32, v.height() as i32);
    let fx = (p.x - 0.5).floor() as i32;
    let fy = (p.y - 0.5).floor() as i32;
    let fs = ((p.z - v.z_origin()) / SLICE_SPACING_M).floor() as i32;
    (0..2).any(|dx| {
        (0..2).any(|dy| {
            (0..2).any(|ds| {
                let (x, y, s) = (fx + dx, fy + dy, fs + ds);
                v.contains(x, y, s) && seen[((s * h + y) * w + x) as usize]
            })
        })
    })
}

/// Count surface cells per material straight from the volume, and check no
/// vent lies in the entry zone.
fn recount(s: &GeneratedSector, zone: &EntryZone) -> Result<[u64; 4], String> {
    let v = &s.volume;
    let (w, h, n) = (v.width() as i32, v.height() as i32, v.slice_count() as i32);
    let mut cells = vec![Cell::WATER; (w * h * n) as usize];
    for (r, row) in cells.chunks_mut(w as usize).enumerate() {
        let (y, sl) = (r as i32 % h, r as i32 / h);
        v.read_row(0, y, sl, row);
    }
    let get = |x: i32, y: i32, sl: i32| {
        if v.contains(x, y, sl) {
            cells[((sl * h + y) * w + x) as usize]
        } else {
            TrenchSectorVolume::OUTSIDE
        }
    };
    let mut counts = [0u64; 4]; // surface, silt, vent, metal
    for sl in 0..n {
        let z = v.slice_depth(sl as u32);
        for y in 0..h {
            for x in 0..w {
                let c = get(x, y, sl);
                let m = c.material_id();
                let surface = c.density > 0
                    && [
                        (1, 0, 0),
                        (-1, 0, 0),
                        (0, 1, 0),
                        (0, -1, 0),
                        (0, 0, 1),
                        (0, 0, -1),
                    ]
                    .iter()
                    .any(|&(dx, dy, ds)| get(x + dx, y + dy, sl + ds).density < 255);
                if !surface {
                    if matches!(
                        m,
                        Some(MaterialId::Silt | MaterialId::Vent | MaterialId::Metal)
                    ) {
                        return Err(format!("({x}, {y}, {sl}) painted but not a surface cell"));
                    }
                    continue;
                }
                counts[0] += 1;
                match m {
                    Some(MaterialId::Silt) => counts[1] += 1,
                    Some(MaterialId::Vent) => {
                        counts[2] += 1;
                        let at = TrenchPos::new(x as f32 + 0.5, y as f32 + 0.5, z);
                        if zone.contains(at) {
                            return Err(format!("vent at {at:?} in the spawn chamber's zone"));
                        }
                    }
                    Some(MaterialId::Metal) => counts[3] += 1,
                    Some(MaterialId::Rock) => {}
                    other => return Err(format!("({x}, {y}, {sl}) is {other:?}")),
                }
            }
        }
    }
    Ok(counts)
}

fn check_materials(s: &GeneratedSector, cfg: &GenConfig) -> Result<(), String> {
    let m = &s.metrics.materials;
    let zone = EntryZone::of(cfg, &s.graph);
    let counts = recount(s, &zone)?;
    let stored = [m.surface_cells, m.silt_cells, m.vent_cells, m.metal_cells];
    if counts != stored {
        return Err(format!("recounted {counts:?}, metrics say {stored:?}"));
    }
    let c = &cfg.materials;
    for (what, cells, range) in [
        ("silt", m.silt_cells, c.silt_fraction),
        ("vent", m.vent_cells, c.vent_fraction),
        ("metal", m.metal_cells, c.metal_fraction),
        ("rock", m.rock_cells(), c.rock_fraction),
    ] {
        if !range.contains(m.fraction(cells)) {
            return Err(format!("{what} {} outside {range:?}", m.fraction(cells)));
        }
    }
    if m.fault_lines < c.fault_lines.min || m.fault_lines > c.fault_lines.max {
        return Err(format!("{} fault lines", m.fault_lines));
    }
    // Every wreck piece painted something metal nearby.
    for wreck in &s.placements.wrecks {
        for p in &wreck.pieces {
            let r = p.radius_m + SLICE_SPACING_M;
            let near = (-(r as i32)..=r as i32).any(|dz| {
                (-(r as i32)..=r as i32).any(|dx| {
                    let q = TrenchPos::new(p.at.x + dx as f32, p.at.y, p.at.z + dz as f32);
                    material_at(&s.volume, q) == MaterialId::Metal
                })
            });
            if !near {
                return Err(format!("no metal near wreck piece {p:?}"));
            }
        }
    }
    Ok(())
}

fn check_placements(s: &GeneratedSector, cfg: &GenConfig) -> Result<(), String> {
    let pc = &cfg.placement;
    let g = &s.graph;
    let pl = &s.placements;
    let nav = &s.nav;
    let full = nav.nav_graph();
    let listener_graph = nav.listener_nav_graph();
    let path_m = |a: u32, b: u32| {
        full.path(NodeId(a), NodeId(b))
            .map(|p| p.length_m)
            .ok_or(format!("no nav path {a} -> {b}"))
    };

    // Spawn: the entry chamber's centre.
    if pl.spawn.chamber != Some(g.entry) || pl.spawn.at != g.chambers[g.entry].centre {
        return Err(format!("spawn {:?}", pl.spawn));
    }

    // Recorders: distinct non-entry chambers, far apart, one deep enough.
    let rec = &pl.recorders;
    if rec.len() != pc.recorders as usize {
        return Err(format!("{} recorders", rec.len()));
    }
    let deepest = s
        .thermoclines
        .iter()
        .map(|t| t.depth_m)
        .fold(f32::NEG_INFINITY, f32::max);
    let mut below = 0;
    for (i, a) in rec.iter().enumerate() {
        let ca = a.chamber.ok_or("a recorder outside a chamber")?;
        if ca == g.entry {
            return Err("a recorder in the entry chamber".into());
        }
        below += u32::from(a.at.z > deepest);
        for b in &rec[i + 1..] {
            let cb = b.chamber.ok_or("a recorder outside a chamber")?;
            if ca == cb {
                return Err(format!("two recorders in chamber {ca}"));
            }
            let d = path_m(nav.chamber_node(ca), nav.chamber_node(cb))?;
            if d < pc.recorder_min_path_m {
                return Err(format!("recorders in {ca} and {cb} only {d:.0} m apart"));
            }
        }
    }
    if below < pc.recorders_below_thermocline {
        return Err(format!("only {below} recorders below the thermocline"));
    }
    // ... and above the vessel's depth rating by the margin (P4-12).
    let max_z = pinger_procgen::rated_depth_m() - pc.recorder_rating_margin_m;
    if let Some(r) = rec.iter().find(|r| r.at.z > max_z) {
        return Err(format!("recorder at {:.1} m, below {max_z} m", r.at.z));
    }
    // ... and in its chamber, not down a shaft under it.
    for r in rec {
        let c = &g.chambers[r.chamber.ok_or("a recorder outside a chamber")?];
        if r.at.z - c.centre.z > pc.recorder_max_drop * c.half_height_m {
            return Err(format!("recorder {:?} down a shaft under {c:?}", r.at));
        }
    }

    // Extraction: above the shallowest thermocline by the configured height.
    let upper = s
        .thermoclines
        .iter()
        .map(|t| t.depth_m)
        .fold(f32::INFINITY, f32::min);
    let above = upper - pl.extraction.at.z;
    if !pc.buoy_above_thermocline_m.contains(above) {
        return Err(format!("buoy {above:.1} m above the thermocline"));
    }
    if pl.extraction.chamber == Some(g.entry) {
        return Err("buoy in the entry chamber".into());
    }

    // Latcher: resting over silt in a basin, not the entry.
    let latcher = pl
        .creature(CreatureKind::Latcher)
        .ok_or("no Latcher placed")?;
    let basin = latcher.home.chamber.ok_or("Latcher outside a chamber")?;
    if basin == g.entry || latcher.territory != vec![basin] || !latcher.patrol.is_empty() {
        return Err(format!("Latcher {latcher:?}"));
    }
    let floor = pinger_procgen::open_band(&s.volume, latcher.home.at).1;
    if material_at(
        &s.volume,
        TrenchPos::new(latcher.home.at.x, latcher.home.at.y, floor + 0.5),
    ) != MaterialId::Silt
    {
        return Err("the Latcher does not rest over silt".into());
    }
    if floor - latcher.home.at.z > pc.latcher_above_silt_m + 0.01 {
        return Err(format!(
            "Latcher {:.1} m above the silt",
            floor - latcher.home.at.z
        ));
    }
    if s.metrics.placement.latcher_silt_coverage < pc.latcher_min_silt {
        return Err("Latcher basin not silty enough".into());
    }

    // Listener: B8 chambers only, through a chimney, routable on its graph.
    let listener = pl
        .creature(CreatureKind::Listener)
        .ok_or("no Listener placed")?;
    let reach = cfg.thermal.listener_reach_m;
    let patrol = &listener.territory;
    for &c in patrol {
        if !listener_ok(g, &s.thermoclines, reach, c) {
            return Err(format!("patrol chamber {c} fails review B8"));
        }
        if pc.patrol_avoid_entry && c == g.entry {
            return Err("patrol through the entry".into());
        }
    }
    let distinct = {
        let mut d = patrol.clone();
        d.sort_unstable();
        d.dedup();
        d.len()
    };
    let strict = distinct >= pc.patrol_chambers.min as usize;
    let fallback = (pc.patrol_pair_fallback || pc.patrol_level_fallback) && distinct == 2;
    if !(strict || fallback) {
        return Err(format!("patrol over {distinct} chambers"));
    }
    // Clear of the objectives (P4-12): never the buoy's chamber, and enough
    // recorder chambers off the patrol.
    if let Some(c) = pl.extraction.chamber
        && patrol.contains(&c)
    {
        return Err(format!("the patrol passes the buoy's chamber {c}"));
    }
    let quiet = rec
        .iter()
        .filter(|r| r.chamber.is_some_and(|c| !patrol.contains(&c)))
        .count() as u32;
    if quiet < pc.patrol_quiet_recorders {
        return Err(format!("only {quiet} recorder chambers off the patrol"));
    }
    if s.metrics.placement.quiet_recorders != quiet {
        return Err("metrics.quiet_recorders disagrees".into());
    }
    if listener.home.chamber != Some(patrol[0]) {
        return Err("the Listener's home is not its first patrol chamber".into());
    }
    // Chatterer swarms (P6-12, Q215): one per distinct patrol chamber other
    // than the entry, as many as asked for and fit, the Listener's home last,
    // each at its chamber's centre with a patrol of named nav nodes.
    let mut prey_chambers: Vec<usize> = patrol[1..]
        .iter()
        .chain(&patrol[..1])
        .copied()
        .filter(|&c| c != g.entry)
        .collect();
    let mut seen_c = Vec::new();
    prey_chambers.retain(|c| {
        let fresh = !seen_c.contains(c);
        seen_c.push(*c);
        fresh
    });
    prey_chambers.truncate(pc.prey_swarms as usize);
    let swarm_chambers: Vec<usize> = pl.swarms.iter().filter_map(|w| w.home.chamber).collect();
    if swarm_chambers != prey_chambers || swarm_chambers.len() != pl.swarms.len() {
        return Err(format!(
            "swarms in {swarm_chambers:?}, expected {prey_chambers:?}"
        ));
    }
    for w in &pl.swarms {
        let c = w.home.chamber.ok_or("a swarm outside a chamber")?;
        if w.kind != CreatureKind::Chatterer || w.territory != vec![c] {
            return Err(format!("swarm in {c}: {w:?}"));
        }
        if w.home.chamber == pl.spawn.chamber {
            return Err(format!("a swarm in the spawn chamber {c}"));
        }
        let first = w.patrol.first().ok_or("a swarm without a patrol")?;
        if *first != nav.nodes[nav.chamber_node(c) as usize].name {
            return Err(format!("swarm in {c} grazes from {first}"));
        }
        for name in &w.patrol {
            if !nav.nodes.iter().any(|n| &n.name == name) {
                return Err(format!("swarm in {c}: no nav node {name}"));
            }
        }
    }
    let ids: Vec<u32> = listener
        .patrol
        .iter()
        .map(|name| nav.find(name).ok_or(format!("patrol node {name} missing")))
        .collect::<Result<_, _>>()?;
    if ids.first() != Some(&nav.chamber_node(patrol[0])) {
        return Err("the patrol does not start at home".into());
    }
    let mut chimney = false;
    for (k, &a) in ids.iter().enumerate() {
        let b = ids[(k + 1) % ids.len()];
        let route = listener_graph
            .path(NodeId(a), NodeId(b))
            .ok_or(format!("no Listener route {a} -> {b}"))?;
        for pair in route.nodes.windows(2) {
            let edge = listener_graph
                .edge_between(pair[0], pair[1])
                .ok_or("route along a missing edge")?;
            chimney |= edge.kind == pinger_fauna::EdgeKind::Chimney;
        }
        for node in &route.nodes {
            if let Some(c) = nav.nodes[node.0 as usize].chamber
                && !patrol.contains(&c)
            {
                return Err(format!("the patrol route passes chamber {c}"));
            }
            if *node == NodeId(pl.extraction.node) {
                return Err("the patrol route passes the buoy's node".into());
            }
        }
    }
    // A chimney, unless no patrol through one could keep clear of the
    // objectives (the level fallback, Q161).
    if !chimney && !pc.patrol_level_fallback {
        return Err("the patrol uses no chimney".into());
    }
    if chimney != s.metrics.placement.patrol_has_chimney {
        return Err("metrics.patrol_has_chimney disagrees with the route".into());
    }

    // Every placement: open water, reachable, mapped to a node on the graph.
    let v = &s.volume;
    let seen = reachable(
        v,
        (
            pl.spawn.at.x.floor() as i32,
            pl.spawn.at.y.floor() as i32,
            ((pl.spawn.at.z - v.z_origin()) / SLICE_SPACING_M).round() as i32,
        ),
    );
    let mut sites: Vec<(&str, Site)> = vec![("spawn", pl.spawn), ("extraction", pl.extraction)];
    sites.extend(rec.iter().map(|r| ("recorder", *r)));
    sites.extend(pl.creatures.iter().map(|c| ("creature", c.home)));
    sites.extend(pl.swarms.iter().map(|c| ("swarm", c.home)));
    for (what, site) in sites {
        if !reached(v, &seen, site.at) {
            return Err(format!("{what} at {:?} is not reachable", site.at));
        }
        if site.node as usize >= nav.nodes.len() {
            return Err(format!("{what} maps to no node"));
        }
        if let Some(c) = site.chamber
            && site.node != nav.chamber_node(c)
        {
            return Err(format!("{what} in chamber {c} maps to node {}", site.node));
        }
        path_m(nav.chamber_node(g.entry), site.node)?;
    }
    Ok(())
}

fn check_nav(s: &GeneratedSector, cfg: &GenConfig) -> Result<(), String> {
    let nav = &s.nav;
    let g = nav.nav_graph();
    for i in 0..nav.nodes.len() as u32 {
        if g.path(NodeId(0), NodeId(i)).is_none() {
            return Err(format!("node {} cut off", nav.nodes[i as usize].name));
        }
    }
    for (i, c) in s.graph.chambers.iter().enumerate() {
        let n = &nav.nodes[i];
        if n.chamber != Some(i)
            || n.pos != c.centre
            || !(n.top_m < c.centre.z && c.centre.z < n.bottom_m)
        {
            return Err(format!("chamber node {i}: {n:?}"));
        }
    }
    for (k, p) in s.graph.passages.iter().enumerate() {
        if nav.passage_mid(k).is_none() {
            return Err(format!("passage {k} has no node"));
        }
        let along: Vec<_> = nav.links.iter().filter(|l| l.passage == k).collect();
        let kind = match (p.width, p.kind) {
            (PassageWidth::Squeeze, _) => LinkKind::Squeeze,
            (_, PassageKind::Tunnel) => LinkKind::Tunnel,
            (_, PassageKind::Chimney) => LinkKind::Chimney,
        };
        if !along.iter().any(|l| l.kind == kind) && along.len() > 2 {
            return Err(format!("passage {k} has no {kind:?} link"));
        }
        for l in along.iter().filter(|l| l.kind != LinkKind::Chamber) {
            if l.clearance_m < cfg.carve.min_horizontal_clearance_m {
                return Err(format!("passage {k} link clearance {:.1} m", l.clearance_m));
            }
        }
    }
    // The Listener's graph keeps every chimney and drops exactly the tunnels
    // that cross a thermocline.
    let lg = nav.listener_nav_graph();
    for e in lg.edges() {
        let crossing = e.thermocline_crossings > 0;
        if crossing && e.kind == pinger_fauna::EdgeKind::Tunnel {
            return Err("a tunnel across a thermocline on the Listener's graph".into());
        }
        if e.kind == pinger_fauna::EdgeKind::Squeeze {
            return Err("a squeeze on the Listener's graph".into());
        }
    }
    // Q315: the way home and the whole contract stay within the air.
    let full = nav.nav_graph();
    let way = |a: u32, b: u32| nav.path_length_m(&full, a, b).unwrap_or(f32::INFINITY);
    let p = &s.placements;
    let pc = &cfg.placement;
    let (mut here, mut tour) = (p.spawn.node, 0.0);
    let mut left: Vec<u32> = p.recorders.iter().map(|r| r.node).collect();
    for &n in left.iter().chain([&here]) {
        if way(n, p.extraction.node) > pc.buoy_max_path_m + 0.1 {
            return Err(format!("the buoy is {} m off", way(n, p.extraction.node)));
        }
    }
    while let Some(k) =
        (0..left.len()).min_by(|&a, &b| way(here, left[a]).total_cmp(&way(here, left[b])))
    {
        let next = left.remove(k);
        tour += way(here, next);
        here = next;
    }
    tour += way(here, p.extraction.node);
    if tour > pc.contract_max_path_m + 0.1 {
        return Err(format!("the contract is {tour} m"));
    }
    Ok(())
}

#[test]
fn accepted_sectors_satisfy_every_placement_and_material_rule() {
    // Placement and materials only: the readability check (P4-07) has its
    // own tests and would reject a few more seeds.
    let mut cfg = GenConfig::default();
    cfg.readability.enabled = false;
    // Nor the threat dial's rejections (`threat.rs`): whatever placement it
    // keeps must satisfy the rules.
    cfg.threat.reject = false;
    let n = sweep_seeds();
    let mut accepted = 0u64;
    let mut loops = 0u32;
    let mut pairs = 0u32;
    let mut level = 0u32;
    // Per material (silt, vent, metal, rock): smallest and largest fraction.
    let mut spread = [(f32::INFINITY, 0.0f32); 4];
    for seed in 0..n {
        let s = match generate(Seed(seed), 0, &cfg) {
            Ok(s) => s,
            Err(
                e @ (GenError::RecorderPlacement
                | GenError::RecorderDepth
                | GenError::PatrolObjectives
                | GenError::LongContract
                | GenError::HiddenSite
                | GenError::ListenerPatrol { .. }
                | GenError::LatcherTerritory
                | GenError::ExtractionPlacement
                | GenError::MaterialProportion { .. }),
            ) => {
                println!("seed {seed}: rejected: {e}");
                continue;
            }
            Err(e) => panic!("seed {seed}: earlier stage failed: {e}"),
        };
        accepted += 1;
        check_materials(&s, &cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        check_placements(&s, &cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        check_nav(&s, &cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        loops += u32::from(s.metrics.placement.patrol_is_loop);
        pairs += u32::from(s.metrics.placement.patrol_chambers == 2);
        level += u32::from(!s.metrics.placement.patrol_has_chimney);
        let m = &s.metrics.materials;
        for (k, cells) in [m.silt_cells, m.vent_cells, m.metal_cells, m.rock_cells()]
            .into_iter()
            .enumerate()
        {
            let f = m.fraction(cells);
            spread[k] = (spread[k].0.min(f), spread[k].1.max(f));
        }
    }
    println!("material fractions (silt, vent, metal, rock), min..max: {spread:?}");
    println!(
        "{accepted} of {n} seeds accepted ({:.1} %); Listener patrols: {loops} loops, {pairs} chamber pairs, {level} without a chimney",
        100.0 * accepted as f64 / n as f64
    );
    // The phase's 70 % target (P4-07 rejects next to nothing now). The
    // gate's 12 seeds are too few for it (7 accepted): they must keep half.
    let bar = if n >= 100 { 70 } else { 50 };
    assert!(
        accepted * 100 >= n * bar,
        "only {accepted} of {n} seeds accepted"
    );
}

#[test]
fn generation_is_deterministic_and_thread_count_free() {
    let cfg = GenConfig::default();
    let run = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("thread pool")
            .install(|| generate(Seed(2), 0, &cfg).expect("seed 2 generates"))
    };
    let (one, many, again) = (run(1), run(6), run(6));
    assert_eq!(
        one, many,
        "volume, placements or nav differ with the thread count"
    );
    assert_eq!(many, again);
    assert_eq!(one.content_hash(), many.content_hash());
    assert!(!one.placements.recorders.is_empty());
}

#[test]
fn placements_follow_the_config() {
    // Asking for more spacing than any sector has rejects the seed.
    let mut cfg = GenConfig::default();
    cfg.placement.recorder_min_path_m = 5000.0;
    assert!(matches!(
        generate(Seed(2), 0, &cfg),
        Err(GenError::RecorderPlacement)
    ));
    // No chamber can hold a recorder far enough above the depth rating.
    let mut cfg = GenConfig::default();
    cfg.placement.recorder_rating_margin_m = 500.0;
    assert!(matches!(
        generate(Seed(2), 0, &cfg),
        Err(GenError::RecorderDepth)
    ));
    // Every recorder chamber off the patrol: met, or the seed is rejected.
    let mut cfg = GenConfig::default();
    cfg.readability.enabled = false;
    cfg.threat.reject = false;
    cfg.placement.patrol_quiet_recorders = 3;
    let mut met = 0;
    for seed in 0..6 {
        match generate(Seed(seed), 0, &cfg) {
            Ok(s) => {
                met += 1;
                check_placements(&s, &cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
                assert_eq!(s.metrics.placement.quiet_recorders, 3);
            }
            Err(
                GenError::PatrolObjectives
                | GenError::RecorderDepth
                | GenError::LongContract
                | GenError::HiddenSite,
            ) => {}
            Err(e) => panic!("seed {seed}: {e}"),
        }
    }
    assert!(met > 0, "no seed of 0..6 keeps every recorder quiet");
    // Swarms (P6-12): none asked for, none placed; the rest is unchanged
    // (they draw nothing).
    let mut cfg = GenConfig::default();
    cfg.placement.prey_swarms = 0;
    let none = generate(Seed(2), 0, &cfg).expect("seed 2");
    let some = generate(Seed(2), 0, &GenConfig::default()).expect("seed 2");
    assert!(none.placements.swarms.is_empty());
    assert!(!some.placements.swarms.is_empty());
    assert_eq!(none.placements.creatures, some.placements.creatures);
    assert_eq!(none.placements.recorders, some.placements.recorders);
    check_placements(&none, &cfg).unwrap_or_else(|e| panic!("{e}"));
    // Without the pair and level fallbacks, a Listener needs three B8 chambers.
    let mut cfg = GenConfig::default();
    cfg.placement.patrol_chambers.min = 8;
    cfg.placement.patrol_chambers.max = 8;
    cfg.placement.patrol_pair_fallback = false;
    cfg.placement.patrol_level_fallback = false;
    assert!(matches!(
        generate(Seed(2), 0, &cfg),
        Err(GenError::ListenerPatrol { .. })
    ));
    // Impossible material ranges reject the seed.
    let mut cfg = GenConfig::default();
    cfg.materials.silt_fraction.min = 0.9;
    cfg.materials.silt_fraction.max = 1.0;
    assert!(matches!(
        generate(Seed(2), 0, &cfg),
        Err(GenError::MaterialProportion { material, .. }) if material == "silt"
    ));
}
