//! The navigation graph creatures move along (P3-04).
//!
//! A [`NavGraph`] is a small undirected graph: **nodes** are chamber centres
//! and passage waypoints, each with the [`DepthBand`] of open water around it
//! and its thermocline **layer**; **edges** are straight runs of open water
//! between two nodes (inside a chamber, along a tunnel, or up/down a
//! chimney). The sector supplies it: hand-built for `test_sector`
//! ([`crate::test_sector::test_sector_nav`]), generated from the
//! chamber/chimney graph in phase 4 (P4-02). Creatures change depth band only
//! along the edges that exist, so a sector that wants the Listener to cross
//! the thermocline only through chimneys simply has no other crossing edge.
//!
//! # Queries
//! * [`NavGraph::nearest`]: the node nearest a point (3D distance).
//! * [`NavGraph::path`]: shortest path between two nodes, A* with the
//!   straight-line distance as heuristic (consistent, because every edge is
//!   as long as the straight line between its nodes).
//! * [`NavGraph::path_toward`]: from the node nearest one point to the node
//!   nearest another (e.g. a creature to an estimated sound origin).
//! * [`Navigator`]: follows such a path, one waypoint at a time.
//!
//! # Determinism
//! Ties are broken by node id everywhere: [`NavGraph::nearest`] takes the
//! lowest id among equally near nodes, adjacency lists are sorted by
//! neighbour id, the open set pops the lowest `f` then the lowest id, and a
//! node's predecessor only changes on a strictly shorter path. No hash maps.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use pinger_core::{StableHasher, TrenchPos};
use pinger_trench::Thermocline;
use serde::{Deserialize, Serialize};

/// Index of a node in its [`NavGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u32);

impl NodeId {
    fn index(self) -> usize {
        self.0 as usize
    }
}

/// A range of depths, metres (positive down): `top_m <= bottom_m`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DepthBand {
    /// Shallowest depth.
    pub top_m: f32,
    /// Deepest depth.
    pub bottom_m: f32,
}

impl DepthBand {
    /// A band from `top_m` to `bottom_m` (swapped if given the other way round).
    pub fn new(top_m: f32, bottom_m: f32) -> Self {
        Self {
            top_m: top_m.min(bottom_m),
            bottom_m: top_m.max(bottom_m),
        }
    }

    /// Whether depth `z` is in the band (edges included).
    pub fn contains(&self, z: f32) -> bool {
        (self.top_m..=self.bottom_m).contains(&z)
    }

    /// `z` clamped into the band.
    pub fn clamp(&self, z: f32) -> f32 {
        z.clamp(self.top_m, self.bottom_m)
    }
}

/// What a node stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    /// The middle of a chamber.
    Chamber,
    /// A waypoint along a passage (an end or an intermediate point).
    Passage,
    /// In a cleft (Q353), which leads nowhere: a way starts or ends at one
    /// only when nothing else will do.
    Cleft,
}

/// What an edge runs through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EdgeKind {
    /// Open water inside one chamber (centre to a passage mouth).
    Chamber,
    /// A mostly horizontal passage.
    Tunnel,
    /// A mostly vertical passage (it drops more than it runs).
    Chimney,
    /// A passage only a small body fits (Q315). [`NavGraph::path`] counts it
    /// [`SQUEEZE_COST`] times as long as it is.
    Squeeze,
}

/// How many times its length a squeeze counts for when a path is chosen
/// (Q315): the way round is taken unless it is far longer. A path's
/// [`length_m`](NavPath::length_m) is still its real length.
pub const SQUEEZE_COST: f32 = 4.0;

/// A node of the graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NavNode {
    /// For logs, overlays and tests.
    pub name: String,
    /// Where it is, metres.
    pub pos: TrenchPos,
    /// The open water around it.
    pub band: DepthBand,
    /// Chamber or passage.
    pub kind: NodeKind,
    /// How many of the graph's thermoclines lie above `pos` (0 = above all of them).
    pub layer: u32,
}

/// An edge of the graph (undirected).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NavEdge {
    /// One end.
    pub a: NodeId,
    /// The other end.
    pub b: NodeId,
    /// What it runs through.
    pub kind: EdgeKind,
    /// Straight-line length, metres.
    pub length_m: f32,
    /// Thermocline planes between its ends.
    pub thermocline_crossings: u32,
}

impl NavEdge {
    /// What it counts for when a path is chosen, metres.
    pub fn cost_m(&self) -> f32 {
        match self.kind {
            EdgeKind::Squeeze => SQUEEZE_COST * self.length_m,
            EdgeKind::Chamber | EdgeKind::Tunnel | EdgeKind::Chimney => self.length_m,
        }
    }
}

/// Why an edge was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavError {
    /// The id is not a node of this graph.
    UnknownNode(NodeId),
    /// Both ends are the same node.
    SelfLoop(NodeId),
    /// The two nodes are already joined.
    Duplicate(NodeId, NodeId),
}

impl std::fmt::Display for NavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownNode(n) => write!(f, "unknown node {}", n.0),
            Self::SelfLoop(n) => write!(f, "edge from node {} to itself", n.0),
            Self::Duplicate(a, b) => write!(f, "nodes {} and {} are already joined", a.0, b.0),
        }
    }
}

impl std::error::Error for NavError {}

/// A path through the graph.
#[derive(Debug, Clone, PartialEq)]
pub struct NavPath {
    /// The nodes in travel order, both ends included.
    pub nodes: Vec<NodeId>,
    /// Sum of the edge lengths, metres.
    pub length_m: f32,
}

/// The navigation graph of a sector. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NavGraph {
    thermoclines: Vec<Thermocline>,
    nodes: Vec<NavNode>,
    edges: Vec<NavEdge>,
    /// Per node: `(neighbour, edge index)`, sorted by neighbour.
    adjacency: Vec<Vec<(NodeId, u32)>>,
}

impl NavGraph {
    /// An empty graph over a sector with these thermoclines (any order).
    pub fn new(thermoclines: &[Thermocline]) -> Self {
        Self {
            thermoclines: thermoclines.to_vec(),
            ..Self::default()
        }
    }

    /// Add a node; its layer comes from the graph's thermoclines.
    pub fn add_node(
        &mut self,
        name: impl Into<String>,
        pos: TrenchPos,
        band: DepthBand,
        kind: NodeKind,
    ) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        let layer = self.layer_of(pos.z);
        self.nodes.push(NavNode {
            name: name.into(),
            pos,
            band,
            kind,
            layer,
        });
        self.adjacency.push(Vec::new());
        id
    }

    /// Join `a` and `b`. The length is the straight line between them.
    pub fn add_edge(&mut self, a: NodeId, b: NodeId, kind: EdgeKind) -> Result<(), NavError> {
        let (na, nb) = match (self.node(a), self.node(b)) {
            (Some(na), Some(nb)) => (na, nb),
            (None, _) => return Err(NavError::UnknownNode(a)),
            (_, None) => return Err(NavError::UnknownNode(b)),
        };
        if a == b {
            return Err(NavError::SelfLoop(a));
        }
        if self.edge_between(a, b).is_some() {
            return Err(NavError::Duplicate(a, b));
        }
        let edge = NavEdge {
            a,
            b,
            kind,
            length_m: distance(na.pos, nb.pos),
            thermocline_crossings: na.layer.abs_diff(nb.layer),
        };
        let e = self.edges.len() as u32;
        self.edges.push(edge);
        for (from, to) in [(a, b), (b, a)] {
            let list = &mut self.adjacency[from.index()];
            let at = list.partition_point(|&(n, _)| n < to);
            list.insert(at, (to, e));
        }
        Ok(())
    }

    /// Thermoclines above depth `z` (the layer index).
    pub fn layer_of(&self, z: f32) -> u32 {
        self.thermoclines.iter().filter(|t| z >= t.depth_m).count() as u32
    }

    /// The sector's thermoclines.
    pub fn thermoclines(&self) -> &[Thermocline] {
        &self.thermoclines
    }

    /// Every node, indexed by [`NodeId`].
    pub fn nodes(&self) -> &[NavNode] {
        &self.nodes
    }

    /// Every edge.
    pub fn edges(&self) -> &[NavEdge] {
        &self.edges
    }

    /// The node `id`, if it exists.
    pub fn node(&self, id: NodeId) -> Option<&NavNode> {
        self.nodes.get(id.index())
    }

    /// The first node with this name.
    pub fn find(&self, name: &str) -> Option<NodeId> {
        self.nodes
            .iter()
            .position(|n| n.name == name)
            .map(|i| NodeId(i as u32))
    }

    /// The neighbours of `id` with the joining edge, sorted by neighbour.
    pub fn neighbours(&self, id: NodeId) -> impl Iterator<Item = (NodeId, &NavEdge)> {
        self.adjacency
            .get(id.index())
            .into_iter()
            .flatten()
            .map(|&(n, e)| (n, &self.edges[e as usize]))
    }

    /// The edge joining `a` and `b`, if any.
    pub fn edge_between(&self, a: NodeId, b: NodeId) -> Option<&NavEdge> {
        let list = self.adjacency.get(a.index())?;
        let at = list.binary_search_by(|&(n, _)| n.cmp(&b)).ok()?;
        Some(&self.edges[list[at].1 as usize])
    }

    /// The node nearest `p` (3D distance; the lowest id on a tie), `None`
    /// for an empty graph. A node without edges leads nowhere (a squeeze or a
    /// blind passage left out of the Listener's graph, Q315), so it is passed
    /// over as long as the graph has any edge: a creature after something in
    /// there heads for the mouth. So is a [`NodeKind::Cleft`]: it may be
    /// nearer through the rock.
    pub fn nearest(&self, p: TrenchPos) -> Option<NodeId> {
        let mut best: Option<(f32, NodeId)> = None;
        for (i, n) in self.nodes.iter().enumerate() {
            if n.kind == NodeKind::Cleft || (!self.edges.is_empty() && self.adjacency[i].is_empty())
            {
                continue;
            }
            let d = distance_sq(n.pos, p);
            if best.is_none_or(|(bd, _)| d.total_cmp(&bd) == Ordering::Less) {
                best = Some((d, NodeId(i as u32)));
            }
        }
        best.map(|(_, id)| id)
    }

    /// The `n`-th nearest node to `p` (0: the [`nearest`](Self::nearest)) of
    /// those that one counts, or the last there is.
    fn nth_nearest(&self, p: TrenchPos, n: usize) -> Option<NodeId> {
        if n == 0 {
            return self.nearest(p);
        }
        let mut near: Vec<(f32, usize)> = (0..self.nodes.len())
            .filter(|&i| self.nodes[i].kind != NodeKind::Cleft && !self.adjacency[i].is_empty())
            .map(|i| (distance_sq(self.nodes[i].pos, p), i))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near.get(n)
            .or(near.last())
            .map(|&(_, i)| NodeId(i as u32))
            .or_else(|| self.nearest(p))
    }

    /// The nearest of the `tries` nodes closest to `p` that `sees` accepts
    /// (say, with open water between); else the nearest node in a cleft that it
    /// accepts, or plainly the [`nearest`](Self::nearest) when there is none.
    pub fn nearest_seen(
        &self,
        p: TrenchPos,
        tries: usize,
        sees: impl Fn(TrenchPos) -> bool,
    ) -> Option<NodeId> {
        let near = |clefts: bool| {
            let mut near: Vec<(f32, usize)> = (0..self.nodes.len())
                .filter(|&i| (self.nodes[i].kind == NodeKind::Cleft) == clefts)
                .filter(|&i| self.edges.is_empty() || !self.adjacency[i].is_empty())
                .map(|i| (distance_sq(self.nodes[i].pos, p), i))
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            near.into_iter()
                .take(tries)
                .find(|&(_, i)| sees(self.nodes[i].pos))
                .map(|(_, i)| NodeId(i as u32))
        };
        near(false)
            .or_else(|| near(true))
            .or_else(|| self.nearest(p))
    }

    /// The shortest path from `from` to `to` (A*; squeezes count for more
    /// than their length, [`SQUEEZE_COST`]), `None` if either id is
    /// unknown or `to` cannot be reached. `from == to` is a one-node path.
    pub fn path(&self, from: NodeId, to: NodeId) -> Option<NavPath> {
        let goal = self.node(to)?.pos;
        self.node(from)?;
        let n = self.nodes.len();
        let mut g = vec![f32::INFINITY; n];
        let mut prev: Vec<Option<NodeId>> = vec![None; n];
        let mut closed = vec![false; n];
        let mut open = BinaryHeap::new();
        g[from.index()] = 0.0;
        open.push(Open {
            f: distance(self.nodes[from.index()].pos, goal),
            node: from,
        });
        while let Some(Open { node, .. }) = open.pop() {
            if closed[node.index()] {
                continue;
            }
            closed[node.index()] = true;
            if node == to {
                break;
            }
            for (next, edge) in self.neighbours(node) {
                if closed[next.index()] {
                    continue;
                }
                let cand = g[node.index()] + edge.cost_m();
                if cand < g[next.index()] {
                    g[next.index()] = cand;
                    prev[next.index()] = Some(node);
                    open.push(Open {
                        f: cand + distance(self.nodes[next.index()].pos, goal),
                        node: next,
                    });
                }
            }
        }
        if !closed[to.index()] {
            return None;
        }
        let mut nodes = vec![to];
        let mut at = to;
        let mut squeezed_m = 0.0;
        while let Some(p) = prev[at.index()] {
            if let Some(e) = self.edge_between(p, at) {
                squeezed_m += e.cost_m() - e.length_m;
            }
            nodes.push(p);
            at = p;
        }
        nodes.reverse();
        Some(NavPath {
            nodes,
            length_m: g[to.index()] - squeezed_m,
        })
    }

    /// The path from the node nearest `from` to the node nearest `to` (e.g.
    /// a creature's position to an estimated sound origin).
    pub fn path_toward(&self, from: TrenchPos, to: TrenchPos) -> Option<NavPath> {
        self.path(self.nearest(from)?, self.nearest(to)?)
    }
}

/// An entry of the A* open set: the max-heap pops the lowest `f`, then the
/// lowest node id.
#[derive(Debug, Clone, Copy)]
struct Open {
    f: f32,
    node: NodeId,
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| other.node.cmp(&self.node))
    }
}

/// Where a [`Navigator`] says to go this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Steer {
    /// The point to steer for (a node, or the final target), `None` to hold
    /// (arrived, or the target is unreachable).
    pub waypoint: Option<TrenchPos>,
    /// Within the arrive radius of the final target.
    pub arrived: bool,
}

/// Follows a path through a [`NavGraph`] to a target point, one waypoint at
/// a time.
///
/// The goal node is the node nearest the target. The route (from the node
/// nearest the creature) is planned when the goal node changes and followed
/// node by node: a node counts as passed once the creature is within the
/// arrive radius of it. After the last node the creature heads for the
/// target itself, its depth clamped into the goal node's band (so a target
/// estimated across a thermocline does not pull it through rock). A new
/// target near the same goal node keeps the route (a hunt refreshing its
/// estimate does not replan).
///
/// A creature within the arrive radius of the final target has arrived,
/// whatever nodes of the route it did not pass (the game moves bodies
/// straight across open water, P3-06b; P3-12 found an investigation that
/// never ended because its route's first node was never passed).
///
/// When the route is first planned the start node is skipped if the
/// creature is already at least as close to the following point as the
/// start node is (it is past it), so a creature between two nodes does not
/// turn back.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Navigator {
    goal: Option<NodeId>,
    route: Vec<NodeId>,
    next: usize,
    unreachable: bool,
    /// How often in a row it was blocked on the way ([`Self::replan`]).
    blocked: u32,
}

/// The start nodes [`Navigator::replan`] goes through: this many of the
/// nearest.
const START_TRIES: u32 = 6;

impl Navigator {
    /// Forget the route (the next [`steer`](Self::steer) plans afresh).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Blocked on the way: forget the route and start the next one from
    /// another node, the second nearest, the time after the third, and so on
    /// until a node is passed (Q354). The graph does not know the rock, and the
    /// nearest node may lie behind it.
    pub fn replan(&mut self) {
        let blocked = (self.blocked + 1) % START_TRIES;
        *self = Self {
            blocked,
            ..Self::default()
        };
    }

    /// The planned route and the index of the next node on it.
    pub fn route(&self) -> (&[NodeId], usize) {
        (&self.route, self.next)
    }

    /// Whether nodes of the route are still ahead (not only the target).
    pub fn on_the_way(&self) -> bool {
        self.next < self.route.len()
    }

    /// Steer from `pos` toward `target`.
    pub fn steer(
        &mut self,
        nav: &NavGraph,
        pos: TrenchPos,
        target: TrenchPos,
        arrive_radius_m: f32,
    ) -> Steer {
        let Some(goal) = nav.nearest(target) else {
            // No graph: go straight.
            let arrived = distance(pos, target) <= arrive_radius_m;
            return Steer {
                waypoint: (!arrived).then_some(target),
                arrived,
            };
        };
        if self.goal != Some(goal) {
            self.plan(nav, pos, target, goal);
        }
        if self.unreachable {
            return Steer {
                waypoint: None,
                arrived: false,
            };
        }
        let final_point = final_point(nav, goal, target);
        // Already at the target (e.g. the game's straight-line shortcut
        // skipped the route's nodes): arrived, whatever nodes are left.
        if distance(pos, final_point) <= arrive_radius_m {
            self.next = self.route.len();
            return Steer {
                waypoint: None,
                arrived: true,
            };
        }
        while let Some(n) = self.route.get(self.next).and_then(|&id| nav.node(id)) {
            if distance(pos, n.pos) > arrive_radius_m {
                return Steer {
                    waypoint: Some(n.pos),
                    arrived: false,
                };
            }
            self.next += 1;
            self.blocked = 0;
        }
        let arrived = distance(pos, final_point) <= arrive_radius_m;
        Steer {
            waypoint: (!arrived).then_some(final_point),
            arrived,
        }
    }

    fn plan(&mut self, nav: &NavGraph, pos: TrenchPos, target: TrenchPos, goal: NodeId) {
        self.goal = Some(goal);
        self.next = 0;
        let path = nav
            .nth_nearest(pos, self.blocked as usize)
            .and_then(|start| nav.path(start, goal));
        self.unreachable = path.is_none();
        self.route = path.map(|p| p.nodes).unwrap_or_default();
        let after = match self.route.get(1) {
            Some(&id) => nav.node(id).map(|n| n.pos),
            None => Some(final_point(nav, goal, target)),
        };
        if let (Some(start), Some(after)) = (self.route.first().and_then(|&id| nav.node(id)), after)
            && distance(pos, after) <= distance(start.pos, after)
        {
            self.next = 1;
        }
    }

    /// Feed the route state into a checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        match self.goal {
            Some(g) => h.write_bool(true).write_u64(u64::from(g.0)),
            None => h.write_bool(false),
        };
        h.write_u64(self.route.len() as u64);
        for id in &self.route {
            h.write_u64(u64::from(id.0));
        }
        h.write_u64(self.next as u64)
            .write_bool(self.unreachable)
            .write_u64(u64::from(self.blocked));
    }
}

/// `target` with its depth clamped into the band of node `goal`.
fn final_point(nav: &NavGraph, goal: NodeId, target: TrenchPos) -> TrenchPos {
    let z = nav.node(goal).map_or(target.z, |n| n.band.clamp(target.z));
    TrenchPos::new(target.x, target.y, z)
}

/// Straight-line distance, metres.
pub fn distance(a: TrenchPos, b: TrenchPos) -> f32 {
    distance_sq(a, b).sqrt()
}

fn distance_sq(a: TrenchPos, b: TrenchPos) -> f32 {
    let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
    dx * dx + dy * dy + dz * dz
}

#[cfg(test)]
mod tests;
