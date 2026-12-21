//! The macro graph (P4-02): chambers joined by tunnels and chimneys, with
//! guaranteed loops.
//!
//! # Layout
//! Chambers are vertical ellipsoids (horizontal radius, half height) placed in
//! the band by Poisson-disc rejection sampling (dart throwing): a candidate is
//! kept only if it leaves `min_rock_horizontal_m` of rock beside, or
//! `min_rock_vertical_m` above or below, every chamber placed so far. The
//! order is fixed, so indices mean something:
//!
//! 1. **Entry** (index 0, [`MacroGraph::entry`]): its centre
//!    `entry_centre_below_top_m` below the band top (clamped so it fits).
//! 2. **A stacked pair per thermocline slot**: an upper chamber above the slot
//!    and a lower one below it, offset horizontally by less than their radii,
//!    joined by a vertical chimney shaft that spans the whole slot (open
//!    question Q75). So every thermocline P4-05 may place is crossed by a
//!    chimney, whatever depth it picks inside the slot.
//! 3. **Fill**: random chambers until the drawn count is reached.
//!
//! No chamber's middle third may overlap a thermocline slot (P4-05: the
//! thermocline drop is a deliberate move, never mid-chamber).
//!
//! # Passages
//! 1. The thermocline chimneys above.
//! 2. The **relative neighbourhood graph** of the chamber centres (3D
//!    distance): `i`–`j` unless some `k` is closer to both. It contains the
//!    minimum spanning tree, so the graph is connected.
//! 3. **Bridge covering**: while a passage is a bridge, add the cheapest
//!    passage between the two sides it separates. Adding edges never creates
//!    a bridge, so this ends with a 2-edge-connected graph: every chamber lies
//!    on a cycle (flanking and escape routes).
//! 4. **Extra loops**: `extra_loops` more passages, each drawn among the
//!    `extra_loop_choices` cheapest that cut through no chamber, are no longer
//!    than `max_length_m` and keep both ends under `max_degree`.
//! 5. **Widths** (Q315): every tunnel is drawn as a squeeze, an ordinary
//!    tunnel or a gallery. The chambers stay connected without the squeezes.
//!
//! The graph has no dead ends, so no recorder ever has only one way out. The
//! wrong turns are blind side passages added while carving
//! ([`spurs`](crate::spurs)).
//!
//! A passage's cost is its length plus `avoid_penalty_m` per chamber its
//! centreline cuts through and once more if it exceeds `max_length_m`.
//!
//! The geometry of a passage between two chambers (Q74): if one lies wholly
//! above the other and their footprints overlap enough for a shaft
//! (`2 x (chimney_radius_m.max + chimney_wall_m)` along the line between the
//! centres), a **vertical shaft** from the upper centre's depth to the lower
//! one's, in the middle of the overlap. Otherwise a capsule from centre to
//! centre. Either way the passage is a [`PassageKind::Chimney`] when it drops
//! more than it runs (the same rule as `pinger_fauna`'s `EdgeKind`), else a
//! [`PassageKind::Tunnel`], and its radius is drawn from that kind's range.
//!
//! # Determinism
//! One [`ChaCha8Rng`] from the stage seed, drawn in a fixed order; candidate
//! lists are sorted by `(cost, i, j)` with `f32::total_cmp`; no hash maps.

use glam::{Vec2, Vec3};
use petgraph::graph::{NodeIndex, UnGraph};
use petgraph::visit::EdgeRef;
use pinger_core::{Seed, StableHasher, TrenchPos};
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use crate::config::{GenConfig, Span, ThermoclineSlot};
use crate::output::GenError;

/// What kind of room a chamber is (Q315): how carving shapes it inside its
/// radius and height.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum Room {
    /// A rounded cavern with alcoves.
    #[default]
    Cavern,
    /// A long cleft: `radius_m` is its half length.
    Rift {
        /// Horizontal unit vector along its length.
        axis: Vec2,
        /// Half width, as a fraction of the half length.
        aspect: f32,
    },
    /// Wide, under a low roof.
    Low,
    /// Big, with rock pillars standing in it.
    Hall,
}

/// A chamber: a vertical ellipsoid of open water.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Chamber {
    /// Centre, metres (depth positive down).
    pub centre: TrenchPos,
    /// Horizontal radius, metres.
    pub radius_m: f32,
    /// Half the open height, metres.
    pub half_height_m: f32,
    /// What kind of room it is.
    #[serde(default)]
    pub room: Room,
}

impl Chamber {
    /// Depth of the ceiling, metres.
    pub fn top_m(&self) -> f32 {
        self.centre.z - self.half_height_m
    }

    /// Depth of the floor, metres.
    pub fn bottom_m(&self) -> f32 {
        self.centre.z + self.half_height_m
    }

    /// The middle third of its height, where no thermocline may lie.
    pub fn middle_third(&self) -> Span<f32> {
        let third = self.half_height_m / 3.0;
        Span::new(self.centre.z - third, self.centre.z + third)
    }

    fn horizontal_distance(&self, other: &Chamber) -> f32 {
        self.centre.xy().distance(other.centre.xy())
    }

    /// Rock between the two height ranges, metres (negative if they overlap).
    fn vertical_gap(&self, other: &Chamber) -> f32 {
        (other.top_m() - self.bottom_m()).max(self.top_m() - other.bottom_m())
    }

    fn separated(&self, other: &Chamber, rock_h: f32, rock_v: f32) -> bool {
        self.horizontal_distance(other) >= self.radius_m + other.radius_m + rock_h
            || self.vertical_gap(other) >= rock_v
    }
}

/// Whether a passage runs mostly across or mostly down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PassageKind {
    /// Mostly horizontal: runs at least as far as it drops.
    Tunnel,
    /// Mostly vertical: drops more than it runs.
    Chimney,
}

/// How wide a passage is meant to feel (Q315).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PassageWidth {
    /// The sub fits; the Listener does not.
    Squeeze,
    /// An ordinary tunnel or chimney.
    #[default]
    Tunnel,
    /// A wide gallery.
    Gallery,
}

/// A passage between two chambers: a capsule of open water along `a`–`b`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Passage {
    /// Index of the chamber at `a`.
    pub from: usize,
    /// Index of the chamber at `b`.
    pub to: usize,
    /// Centreline end inside chamber `from`.
    pub a: TrenchPos,
    /// Centreline end inside chamber `to`.
    pub b: TrenchPos,
    /// Capsule radius, metres.
    pub radius_m: f32,
    /// Tunnel or chimney.
    pub kind: PassageKind,
    /// Squeeze, ordinary or gallery.
    #[serde(default)]
    pub width: PassageWidth,
}

impl Passage {
    /// The open width carving guarantees along it, metres.
    pub fn guaranteed_clearance_m(&self, cfg: &GenConfig) -> f32 {
        match self.width {
            PassageWidth::Squeeze => cfg.passages.squeeze_clearance_m,
            PassageWidth::Tunnel | PassageWidth::Gallery => cfg.passages.min_clearance_m,
        }
    }

    /// Centreline length, metres.
    pub fn length_m(&self) -> f32 {
        to_vec(self.a).distance(to_vec(self.b))
    }

    /// Depth change along it, metres (unsigned).
    pub fn drop_m(&self) -> f32 {
        (self.b.z - self.a.z).abs()
    }

    /// Horizontal run, metres.
    pub fn run_m(&self) -> f32 {
        self.a.xy().distance(self.b.xy())
    }

    /// Open width (twice the radius), metres.
    pub fn clearance_m(&self) -> f32 {
        2.0 * self.radius_m
    }

    /// Shallowest and deepest centreline depth, metres.
    pub fn depth_span(&self) -> Span<f32> {
        Span::new(self.a.z.min(self.b.z), self.a.z.max(self.b.z))
    }

    /// Whether the centreline crosses the horizontal plane at `depth_m`.
    pub fn crosses(&self, depth_m: f32) -> bool {
        let s = self.depth_span();
        s.min < depth_m && depth_m < s.max
    }

    /// Whether this is a chimney that crosses every depth of `slot`.
    pub fn spans_slot(&self, slot: &ThermoclineSlot) -> bool {
        let s = self.depth_span();
        self.kind == PassageKind::Chimney && s.min < slot.depth_m.min && slot.depth_m.max < s.max
    }
}

/// The macro graph: chambers (nodes) and passages (edges).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroGraph {
    /// Index of the chamber the dive starts in, near the top of the band.
    pub entry: usize,
    /// Chambers; see the [module docs](self) for the order.
    pub chambers: Vec<Chamber>,
    /// Passages, in the order they were added; `from != to`, no duplicates.
    pub passages: Vec<Passage>,
}

impl MacroGraph {
    /// The graph as a petgraph `UnGraph`: node `i` is chamber `i`, edge `j`
    /// is passage `j`.
    pub fn to_petgraph(&self) -> UnGraph<(), ()> {
        let mut g = UnGraph::with_capacity(self.chambers.len(), self.passages.len());
        for _ in &self.chambers {
            g.add_node(());
        }
        for p in &self.passages {
            g.add_edge(NodeIndex::new(p.from), NodeIndex::new(p.to), ());
        }
        g
    }

    /// Number of connected components.
    pub fn component_count(&self) -> usize {
        petgraph::algo::connected_components(&self.to_petgraph())
    }

    /// Whether every chamber can reach every other.
    pub fn is_connected(&self) -> bool {
        self.component_count() <= 1
    }

    /// Indices of the passages that are bridges, ascending.
    pub fn bridges(&self) -> Vec<usize> {
        let g = self.to_petgraph();
        let mut out: Vec<usize> = petgraph::algo::bridges::bridges(&g)
            .map(|e| e.id().index())
            .collect();
        out.sort_unstable();
        out
    }

    /// Number of passages at chamber `i`.
    pub fn degree(&self, i: usize) -> usize {
        self.passages
            .iter()
            .filter(|p| p.from == i || p.to == i)
            .count()
    }

    /// Whether chambers `i` and `j` are joined directly.
    pub fn joined(&self, i: usize, j: usize) -> bool {
        self.passages
            .iter()
            .any(|p| (p.from == i && p.to == j) || (p.from == j && p.to == i))
    }

    /// The chimneys that cross the plane at `depth_m`.
    pub fn chimneys_across(&self, depth_m: f32) -> impl Iterator<Item = &Passage> {
        self.passages
            .iter()
            .filter(move |p| p.kind == PassageKind::Chimney && p.crosses(depth_m))
    }

    /// Feed everything into a stable hash (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.entry as u64)
            .write_u64(self.chambers.len() as u64);
        for c in &self.chambers {
            write_pos(h, c.centre);
            h.write_f32(c.radius_m).write_f32(c.half_height_m);
            match c.room {
                Room::Cavern => h.write_u64(0),
                Room::Rift { axis, aspect } => h
                    .write_u64(1)
                    .write_f32(axis.x)
                    .write_f32(axis.y)
                    .write_f32(aspect),
                Room::Low => h.write_u64(2),
                Room::Hall => h.write_u64(3),
            };
        }
        h.write_u64(self.passages.len() as u64);
        for p in &self.passages {
            h.write_u64(p.from as u64).write_u64(p.to as u64);
            write_pos(h, p.a);
            write_pos(h, p.b);
            h.write_f32(p.radius_m)
                .write_bool(p.kind == PassageKind::Chimney)
                .write_u64(p.width as u64);
        }
    }

    /// Whether every chamber can reach every other without a squeeze.
    pub fn is_connected_without_squeezes(&self) -> bool {
        self.reach(0, |k| self.passages[k].width == PassageWidth::Squeeze)
            .iter()
            .all(|&r| r)
    }

    /// Chambers reachable from `start` without using passage `skip`.
    fn side_of(&self, start: usize, skip: usize) -> Vec<bool> {
        self.reach(start, |k| k == skip)
    }

    /// Chambers reachable from `start` without the passages `closed` picks.
    fn reach(&self, start: usize, closed: impl Fn(usize) -> bool) -> Vec<bool> {
        let mut seen = vec![false; self.chambers.len()];
        seen[start] = true;
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            for (k, p) in self.passages.iter().enumerate() {
                if closed(k) {
                    continue;
                }
                let next = if p.from == i {
                    p.to
                } else if p.to == i {
                    p.from
                } else {
                    continue;
                };
                if !seen[next] {
                    seen[next] = true;
                    stack.push(next);
                }
            }
        }
        seen
    }
}

fn write_pos(h: &mut StableHasher, p: TrenchPos) {
    h.write_f32(p.x).write_f32(p.y).write_f32(p.z);
}

fn to_vec(p: TrenchPos) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// Build the macro graph for one sector from its `"graph"` stage seed.
pub fn build_graph(seed: Seed, cfg: &GenConfig) -> Result<MacroGraph, GenError> {
    cfg.validate()?;
    let mut draw = Draw::new(seed);
    let (chambers, shafts) = place_chambers(&mut draw, cfg)?;
    let mut graph = MacroGraph {
        entry: 0,
        chambers,
        passages: Vec::new(),
    };
    let builder = Builder { cfg };

    // 1. The thermocline chimneys.
    for s in &shafts {
        let (upper, lower) = (&graph.chambers[s.upper], &graph.chambers[s.lower]);
        graph.passages.push(Passage {
            from: s.upper,
            to: s.lower,
            a: TrenchPos::new(s.xy.x, s.xy.y, upper.centre.z),
            b: TrenchPos::new(s.xy.x, s.xy.y, lower.centre.z),
            radius_m: s.radius_m,
            kind: PassageKind::Chimney,
            width: PassageWidth::Tunnel,
        });
    }

    // 2. The relative neighbourhood graph.
    let n = graph.chambers.len();
    let centre = |i: usize| to_vec(graph.chambers[i].centre);
    let mut rng_edges = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            let d = centre(i).distance(centre(j));
            let blocked = (0..n).any(|k| {
                k != i
                    && k != j
                    && centre(i)
                        .distance(centre(k))
                        .max(centre(j).distance(centre(k)))
                        < d
            });
            if !blocked {
                rng_edges.push((i, j));
            }
        }
    }
    for (i, j) in rng_edges {
        if !graph.joined(i, j) {
            let p = builder.passage(&graph.chambers, i, j, &mut draw);
            graph.passages.push(p);
        }
    }

    // 3. Cover every bridge with the cheapest passage across it.
    for _ in 0..n * n {
        let Some(&bridge) = graph.bridges().first() else {
            break;
        };
        let side = graph.side_of(graph.passages[bridge].from, bridge);
        let best = builder
            .candidates(&graph)
            .into_iter()
            .find(|c| side[c.i] != side[c.j]);
        let Some(best) = best else {
            break; // only possible with two chambers, which validate() refuses
        };
        let p = builder.passage(&graph.chambers, best.i, best.j, &mut draw);
        graph.passages.push(p);
    }

    // 4. Extra loops.
    let extra = draw.count(cfg.passages.extra_loops);
    let max_degree = cfg.passages.max_degree as usize;
    for _ in 0..extra {
        let pool: Vec<Candidate> = builder
            .candidates(&graph)
            .into_iter()
            .filter(|c| {
                c.cost < cfg.passages.avoid_penalty_m
                    && graph.degree(c.i) < max_degree
                    && graph.degree(c.j) < max_degree
            })
            .collect();
        if pool.is_empty() {
            break;
        }
        let pick = &pool[draw.index(
            pool.len()
                .min(cfg.passages.extra_loop_choices.max(1) as usize),
        )];
        let p = builder.passage(&graph.chambers, pick.i, pick.j, &mut draw);
        graph.passages.push(p);
    }

    // 5. Widths.
    draw_widths(&mut draw, cfg, &mut graph);
    Ok(graph)
}

/// Give every tunnel its width (Q315), in passage order. A drawn squeeze that
/// would leave some chamber reachable only through squeezes stays an ordinary
/// tunnel, so the Listener can get everywhere and nothing it cannot enter is
/// ever the only way.
fn draw_widths(draw: &mut Draw, cfg: &GenConfig, graph: &mut MacroGraph) {
    let p = &cfg.passages;
    let w = &p.widths;
    for k in 0..graph.passages.len() {
        if graph.passages[k].kind != PassageKind::Tunnel {
            continue;
        }
        let pick = draw.weighted(&[w.squeeze, w.tunnel, w.gallery]);
        let t = draw.unit();
        let at = |s: Span<f32>| s.min + (s.max - s.min) * t;
        let (width, radius_m) = match pick {
            0 => (PassageWidth::Squeeze, at(p.squeeze_radius_m)),
            2 => (PassageWidth::Gallery, at(p.gallery_radius_m)),
            _ => continue,
        };
        let before = graph.passages[k];
        graph.passages[k].width = width;
        graph.passages[k].radius_m = radius_m;
        if width == PassageWidth::Squeeze && !graph.is_connected_without_squeezes() {
            graph.passages[k] = before;
        }
    }
}

/// The deterministic random draws of a stage: one [`ChaCha8Rng`] drawn in a
/// fixed order.
pub(crate) struct Draw(pub(crate) ChaCha8Rng);

impl Draw {
    /// A stream for a stage seed.
    pub(crate) fn new(seed: Seed) -> Self {
        Self(ChaCha8Rng::seed_from_u64(seed.0))
    }

    /// Uniform in `[0, 1)`, 24 bits.
    pub(crate) fn unit(&mut self) -> f32 {
        (self.0.next_u32() >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Uniform in `[-1, 1)`.
    pub(crate) fn signed(&mut self) -> f32 {
        2.0 * self.unit() - 1.0
    }

    pub(crate) fn span(&mut self, s: Span<f32>) -> f32 {
        s.min + (s.max - s.min) * self.unit()
    }

    pub(crate) fn count(&mut self, s: Span<u32>) -> u32 {
        let width = u64::from(s.max - s.min) + 1;
        s.min + (self.0.next_u64() % width) as u32
    }

    pub(crate) fn index(&mut self, n: usize) -> usize {
        (self.0.next_u64() % n as u64) as usize
    }

    /// An index drawn by weight (weights >= 0, not all 0).
    pub(crate) fn weighted(&mut self, weights: &[f32]) -> usize {
        let mut left = self.unit() * weights.iter().sum::<f32>();
        for (i, &w) in weights.iter().enumerate() {
            if left < w {
                return i;
            }
            left -= w;
        }
        // Rounding ran past the end: the last one that can be drawn.
        weights.iter().rposition(|&w| w > 0.0).unwrap_or(0)
    }

    /// A random horizontal unit vector (rejection sampled, no trigonometry).
    pub(crate) fn direction(&mut self) -> Vec2 {
        loop {
            let v = Vec2::new(2.0 * self.unit() - 1.0, 2.0 * self.unit() - 1.0);
            let l2 = v.length_squared();
            if l2 > 1e-4 && l2 <= 1.0 {
                return v / l2.sqrt();
            }
        }
    }
}

/// A vertical shaft planned with its stacked chamber pair.
struct Shaft {
    upper: usize,
    lower: usize,
    xy: Vec2,
    radius_m: f32,
}

impl Shaft {
    fn clips(&self, chambers: &[Chamber], c: &Chamber, cfg: &GenConfig) -> bool {
        let (top, bottom) = (chambers[self.upper].centre.z, chambers[self.lower].centre.z);
        let rock_v = cfg.chambers.min_rock_vertical_m;
        c.centre.xy().distance(self.xy)
            < c.radius_m + self.radius_m + cfg.chambers.min_rock_horizontal_m
            && c.top_m() - rock_v < bottom
            && top < c.bottom_m() + rock_v
    }
}

/// The point of the footprint overlap of `upper` and `lower` that is
/// furthest inside both, along the line between their centres, and the
/// length of that overlap.
fn shaft_site(upper: &Chamber, lower: &Chamber) -> (Vec2, f32) {
    let delta = lower.centre.xy() - upper.centre.xy();
    let d = delta.length();
    let dir = if d > 1e-3 { delta / d } else { Vec2::X };
    let lo = (-upper.radius_m).max(d - lower.radius_m);
    let hi = upper.radius_m.min(d + lower.radius_m);
    (upper.centre.xy() + dir * (0.5 * (lo + hi)), hi - lo)
}

/// Draw a room: its kind and half height.
fn draw_room(draw: &mut Draw, cfg: &GenConfig) -> (Room, f32) {
    let c = &cfg.chambers;
    let m = &c.rooms;
    match draw.weighted(&[m.cavern, m.rift, m.low, m.hall]) {
        1 => {
            let room = Room::Rift {
                axis: draw.direction(),
                aspect: draw.span(c.rift_aspect),
            };
            (room, draw.span(c.rift_half_height_m))
        }
        2 => (Room::Low, draw.span(c.low_half_height_m)),
        3 => (Room::Hall, draw.span(c.hall_half_height_m)),
        _ => (Room::Cavern, draw.span(c.half_height_m)),
    }
}

fn place_chambers(
    draw: &mut Draw,
    cfg: &GenConfig,
) -> Result<(Vec<Chamber>, Vec<Shaft>), GenError> {
    let b = &cfg.band;
    let c = &cfg.chambers;
    let p = &cfg.passages;
    let target = draw.count(c.count);
    let z_lo = b.top_m + b.roof_margin_m;
    let z_hi = b.bottom_m() - b.roof_margin_m;
    let fits = |ch: &Chamber| {
        let x = ch.centre.x;
        let y = ch.centre.y;
        let m = ch.radius_m + b.side_margin_m;
        ch.top_m() >= z_lo
            && ch.bottom_m() <= z_hi
            && x >= m
            && x <= b.width_m() - m
            && y >= m
            && y <= b.height_m() - m
    };
    let clear_of_slots = |ch: &Chamber| {
        let mid = ch.middle_third();
        cfg.thermoclines
            .iter()
            .all(|t| mid.max < t.depth_m.min || t.depth_m.max < mid.min)
    };
    let random_xy = |draw: &mut Draw, r: f32| {
        let m = r + b.side_margin_m;
        Vec2::new(
            m + (b.width_m() - 2.0 * m) * draw.unit(),
            m + (b.height_m() - 2.0 * m) * draw.unit(),
        )
    };
    let separated_from = |all: &[Chamber], ch: &Chamber| {
        all.iter()
            .all(|o| o.separated(ch, c.min_rock_horizontal_m, c.min_rock_vertical_m))
    };

    let mut chambers: Vec<Chamber> = Vec::new();
    let mut shafts: Vec<Shaft> = Vec::new();

    // 1. The entry, near the top.
    let r = draw.span(c.radius_m);
    let (room, h) = draw_room(draw, cfg);
    let xy = random_xy(draw, r);
    let z = (b.top_m + draw.span(c.entry_centre_below_top_m)).max(z_lo + h);
    let entry = Chamber {
        centre: TrenchPos::new(xy.x, xy.y, z),
        radius_m: r,
        half_height_m: h,
        room,
    };
    if !(fits(&entry) && clear_of_slots(&entry)) {
        return Err(GenError::ChamberPlacement {
            placed: 0,
            wanted: c.count.min,
        });
    }
    chambers.push(entry);

    // 2. A stacked pair and its shaft per thermocline slot.
    for (slot_index, slot) in cfg.thermoclines.iter().enumerate() {
        let mut placed = false;
        for _ in 0..c.placement_attempts {
            let (r_u, (room_u, h_u)) = (draw.span(c.radius_m), draw_room(draw, cfg));
            let (r_l, (room_l, h_l)) = (draw.span(c.radius_m), draw_room(draw, cfg));
            let shaft_r = draw.span(p.chimney_radius_m);
            let rock = draw.span(p.chimney_rock_m);
            let mid = slot.depth_m.mid() + p.chimney_jitter_m * (2.0 * draw.unit() - 1.0);
            let reach = (r_u + r_l - 2.0 * (shaft_r + p.chimney_wall_m))
                .min(p.chimney_max_offset_m)
                .max(0.0);
            let offset = reach * draw.unit();
            let xy_u = random_xy(draw, r_u);
            let xy_l = xy_u + draw.direction() * offset;
            let upper = Chamber {
                centre: TrenchPos::new(xy_u.x, xy_u.y, mid - 0.5 * rock - h_u),
                radius_m: r_u,
                half_height_m: h_u,
                room: room_u,
            };
            let lower = Chamber {
                centre: TrenchPos::new(xy_l.x, xy_l.y, mid + 0.5 * rock + h_l),
                radius_m: r_l,
                half_height_m: h_l,
                room: room_l,
            };
            let spans = upper.middle_third().max < slot.depth_m.min
                && lower.middle_third().min > slot.depth_m.max;
            let ok = spans
                && [&upper, &lower].iter().all(|ch| {
                    fits(ch)
                        && clear_of_slots(ch)
                        && separated_from(&chambers, ch)
                        && !shafts.iter().any(|s| s.clips(&chambers, ch, cfg))
                });
            if !ok {
                continue;
            }
            let (xy, _) = shaft_site(&upper, &lower);
            let at = chambers.len();
            chambers.push(upper);
            chambers.push(lower);
            shafts.push(Shaft {
                upper: at,
                lower: at + 1,
                xy,
                radius_m: shaft_r,
            });
            placed = true;
            break;
        }
        if !placed {
            return Err(GenError::ChimneyPlacement { slot: slot_index });
        }
    }

    // 3. Fill.
    for _ in 0..c.placement_attempts {
        if chambers.len() >= target as usize {
            break;
        }
        let r = draw.span(c.radius_m);
        let (room, h) = draw_room(draw, cfg);
        let xy = random_xy(draw, r);
        let z = z_lo + h + (z_hi - z_lo - 2.0 * h) * draw.unit();
        let ch = Chamber {
            centre: TrenchPos::new(xy.x, xy.y, z),
            radius_m: r,
            half_height_m: h,
            room,
        };
        if fits(&ch)
            && clear_of_slots(&ch)
            && separated_from(&chambers, &ch)
            && !shafts.iter().any(|s| s.clips(&chambers, &ch, cfg))
        {
            chambers.push(ch);
        }
    }
    if (chambers.len() as u32) < c.count.min {
        return Err(GenError::ChamberPlacement {
            placed: chambers.len() as u32,
            wanted: c.count.min,
        });
    }
    Ok((chambers, shafts))
}

/// A possible passage between chambers `i < j`.
struct Candidate {
    i: usize,
    j: usize,
    cost: f32,
}

/// Passage geometry and cost for one config.
struct Builder<'a> {
    cfg: &'a GenConfig,
}

impl Builder<'_> {
    /// Centreline ends and kind of a passage between `i` and `j`, `from` first.
    fn geometry(
        &self,
        chambers: &[Chamber],
        i: usize,
        j: usize,
    ) -> (usize, usize, TrenchPos, TrenchPos, PassageKind) {
        let p = &self.cfg.passages;
        let (u, l) = if chambers[i].centre.z <= chambers[j].centre.z {
            (i, j)
        } else {
            (j, i)
        };
        let (upper, lower) = (&chambers[u], &chambers[l]);
        let (xy, overlap) = shaft_site(upper, lower);
        if upper.vertical_gap(lower) >= 0.0
            && overlap >= 2.0 * (p.chimney_radius_m.max + p.chimney_wall_m)
        {
            return (
                u,
                l,
                TrenchPos::new(xy.x, xy.y, upper.centre.z),
                TrenchPos::new(xy.x, xy.y, lower.centre.z),
                PassageKind::Chimney,
            );
        }
        let (a, b) = (chambers[i].centre, chambers[j].centre);
        let drop = (b.z - a.z).abs();
        let run = a.xy().distance(b.xy());
        let kind = if drop > run {
            PassageKind::Chimney
        } else {
            PassageKind::Tunnel
        };
        (i, j, a, b, kind)
    }

    /// Cost of a passage `a`–`b` between `i` and `j` (see the module docs).
    fn cost(&self, chambers: &[Chamber], i: usize, j: usize, a: TrenchPos, b: TrenchPos) -> f32 {
        let p = &self.cfg.passages;
        let length = to_vec(a).distance(to_vec(b));
        let inflate = p.tunnel_radius_m.max.max(p.chimney_radius_m.max);
        let cut = chambers
            .iter()
            .enumerate()
            .filter(|&(k, c)| k != i && k != j && segment_cuts(c, inflate, a, b))
            .count();
        let too_long = usize::from(length > p.max_length_m);
        length + p.avoid_penalty_m * (cut + too_long) as f32
    }

    /// Every pair not yet joined, cheapest first, ties by index.
    fn candidates(&self, graph: &MacroGraph) -> Vec<Candidate> {
        let n = graph.chambers.len();
        let mut out = Vec::new();
        for i in 0..n {
            for j in i + 1..n {
                if graph.joined(i, j) {
                    continue;
                }
                let (from, to, a, b, _) = self.geometry(&graph.chambers, i, j);
                out.push(Candidate {
                    i,
                    j,
                    cost: self.cost(&graph.chambers, from, to, a, b),
                });
            }
        }
        out.sort_by(|x, y| {
            x.cost
                .total_cmp(&y.cost)
                .then(x.i.cmp(&y.i))
                .then(x.j.cmp(&y.j))
        });
        out
    }

    fn passage(&self, chambers: &[Chamber], i: usize, j: usize, draw: &mut Draw) -> Passage {
        let p = &self.cfg.passages;
        let (from, to, a, b, kind) = self.geometry(chambers, i, j);
        let radius_m = draw.span(match kind {
            PassageKind::Tunnel => p.tunnel_radius_m,
            PassageKind::Chimney => p.chimney_radius_m,
        });
        Passage {
            from,
            to,
            a,
            b,
            radius_m,
            kind,
            width: PassageWidth::Tunnel,
        }
    }
}

/// Whether segment `a`–`b` passes through chamber `c` grown by `inflate` metres.
pub(crate) fn segment_cuts(c: &Chamber, inflate: f32, a: TrenchPos, b: TrenchPos) -> bool {
    // Scale so the grown ellipsoid is the unit sphere at the origin.
    let scale = Vec3::new(
        1.0 / (c.radius_m + inflate),
        1.0 / (c.radius_m + inflate),
        1.0 / (c.half_height_m + inflate),
    );
    let o = to_vec(c.centre);
    let pa = (to_vec(a) - o) * scale;
    let pb = (to_vec(b) - o) * scale;
    let ab = pb - pa;
    let len2 = ab.length_squared();
    let t = if len2 > 0.0 {
        (-pa.dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (pa + ab * t).length_squared() < 1.0
}

#[cfg(test)]
mod tests;
