use super::*;
use proptest::prelude::*;

fn band() -> DepthBand {
    DepthBand::new(3000.0, 3200.0)
}

/// Nodes at `points` (depth 3050 unless given), no edges.
fn graph(points: &[(f32, f32, f32)]) -> NavGraph {
    let mut g = NavGraph::new(&[Thermocline {
        depth_m: 3100.0,
        energy_loss: 0.95,
    }]);
    for (i, &(x, y, z)) in points.iter().enumerate() {
        g.add_node(
            format!("n{i}"),
            TrenchPos::new(x, y, z),
            band(),
            NodeKind::Chamber,
        );
    }
    g
}

fn join(g: &mut NavGraph, edges: &[(u32, u32)]) {
    for &(a, b) in edges {
        g.add_edge(NodeId(a), NodeId(b), EdgeKind::Tunnel)
            .expect("valid edge");
    }
}

fn ids(path: &NavPath) -> Vec<u32> {
    path.nodes.iter().map(|n| n.0).collect()
}

#[test]
fn edges_are_checked() {
    let mut g = graph(&[(0.0, 0.0, 3050.0), (10.0, 0.0, 3050.0)]);
    assert_eq!(
        g.add_edge(NodeId(0), NodeId(5), EdgeKind::Tunnel),
        Err(NavError::UnknownNode(NodeId(5)))
    );
    assert_eq!(
        g.add_edge(NodeId(1), NodeId(1), EdgeKind::Tunnel),
        Err(NavError::SelfLoop(NodeId(1)))
    );
    g.add_edge(NodeId(0), NodeId(1), EdgeKind::Tunnel)
        .expect("first");
    assert_eq!(
        g.add_edge(NodeId(1), NodeId(0), EdgeKind::Tunnel),
        Err(NavError::Duplicate(NodeId(1), NodeId(0)))
    );
    let e = g.edge_between(NodeId(1), NodeId(0)).expect("edge");
    assert_eq!(e.length_m, 10.0);
    assert_eq!(e.thermocline_crossings, 0);
}

#[test]
fn layers_and_crossings_follow_the_thermoclines() {
    let mut g = graph(&[(0.0, 0.0, 3050.0), (0.0, 0.0, 3150.0), (0.0, 0.0, 3100.0)]);
    let layers: Vec<u32> = g.nodes().iter().map(|n| n.layer).collect();
    assert_eq!(layers, [0, 1, 1], "a node on the plane is below it");
    join(&mut g, &[(0, 1), (1, 2)]);
    assert_eq!(
        g.edge_between(NodeId(0), NodeId(1))
            .expect("edge")
            .thermocline_crossings,
        1
    );
    assert_eq!(
        g.edge_between(NodeId(1), NodeId(2))
            .expect("edge")
            .thermocline_crossings,
        0
    );
}

#[test]
fn neighbours_are_sorted_by_id() {
    let mut g = graph(&[(0.0, 0.0, 3050.0); 5]);
    join(&mut g, &[(0, 4), (0, 2), (0, 3), (0, 1)]);
    let n: Vec<u32> = g.neighbours(NodeId(0)).map(|(id, _)| id.0).collect();
    assert_eq!(n, [1, 2, 3, 4]);
    assert_eq!(g.neighbours(NodeId(9)).count(), 0);
}

#[test]
fn shortest_path_and_tie_break() {
    // A square: 0 (0,0), 1 (10,0), 2 (0,10), 3 (10,10). Both ways are 20 m;
    // the lower id wins (0-1-3).
    let mut g = graph(&[
        (0.0, 0.0, 3050.0),
        (10.0, 0.0, 3050.0),
        (0.0, 10.0, 3050.0),
        (10.0, 10.0, 3050.0),
    ]);
    join(&mut g, &[(0, 2), (2, 3), (0, 1), (1, 3)]);
    let p = g.path(NodeId(0), NodeId(3)).expect("path");
    assert_eq!(ids(&p), [0, 1, 3]);
    assert_eq!(p.length_m, 20.0);
    assert_eq!(
        g.path(NodeId(3), NodeId(0)).map(|p| ids(&p)),
        Some(vec![3, 1, 0])
    );
    // A shortcut wins.
    let mut g2 = g.clone();
    let mid = g2.add_node(
        "mid",
        TrenchPos::new(5.0, 5.0, 3050.0),
        band(),
        NodeKind::Passage,
    );
    join(&mut g2, &[(0, mid.0), (mid.0, 3)]);
    assert_eq!(
        ids(&g2.path(NodeId(0), NodeId(3)).expect("path")),
        [0, 4, 3]
    );
}

#[test]
fn trivial_and_impossible_paths() {
    let mut g = graph(&[(0.0, 0.0, 3050.0), (10.0, 0.0, 3050.0), (50.0, 0.0, 3050.0)]);
    join(&mut g, &[(0, 1)]);
    let same = g.path(NodeId(1), NodeId(1)).expect("path");
    assert_eq!(ids(&same), [1]);
    assert_eq!(same.length_m, 0.0);
    assert_eq!(g.path(NodeId(0), NodeId(2)), None, "disconnected");
    assert_eq!(g.path(NodeId(0), NodeId(7)), None, "unknown");
    assert_eq!(g.path(NodeId(7), NodeId(0)), None, "unknown");
}

/// Q315: a node cut off from the graph (a squeeze the Listener does not fit)
/// is no place to head for: the nearest one that leads somewhere is.
#[test]
fn nearest_passes_over_nodes_that_lead_nowhere() {
    let mut g = graph(&[
        (0.0, 0.0, 3050.0),
        (50.0, 0.0, 3050.0),
        (100.0, 0.0, 3050.0),
    ]);
    let at = TrenchPos::new(98.0, 0.0, 3050.0);
    assert_eq!(g.nearest(at), Some(NodeId(2)), "no edges: any node will do");
    g.add_edge(NodeId(0), NodeId(1), EdgeKind::Tunnel)
        .expect("edge");
    assert_eq!(g.nearest(at), Some(NodeId(1)));
    let path = g.path_toward(TrenchPos::new(0.0, 0.0, 3050.0), at);
    assert_eq!(path.map(|p| p.nodes), Some(vec![NodeId(0), NodeId(1)]));
}

/// Q315: the way round a squeeze is taken until it is `SQUEEZE_COST` times as
/// long, and the path's length is the real one either way.
#[test]
fn a_path_goes_round_a_squeeze_unless_that_is_far_longer() {
    let route = |detour_y: f32| {
        let mut g = graph(&[
            (0.0, 0.0, 3050.0),
            (100.0, 0.0, 3050.0),
            (50.0, detour_y, 3050.0),
        ]);
        for (a, b, kind) in [
            (0, 1, EdgeKind::Squeeze),
            (0, 2, EdgeKind::Tunnel),
            (2, 1, EdgeKind::Tunnel),
        ] {
            g.add_edge(NodeId(a), NodeId(b), kind).expect("edge");
        }
        g.path(NodeId(0), NodeId(1)).expect("path")
    };
    let round = route(120.0);
    assert_eq!(round.nodes, vec![NodeId(0), NodeId(2), NodeId(1)]);
    assert!((round.length_m - 260.0).abs() < 1e-3);
    let through = route(300.0);
    assert_eq!(through.nodes, vec![NodeId(0), NodeId(1)]);
    assert!((through.length_m - 100.0).abs() < 1e-3);
}

#[test]
fn nearest_breaks_ties_by_id() {
    let g = graph(&[
        (10.0, 0.0, 3050.0),
        (-10.0, 0.0, 3050.0),
        (0.0, 30.0, 3050.0),
    ]);
    assert_eq!(g.nearest(TrenchPos::new(0.0, 0.0, 3050.0)), Some(NodeId(0)));
    assert_eq!(
        g.nearest(TrenchPos::new(-1.0, 0.0, 3050.0)),
        Some(NodeId(1))
    );
    assert_eq!(
        g.nearest(TrenchPos::new(0.0, 25.0, 3050.0)),
        Some(NodeId(2))
    );
    assert_eq!(NavGraph::default().nearest(TrenchPos::default()), None);
    let p = g.path_toward(
        TrenchPos::new(9.0, 0.0, 3050.0),
        TrenchPos::new(9.0, 0.0, 3050.0),
    );
    assert_eq!(p.map(|p| ids(&p)), Some(vec![0]));
}

/// A line of nodes 0 (0,0) - 1 (20,0) - 2 (40,0) - 3 (40,20).
fn line() -> NavGraph {
    let mut g = graph(&[
        (0.0, 0.0, 3050.0),
        (20.0, 0.0, 3050.0),
        (40.0, 0.0, 3050.0),
        (40.0, 20.0, 3050.0),
    ]);
    join(&mut g, &[(0, 1), (1, 2), (2, 3)]);
    g
}

/// Move `pos` toward the steer's waypoint by `step` metres.
fn walk(pos: TrenchPos, s: Steer, step: f32) -> TrenchPos {
    let Some(w) = s.waypoint else { return pos };
    let d = distance(pos, w);
    if d <= step {
        return w;
    }
    let k = step / d;
    TrenchPos::new(
        pos.x + (w.x - pos.x) * k,
        pos.y + (w.y - pos.y) * k,
        pos.z + (w.z - pos.z) * k,
    )
}

#[test]
fn navigator_follows_the_route_then_the_target() {
    let g = line();
    let mut nav = Navigator::default();
    let target = TrenchPos::new(43.0, 22.0, 3050.0);
    let mut pos = TrenchPos::new(-3.0, 0.0, 3050.0);
    let mut visited = Vec::new();
    for _ in 0..200 {
        let s = nav.steer(&g, pos, target, 1.0);
        if s.arrived {
            break;
        }
        let w = s.waypoint.expect("moving");
        if visited.last() != Some(&w) {
            visited.push(w);
        }
        pos = walk(pos, s, 0.5);
    }
    assert!(distance(pos, target) <= 1.0);
    let expected: Vec<TrenchPos> = [0, 1, 2, 3]
        .iter()
        .map(|&i| g.nodes()[i].pos)
        .chain([target])
        .collect();
    assert_eq!(visited, expected);
    assert_eq!(nav.route().0, [NodeId(0), NodeId(1), NodeId(2), NodeId(3)]);
}

/// Q354: blocked on the way to the nearest node, it starts from the next
/// nearest, and from the nearest again once it has passed one.
#[test]
fn a_blocked_navigator_starts_from_another_node() {
    let g = line();
    let mut n = Navigator::default();
    let target = TrenchPos::new(40.0, 20.0, 3050.0);
    // North of node 1; node 0 is further off, node 2 a little nearer.
    let pos = TrenchPos::new(19.0, 30.0, 3050.0);
    let first = |n: &mut Navigator, pos| {
        let s = n.steer(&g, pos, target, 1.0);
        (n.route().0.first().copied(), s.waypoint)
    };
    let nearest = g.nearest(pos);
    assert_eq!(first(&mut n, pos).0, nearest);
    n.replan();
    let second = first(&mut n, pos);
    assert_ne!(second.0, nearest);
    n.replan();
    assert_ne!(first(&mut n, pos).0, second.0);
    // At the node it heads for: passed, so the count starts again.
    let at = first(&mut n, pos).1.expect("a waypoint");
    first(&mut n, at);
    n.replan();
    assert_eq!(first(&mut n, pos).0, second.0);
}

#[test]
fn navigator_does_not_turn_back() {
    let g = line();
    let mut nav = Navigator::default();
    // Between 0 and 1, nearer 0: the route starts at 0 but 0 is behind.
    let pos = TrenchPos::new(8.0, 0.0, 3050.0);
    let s = nav.steer(&g, pos, g.nodes()[3].pos, 1.0);
    assert_eq!(s.waypoint, Some(g.nodes()[1].pos));
    assert_eq!(nav.route().1, 1);
}

#[test]
fn navigator_keeps_the_route_for_a_refreshed_target() {
    let g = line();
    let mut nav = Navigator::default();
    let pos = TrenchPos::new(0.0, 0.0, 3050.0);
    nav.steer(&g, pos, TrenchPos::new(40.0, 21.0, 3050.0), 1.0);
    let before = nav.clone();
    // Same goal node (3): the route is kept.
    let s = nav.steer(&g, pos, TrenchPos::new(41.0, 19.0, 3050.0), 1.0);
    assert_eq!(nav.route(), before.route());
    assert_eq!(s.waypoint, Some(g.nodes()[1].pos));
    // A goal near node 1 replans.
    nav.steer(&g, pos, TrenchPos::new(21.0, 0.0, 3050.0), 1.0);
    assert_eq!(nav.route().0, [NodeId(0), NodeId(1)]);
}

#[test]
fn navigator_arrives_at_the_target_even_off_the_route() {
    let g = line();
    let mut nav = Navigator::default();
    // Planned from node 0 toward a target near node 3 ...
    let target = TrenchPos::new(41.0, 19.0, 3050.0);
    let s = nav.steer(&g, TrenchPos::new(-5.0, 0.0, 3050.0), target, 2.0);
    assert_eq!(s.waypoint, Some(g.nodes()[0].pos));
    // ... but carried straight there (the game's shortcut): it has arrived
    // and holds, though it never passed nodes 0 to 3.
    let s = nav.steer(&g, TrenchPos::new(40.0, 18.5, 3050.0), target, 2.0);
    assert_eq!(
        s,
        Steer {
            waypoint: None,
            arrived: true
        }
    );
    assert_eq!(nav.route().1, nav.route().0.len());
}

#[test]
fn final_target_depth_is_clamped_to_the_goal_band() {
    let mut g = NavGraph::new(&[]);
    g.add_node(
        "shallow",
        TrenchPos::new(0.0, 0.0, 3050.0),
        DepthBand::new(3040.0, 3060.0),
        NodeKind::Chamber,
    );
    let mut nav = Navigator::default();
    let s = nav.steer(
        &g,
        TrenchPos::new(0.0, 0.0, 3050.0),
        TrenchPos::new(10.0, 0.0, 3140.0),
        1.0,
    );
    assert_eq!(s.waypoint, Some(TrenchPos::new(10.0, 0.0, 3060.0)));
}

#[test]
fn unreachable_target_holds() {
    let g = graph(&[(0.0, 0.0, 3050.0), (100.0, 0.0, 3050.0)]);
    let mut nav = Navigator::default();
    let s = nav.steer(
        &g,
        TrenchPos::new(0.0, 0.0, 3050.0),
        TrenchPos::new(100.0, 0.0, 3050.0),
        1.0,
    );
    assert_eq!(
        s,
        Steer {
            waypoint: None,
            arrived: false
        }
    );
    // With no graph at all it goes straight.
    let s = Navigator::default().steer(
        &NavGraph::default(),
        TrenchPos::new(0.0, 0.0, 3050.0),
        TrenchPos::new(5.0, 0.0, 3050.0),
        1.0,
    );
    assert_eq!(s.waypoint, Some(TrenchPos::new(5.0, 0.0, 3050.0)));
}

/// All-pairs shortest distances (Floyd–Warshall in f64), for checking A*.
fn all_pairs(g: &NavGraph) -> Vec<Vec<f64>> {
    let n = g.nodes().len();
    let mut d = vec![vec![f64::INFINITY; n]; n];
    for (i, row) in d.iter_mut().enumerate() {
        row[i] = 0.0;
    }
    for e in g.edges() {
        let (a, b) = (e.a.0 as usize, e.b.0 as usize);
        d[a][b] = f64::from(e.length_m);
        d[b][a] = f64::from(e.length_m);
    }
    for k in 0..n {
        for i in 0..n {
            for j in 0..n {
                let via = d[i][k] + d[k][j];
                if via < d[i][j] {
                    d[i][j] = via;
                }
            }
        }
    }
    d
}

fn arb_graph() -> impl Strategy<Value = NavGraph> {
    (2usize..14).prop_flat_map(|n| {
        (
            prop::collection::vec((0.0f32..200.0, 0.0f32..200.0, 3000.0f32..3200.0), n),
            prop::collection::vec((0..n as u32, 0..n as u32), 0..(3 * n)),
        )
            .prop_map(|(points, edges)| {
                let mut g = graph(&points);
                for (a, b) in edges {
                    // Self loops and duplicates are refused; that is fine here.
                    let _ = g.add_edge(NodeId(a), NodeId(b), EdgeKind::Tunnel);
                }
                g
            })
    })
}

proptest! {
    #[test]
    fn paths_are_valid_connected_and_shortest(g in arb_graph(), from in 0u32..14, to in 0u32..14) {
        let n = g.nodes().len() as u32;
        let (from, to) = (NodeId(from % n), NodeId(to % n));
        let best = all_pairs(&g)[from.0 as usize][to.0 as usize];
        match g.path(from, to) {
            None => prop_assert!(best.is_infinite(), "A* missed a path of {best}"),
            Some(p) => {
                prop_assert_eq!(p.nodes.first(), Some(&from));
                prop_assert_eq!(p.nodes.last(), Some(&to));
                let mut sum = 0.0f64;
                for w in p.nodes.windows(2) {
                    let e = g.edge_between(w[0], w[1]);
                    prop_assert!(e.is_some(), "{:?} - {:?} not joined", w[0], w[1]);
                    sum += f64::from(e.map_or(0.0, |e| e.length_m));
                }
                let mut seen = p.nodes.clone();
                seen.sort_unstable();
                seen.dedup();
                prop_assert_eq!(seen.len(), p.nodes.len(), "a node repeats");
                prop_assert!((sum - f64::from(p.length_m)).abs() < 1e-2);
                prop_assert!((sum - best).abs() < 1e-2 * best.max(1.0), "{sum} vs best {best}");
                // Deterministic.
                prop_assert_eq!(g.path(from, to), Some(p));
            }
        }
    }
}
