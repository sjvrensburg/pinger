//! The hand-built navigation graph of `test_sector` (P3-04), until procgen
//! supplies the chamber/chimney graph (P4-02).
//!
//! [`nav_from_layout`] turns chambers and passages into a [`NavGraph`]: one
//! node per chamber centre, three per passage (each end and the middle,
//! with the band `z ± radius`), and edges chamber centre → passage end →
//! middle → other end → other chamber centre. A passage that drops more than
//! it runs is a [`EdgeKind::Chimney`].
//!
//! [`test_sector_nav`] builds it from [`TestSector::passages`] **without the
//! D–A ramp**: the ramp also crosses the thermocline, and leaving it out
//! means the only way between the shallow chambers (A, B, above 3100 m) and
//! the deep ones (C, D) is the B–C chimney. The Listener (P3-06) changes
//! depth band only through chimneys. Smaller creatures may use the ramp
//! later; they would get their own graph.
//!
//! | Node | Where | Band |
//! |---|---|---|
//! | `A antechamber` … `D wreck hall` | chamber centres | ceiling to floor (silt top) |
//! | `tunnel A-B a` / `mid` / `b` | along `tunnel_ab` | centreline ± 9 m |
//! | `chimney B-C a` / `mid` / `b` | 3085 / 3107.5 / 3130 m at (310, 335) | ± 10 m |
//! | `tunnel C-D a` / `mid` / `b` | along `tunnel_cd` | ± 9 m |

use pinger_trench::{Chamber, Passage, TestSector, Thermocline};

use crate::nav::{DepthBand, EdgeKind, NavError, NavGraph, NodeId, NodeKind};

/// The navigation graph of `test_sector`: every chamber and passage except
/// the D–A ramp. See the [module docs](self).
pub fn test_sector_nav(sector: &TestSector) -> NavGraph {
    let passages: Vec<&Passage> = sector
        .passages()
        .into_iter()
        .filter(|p| !std::ptr::eq(*p, &sector.ramp))
        .collect();
    nav_from_layout(&sector.chambers, &passages, sector.volume.thermoclines())
        .expect("the test sector's passages join its own chambers")
}

/// A graph of `chambers` joined by `passages` (whose `from` / `to` index
/// `chambers`). Fails if a passage names a chamber that is not there.
pub fn nav_from_layout(
    chambers: &[Chamber],
    passages: &[&Passage],
    thermoclines: &[Thermocline],
) -> Result<NavGraph, NavError> {
    let mut g = NavGraph::new(thermoclines);
    let centres: Vec<NodeId> = chambers
        .iter()
        .map(|c| {
            g.add_node(
                c.name,
                c.centre,
                DepthBand::new(c.ceiling_m, c.floor_m),
                NodeKind::Chamber,
            )
        })
        .collect();
    for p in passages {
        let chamber = |i: usize| {
            centres
                .get(i)
                .copied()
                .ok_or(NavError::UnknownNode(NodeId(i as u32)))
        };
        let (from, to) = (chamber(p.from)?, chamber(p.to)?);
        let drop = (p.b.z - p.a.z).abs();
        let run = (p.b.xy() - p.a.xy()).length();
        let kind = if drop > run {
            EdgeKind::Chimney
        } else {
            EdgeKind::Tunnel
        };
        let mut waypoint = |label: &str, t: f32| {
            let pos = p.point(t);
            g.add_node(
                format!("{} {label}", p.name),
                pos,
                DepthBand::new(pos.z - p.radius_m, pos.z + p.radius_m),
                NodeKind::Passage,
            )
        };
        let (a, mid, b) = (waypoint("a", 0.0), waypoint("mid", 0.5), waypoint("b", 1.0));
        g.add_edge(from, a, EdgeKind::Chamber)?;
        g.add_edge(a, mid, kind)?;
        g.add_edge(mid, b, kind)?;
        g.add_edge(b, to, EdgeKind::Chamber)?;
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_trench::shared_test_sector;

    fn names(g: &NavGraph, ids: &[NodeId]) -> Vec<String> {
        ids.iter()
            .map(|&id| g.node(id).expect("node").name.clone())
            .collect()
    }

    #[test]
    fn has_every_chamber_and_no_ramp() {
        let s = shared_test_sector();
        let g = test_sector_nav(s);
        for c in &s.chambers {
            assert!(g.find(c.name).is_some(), "{}", c.name);
        }
        assert_eq!(g.nodes().len(), 4 + 3 * 3);
        assert_eq!(g.edges().len(), 3 * 4);
        assert!(
            g.nodes().iter().all(|n| !n.name.starts_with(s.ramp.name)),
            "no ramp waypoint"
        );
        // No edge joins anything on A's side directly to D's.
        let a = g.find("A antechamber").expect("A");
        let d = g.find("D wreck hall").expect("D");
        let ramp_like = g
            .edges()
            .iter()
            .filter(|e| [e.a, e.b].contains(&a) && [e.a, e.b].contains(&d))
            .count();
        assert_eq!(ramp_like, 0);
    }

    #[test]
    fn only_the_chimney_crosses_the_thermocline() {
        let s = shared_test_sector();
        let g = test_sector_nav(s);
        let crossing: Vec<_> = g
            .edges()
            .iter()
            .filter(|e| e.thermocline_crossings > 0)
            .collect();
        assert_eq!(crossing.len(), 1, "{crossing:?}");
        assert_eq!(crossing[0].kind, EdgeKind::Chimney);
        let chimney_edges = g
            .edges()
            .iter()
            .filter(|e| e.kind == EdgeKind::Chimney)
            .count();
        assert_eq!(chimney_edges, 2);
        // Layers: A and B above, C and D below.
        for (name, layer) in [
            ("A antechamber", 0),
            ("B shelf gallery", 0),
            ("C silt basin", 1),
            ("D wreck hall", 1),
        ] {
            let id = g.find(name).expect("chamber");
            assert_eq!(g.node(id).expect("node").layer, layer, "{name}");
        }
    }

    #[test]
    fn shallow_to_deep_goes_through_the_chimney() {
        let s = shared_test_sector();
        let g = test_sector_nav(s);
        for from in ["A antechamber", "B shelf gallery"] {
            for to in ["C silt basin", "D wreck hall"] {
                let path = g
                    .path(g.find(from).expect("from"), g.find(to).expect("to"))
                    .expect("connected");
                let names = names(&g, &path.nodes);
                assert!(
                    names.iter().any(|n| n == "chimney B-C mid"),
                    "{from} -> {to}: {names:?}"
                );
                let ramp_free = names.iter().all(|n| !n.contains("ramp"));
                assert!(ramp_free);
            }
        }
        // A to D in the full sector would take the ramp (≈ 270 m); here it
        // is the long way round through B, the chimney and C.
        let a_to_d = g
            .path_toward(s.spawn, s.chambers[3].centre)
            .expect("connected");
        assert!(a_to_d.length_m > 400.0, "{}", a_to_d.length_m);
        assert_eq!(
            names(&g, &a_to_d.nodes),
            [
                "A antechamber",
                "tunnel A-B a",
                "tunnel A-B mid",
                "tunnel A-B b",
                "B shelf gallery",
                "chimney B-C a",
                "chimney B-C mid",
                "chimney B-C b",
                "C silt basin",
                "tunnel C-D a",
                "tunnel C-D mid",
                "tunnel C-D b",
                "D wreck hall",
            ]
        );
    }

    #[test]
    fn nodes_sit_in_their_bands() {
        let g = test_sector_nav(shared_test_sector());
        for n in g.nodes() {
            assert!(n.band.contains(n.pos.z), "{}: {:?}", n.name, n.band);
        }
    }

    #[test]
    fn a_passage_to_a_missing_chamber_is_refused() {
        let s = shared_test_sector();
        let err = nav_from_layout(&s.chambers[..2], &[&s.tunnel_cd], &[]);
        assert_eq!(err.err(), Some(NavError::UnknownNode(NodeId(2))));
    }
}
