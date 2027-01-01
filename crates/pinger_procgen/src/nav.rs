//! The sector's navigation graph (P4-06): chamber nodes, passage waypoints
//! and the open water between them, with measured clearances.
//!
//! [`SectorNav`] is the generator's own, serialisable form. It converts to the
//! creatures' [`pinger_fauna::NavGraph`] with the same node ids and names
//! ([`SectorNav::nav_graph`], [`SectorNav::listener_nav_graph`]), so P4-10 can
//! hand it to the game and patrol lists (node names) stay valid (open
//! question Q86).
//!
//! # Nodes
//! * `chamber {i}` for every chamber, ids `0..chambers` in chamber order, at
//!   the chamber's centre (inside its protected core, so open water).
//! * One node per inner joint of every passage's carved centreline
//!   ([`PassagePath`](crate::PassagePath)), named `{tunnel|chimney} {from}-{to} #{k}`
//!   (`k` from 1, from the `from` end). A path without inner joints gets its
//!   midpoint.
//!
//! * One node per joint of every spur ([`Spur`](crate::Spur)) after its root,
//!   named `spur {i} #{k}`; the last is its blind end. Spur `i` counts as
//!   passage `passages + i` in [`NavPoint::passage`] and [`NavLink::passage`].
//!
//! * Three per cleft ([`Cleft`](crate::Cleft)), `cleft {i} #0` on the route,
//!   `#1` at its bend and `#2` at its blind end. Cleft `i` counts as passage
//!   `passages + spurs + i`.
//!
//! Each node's depth band is the open water straight above and below it,
//! measured in the carved volume.
//!
//! # Links
//! Chamber centre → first joint and last joint → chamber centre are
//! [`LinkKind::Chamber`]; joint → joint takes the passage's kind. Every link
//! of a squeeze or a cleft is a [`LinkKind::Squeeze`]. Every link
//! records its passage, its length, the thermocline planes between its ends
//! and its **clearance**: the narrowest open run, vertical or horizontal
//! across it, measured every [`CLEARANCE_STEP_M`] along it.
//!
//! The **Listener's graph** leaves out every tunnel that crosses a
//! thermocline, as `test_sector_nav` leaves out the ramp: the Listener changes
//! layer only through chimneys. It also leaves out the squeezes, the spurs
//! (Q315) and the clefts (Q353), which it does not fit into. The chambers
//! stay connected without the squeezes.

use glam::Vec3;
use pinger_core::{DensityField, StableHasher, TrenchPos};
use pinger_fauna::{DepthBand, EdgeKind, NavGraph, NodeId, nav::NodeKind};
use pinger_trench::Thermocline;
use serde::{Deserialize, Serialize};

use crate::carve::{CLEARANCE_STEP_M, Carving, PassagePath, path_clearance};
use crate::graph::{MacroGraph, PassageKind, PassageWidth};
use crate::spurs::SpurRoot;

/// Longest vertical march when measuring a node's band, metres.
const BAND_LIMIT_M: f32 = 250.0;
/// Step of that march, metres.
const BAND_STEP_M: f32 = 0.25;

/// A node of [`SectorNav`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NavPoint {
    /// Unique name (see the [module docs](self)).
    pub name: String,
    /// Where it is, metres.
    pub pos: TrenchPos,
    /// Shallowest open depth straight above it, metres.
    pub top_m: f32,
    /// Deepest open depth straight below it, metres.
    pub bottom_m: f32,
    /// The chamber it is the centre of.
    pub chamber: Option<usize>,
    /// The passage it is a joint of.
    pub passage: Option<usize>,
    /// It is in a cleft (Q353), or where one leaves the route.
    #[serde(default)]
    pub cleft: bool,
}

/// What a [`NavLink`] runs through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkKind {
    /// Open water inside a chamber (centre to a passage's first joint).
    Chamber,
    /// Along a mostly horizontal passage.
    Tunnel,
    /// Along a mostly vertical passage.
    Chimney,
    /// Any link of a passage the Listener does not fit (Q315). Paths prefer
    /// the way round ([`pinger_fauna::nav::SQUEEZE_COST`]), so Moss sends
    /// nobody into one without need.
    Squeeze,
}

/// An undirected link of [`SectorNav`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NavLink {
    /// One end (node index).
    pub a: u32,
    /// The other end.
    pub b: u32,
    /// What it runs through.
    pub kind: LinkKind,
    /// The passage it belongs to (chamber links: the passage they lead into).
    pub passage: usize,
    /// Straight-line length, metres.
    pub length_m: f32,
    /// Narrowest open run (vertical, or horizontal across it), metres.
    pub clearance_m: f32,
    /// Thermocline planes between its ends.
    pub thermocline_crossings: u32,
}

/// The navigation graph of a generated sector. See the [module docs](self).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SectorNav {
    /// The sector's thermoclines (for the nodes' layers).
    pub thermoclines: Vec<Thermocline>,
    /// Chamber centres first (node `i` is chamber `i`), then passage joints.
    pub nodes: Vec<NavPoint>,
    /// Links, passage by passage.
    pub links: Vec<NavLink>,
    /// Passages the Listener's graph leaves out (tunnels across a
    /// thermocline, squeezes, spurs, clefts), ascending.
    pub listener_excluded: Vec<usize>,
}

impl SectorNav {
    /// The node at chamber `i`'s centre.
    pub fn chamber_node(&self, chamber: usize) -> u32 {
        chamber as u32
    }

    /// The node named `name`.
    pub fn find(&self, name: &str) -> Option<u32> {
        self.nodes
            .iter()
            .position(|n| n.name == name)
            .map(|i| i as u32)
    }

    /// The node nearest `p` (3D; lowest index on a tie), the clefts' left out.
    pub fn nearest(&self, p: TrenchPos) -> u32 {
        let mut best = (f32::INFINITY, 0u32);
        for (i, n) in self.nodes.iter().enumerate().filter(|(_, n)| !n.cleft) {
            let d = to_vec(n.pos).distance_squared(to_vec(p));
            if d < best.0 {
                best = (d, i as u32);
            }
        }
        best.1
    }

    /// The node of passage `passage`, its two rooms included, nearest `p`.
    fn nearest_on(&self, passage: usize, p: TrenchPos, graph: &MacroGraph) -> u32 {
        let ends = [graph.passages[passage].from, graph.passages[passage].to];
        let mut best = (f32::INFINITY, 0u32);
        for (i, n) in self.nodes.iter().enumerate() {
            let on = n.passage == Some(passage) || n.chamber.is_some_and(|c| ends.contains(&c));
            let d = to_vec(n.pos).distance_squared(to_vec(p));
            if on && d < best.0 {
                best = (d, i as u32);
            }
        }
        best.1
    }

    /// The joint nearest the middle (by length) of passage `passage`'s path.
    pub fn passage_mid(&self, passage: usize) -> Option<u32> {
        let joints: Vec<u32> = (0..self.nodes.len() as u32)
            .filter(|&i| self.nodes[i as usize].passage == Some(passage))
            .collect();
        joints.get(joints.len() / 2).copied()
    }

    /// The creatures' graph over every link.
    pub fn nav_graph(&self) -> NavGraph {
        self.to_nav_graph(|_| true)
    }

    /// The Listener's graph: without the tunnels that cross a thermocline.
    pub fn listener_nav_graph(&self) -> NavGraph {
        self.to_nav_graph(|l| !self.listener_excluded.contains(&l.passage))
    }

    fn to_nav_graph(&self, keep: impl Fn(&NavLink) -> bool) -> NavGraph {
        let mut g = NavGraph::new(&self.thermoclines);
        for n in &self.nodes {
            let kind = if n.chamber.is_some() {
                NodeKind::Chamber
            } else if n.cleft {
                NodeKind::Cleft
            } else {
                NodeKind::Passage
            };
            g.add_node(
                n.name.clone(),
                n.pos,
                DepthBand::new(n.top_m, n.bottom_m),
                kind,
            );
        }
        for l in self.links.iter().filter(|l| keep(l)) {
            let kind = match l.kind {
                LinkKind::Chamber => EdgeKind::Chamber,
                LinkKind::Tunnel => EdgeKind::Tunnel,
                LinkKind::Chimney => EdgeKind::Chimney,
                LinkKind::Squeeze => EdgeKind::Squeeze,
            };
            g.add_edge(NodeId(l.a), NodeId(l.b), kind)
                .expect("generated links join distinct, existing nodes once");
        }
        g
    }

    /// Shortest path length between two nodes over every link, metres.
    pub fn path_length_m(&self, graph: &NavGraph, a: u32, b: u32) -> Option<f32> {
        graph.path(NodeId(a), NodeId(b)).map(|p| p.length_m)
    }

    /// The link between nodes `a` and `b`, measured in the carved volume.
    fn link(
        &self,
        field: &impl DensityField,
        thermoclines: &[Thermocline],
        a: u32,
        b: u32,
        kind: LinkKind,
        passage: usize,
    ) -> NavLink {
        let (pa, pb) = (self.nodes[a as usize].pos, self.nodes[b as usize].pos);
        let segment = PassagePath {
            passage,
            points: vec![pa, pb],
            radii_m: vec![0.0, 0.0],
        };
        let c = path_clearance(field, &segment, CLEARANCE_STEP_M);
        NavLink {
            a,
            b,
            kind,
            passage,
            length_m: to_vec(pa).distance(to_vec(pb)),
            clearance_m: c.vertical_m.min(c.horizontal_m),
            thermocline_crossings: thermoclines
                .iter()
                .filter(|t| t.separates(pa.z, pb.z))
                .count() as u32,
        }
    }

    pub(crate) fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.nodes.len() as u64)
            .write_u64(self.links.len() as u64);
        for n in &self.nodes {
            h.write_f32(n.pos.x)
                .write_f32(n.pos.y)
                .write_f32(n.pos.z)
                .write_f32(n.top_m)
                .write_f32(n.bottom_m);
        }
        for l in &self.links {
            h.write_u64(u64::from(l.a))
                .write_u64(u64::from(l.b))
                .write_u64(l.passage as u64)
                .write_f32(l.clearance_m);
        }
        for &p in &self.listener_excluded {
            h.write_u64(p as u64);
        }
    }
}

/// Build the navigation graph from the macro graph, the carved centrelines
/// and the carved volume. See the [module docs](self).
pub fn build_nav(
    graph: &MacroGraph,
    carving: &Carving,
    field: &impl DensityField,
    thermoclines: &[Thermocline],
) -> SectorNav {
    let mut nav = SectorNav {
        thermoclines: thermoclines.to_vec(),
        ..SectorNav::default()
    };
    let point = |name: String, pos: TrenchPos, chamber, passage| {
        let (top_m, bottom_m) = open_band(field, pos);
        NavPoint {
            name,
            pos,
            top_m,
            bottom_m,
            chamber,
            passage,
            cleft: false,
        }
    };
    for (i, c) in graph.chambers.iter().enumerate() {
        nav.nodes
            .push(point(format!("chamber {i}"), c.centre, Some(i), None));
    }
    for path in &carving.paths {
        let p = &graph.passages[path.passage];
        let kind = match p.kind {
            PassageKind::Tunnel => LinkKind::Tunnel,
            PassageKind::Chimney => LinkKind::Chimney,
        };
        let label = match p.kind {
            PassageKind::Tunnel => "tunnel",
            PassageKind::Chimney => "chimney",
        };
        let points = &path.points;
        let mut inner: Vec<TrenchPos> = points[1..points.len() - 1].to_vec();
        if inner.is_empty() {
            let (a, b) = (to_vec(points[0]), to_vec(points[points.len() - 1]));
            inner.push(from_vec(a.lerp(b, 0.5)));
        }
        let first = nav.nodes.len() as u32;
        for (k, &pos) in inner.iter().enumerate() {
            nav.nodes.push(point(
                format!("{label} {}-{} #{}", p.from, p.to, k + 1),
                pos,
                None,
                Some(path.passage),
            ));
        }
        let mut chain = vec![(p.from as u32, LinkKind::Chamber)];
        chain.extend((0..inner.len() as u32).map(|k| (first + k, kind)));
        chain.push((p.to as u32, LinkKind::Chamber));
        for (k, w) in chain.windows(2).enumerate() {
            let (a, b) = (w[0].0, w[1].0);
            // The first and last links run inside a chamber.
            let kind = if p.width == PassageWidth::Squeeze {
                LinkKind::Squeeze
            } else if k == 0 || k + 2 == chain.len() {
                LinkKind::Chamber
            } else {
                kind
            };
            let link = nav.link(field, thermoclines, a, b, kind, path.passage);
            nav.links.push(link);
        }
        let crosses = path
            .points
            .windows(2)
            .any(|w| thermoclines.iter().any(|t| t.separates(w[0].z, w[1].z)));
        if (p.kind == PassageKind::Tunnel && crosses) || p.width == PassageWidth::Squeeze {
            nav.listener_excluded.push(path.passage);
        }
    }
    for (i, spur) in carving.spurs.iter().enumerate() {
        let passage = graph.passages.len() + i;
        let mut last = match spur.root {
            SpurRoot::Chamber(c) => c as u32,
            SpurRoot::Passage { passage, joint } => {
                let at = carving.paths[passage].points[joint];
                nav.nearest(at)
            }
        };
        for (k, &pos) in spur.points.iter().enumerate().skip(1) {
            let node = nav.nodes.len() as u32;
            nav.nodes
                .push(point(format!("spur {i} #{k}"), pos, None, Some(passage)));
            let kind = match spur.root {
                SpurRoot::Chamber(_) if k == 1 => LinkKind::Chamber,
                _ => LinkKind::Tunnel,
            };
            let link = nav.link(field, thermoclines, last, node, kind, passage);
            nav.links.push(link);
            last = node;
        }
        nav.listener_excluded.push(passage);
    }
    for (i, cleft) in carving.clefts.iter().enumerate() {
        let passage = graph.passages.len() + carving.spurs.len() + i;
        let mut last = nav.nearest_on(cleft.passage, cleft.root, graph);
        for (k, &pos) in [cleft.root, cleft.elbow, cleft.end].iter().enumerate() {
            let node = nav.nodes.len() as u32;
            nav.nodes.push(NavPoint {
                cleft: true,
                ..point(format!("cleft {i} #{k}"), pos, None, Some(passage))
            });
            let link = nav.link(field, thermoclines, last, node, LinkKind::Squeeze, passage);
            nav.links.push(link);
            last = node;
        }
        nav.listener_excluded.push(passage);
    }
    nav
}

/// Rock on the way from a site to the node it is reached by allowed,
/// metres: a recorder lies on the floor, so the last metre may touch it.
const SITE_ROCK_SLACK_M: f32 = 1.0;

/// Whether every recorder and the buoy has open water (within
/// [`SITE_ROCK_SLACK_M`]) on the straight line to the node of the sub's
/// graph nearest it, the node every route to it ends at (Q315).
pub fn sites_in_sight(
    nav: &SectorNav,
    field: &impl DensityField,
    placements: &crate::Placements,
) -> bool {
    let graph = nav.nav_graph();
    std::iter::once(&placements.extraction)
        .chain(&placements.recorders)
        .all(|site| {
            let Some(node) = graph.nearest(site.at).and_then(|id| graph.node(id)) else {
                return true;
            };
            rock_on_line_m(field, node.pos, site.at) <= SITE_ROCK_SLACK_M
        })
}

/// Metres of the straight line `a` → `b` inside rock, sampled every half metre.
fn rock_on_line_m(field: &impl DensityField, a: TrenchPos, b: TrenchPos) -> f32 {
    let length = pinger_fauna::nav::distance(a, b);
    let steps = (length / 0.5).ceil().max(1.0) as u32;
    let solid = (0..=steps)
        .filter(|&i| {
            let t = i as f32 / steps as f32;
            field.is_solid(TrenchPos::new(
                a.x + (b.x - a.x) * t,
                a.y + (b.y - a.y) * t,
                a.z + (b.z - a.z) * t,
            ))
        })
        .count();
    solid as f32 * length / steps as f32
}

/// The open water straight above and below `p`: (shallowest, deepest).
/// A point inside rock gets its own depth twice.
pub fn open_band(field: &impl DensityField, p: TrenchPos) -> (f32, f32) {
    if field.is_solid(p) {
        return (p.z, p.z);
    }
    let reach = |dir: f32| {
        let mut t = 0.0;
        while t < BAND_LIMIT_M
            && !field.is_solid(TrenchPos::new(p.x, p.y, p.z + dir * (t + BAND_STEP_M)))
        {
            t += BAND_STEP_M;
        }
        t
    };
    (p.z - reach(-1.0), p.z + reach(1.0))
}

fn to_vec(p: TrenchPos) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn from_vec(v: Vec3) -> TrenchPos {
    TrenchPos::new(v.x, v.y, v.z)
}
