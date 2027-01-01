use super::*;
use crate::trench::stream::StreamStep;
use pinger_trench::fixtures::shared_test_sector;
use pinger_trench::window::ghost_coord;
use std::f32::consts::FRAC_PI_2;

const N: u32 = 128;

fn tuning() -> ListenerBodyTuning {
    ListenerBodyTuning::default()
}

/// A stream of `test_sector` with an `N`-cell window centred on `centre`.
fn stream_at(centre: Vec2, depth: f32) -> (SliceStream, StreamedMaterial) {
    let mut s = SliceStream::new(Arc::new(shared_test_sector().volume.clone()));
    let origin = WaveWindow::origin_for(centre, N);
    let step = s.advance(origin, depth, N, true, false);
    assert_eq!(step, StreamStep::Filled);
    let m = snapshot(&s, step);
    (s, m)
}

/// Advance `s` without moving (clears the ghosts' `changed`) and snapshot it.
fn idle(s: &mut SliceStream) -> StreamedMaterial {
    let step = s.advance(s.origin(), s.depth(), N, false, false);
    assert_eq!(step, StreamStep::Unchanged);
    snapshot(s, step)
}

/// What `stream_slices` publishes after `step`.
fn snapshot(s: &SliceStream, step: StreamStep) -> StreamedMaterial {
    StreamedMaterial {
        window: s.active().expect("active").clone(),
        resampled: step == StreamStep::Resampled,
        patched: Vec::new(),
        ghosts: s.ghosts().cloned(),
    }
}

fn apply(
    o: &mut ListenerOverlay,
    s: &SliceStream,
    refill: bool,
    bodies: &[ListenerBody],
    m: &mut StreamedMaterial,
) {
    o.apply(
        &OverlayInput {
            stream: s,
            n: N,
            refill,
            bodies,
            tuning: &tuning(),
            pings: &[],
            marks: &[],
        },
        m,
    );
}

/// The window an overlay over `s` must produce: the stream's cells, with
/// every water cell whose centre is inside a body's silhouette
/// in the band absorbed.
fn expected(s: &SliceStream, bodies: &[ListenerBody]) -> Vec<Cell> {
    let mut w = Vec::clone(s.active().expect("active"));
    let rect = CellRect::window(s.origin(), N);
    for y in 0..N as i32 {
        for x in 0..N as i32 {
            let c = CellCoord::new(rect.min.0.x + x, rect.min.0.y + y);
            let i = c.toroidal_index(N);
            let inside = bodies.iter().any(|b| {
                b.presence(s.depth(), &tuning()) == BodyPresence::Absence
                    && b.silhouette(&tuning().silhouette).contains(c.center())
            });
            if inside && !is_solid(w[i], solid_density_min()) {
                w[i] = listener_cell(0);
            }
        }
    }
    w
}

fn spawn() -> TrenchPos {
    shared_test_sector().spawn
}

/// A body `ahead` metres north of the spawn, `dz` metres below it, lying
/// east-west.
fn body_ahead(ahead: f32, dz: f32) -> ListenerBody {
    let s = spawn();
    ListenerBody::new(
        1,
        TrenchPos::new(s.x, s.y + ahead, s.z + dz),
        FRAC_PI_2,
        &tuning(),
    )
}

#[test]
fn footprint_geometry() {
    let b = body_ahead(0.0, 0.0);
    let fp = b.footprint();
    assert!((fp.axis - Vec2::X).length() < 1e-6, "east-west");
    let c = fp.centre;
    assert!(fp.contains(c + Vec2::new(14.9, 0.0)));
    assert!(!fp.contains(c + Vec2::new(15.1, 0.0)));
    assert!(fp.contains(c + Vec2::new(0.0, 5.9)));
    assert!(!fp.contains(c + Vec2::new(0.0, 6.1)));
    let e = fp.half_extents();
    assert!((e - Vec2::new(15.0, 6.0)).length() < 1e-4, "{e}");
    let big = CellRect::window(CellCoord::new(-1000, -1000), 4000);
    let cells = fp.cells(big).len() as f32;
    let area = std::f32::consts::PI * 15.0 * 6.0;
    assert!(
        (cells - area).abs() < 0.05 * area,
        "{cells} cells, {area} m²"
    );
    let ghosts = fp.ghost_cells(big).len() as f32;
    assert!((ghosts - area / 4.0).abs() < 0.1 * area / 4.0, "{ghosts}");
    // Distances: 0 inside, exact along the axes, never below the true one.
    assert_eq!(fp.distance(c), 0.0);
    assert!((fp.distance(c + Vec2::new(20.0, 0.0)) - 5.0).abs() < 1e-4);
    assert!((fp.distance(c + Vec2::new(0.0, -10.0)) - 4.0).abs() < 1e-4);
    let p = c + Vec2::new(12.0, 9.0);
    let true_min = (0..3600)
        .map(|k| {
            let t = k as f32 * std::f32::consts::TAU / 3600.0;
            (c + Vec2::new(15.0 * t.cos(), 6.0 * t.sin()) - p).length()
        })
        .fold(f32::INFINITY, f32::min);
    assert!(fp.distance(p) >= true_min - 1e-3);
    // A heading turns it: a north-south body is tall.
    let ns = ListenerBody { heading: 0.0, ..b };
    let e = ns.footprint().half_extents();
    assert!((e - Vec2::new(6.0, 15.0)).length() < 1e-4, "{e}");
    // A 45-degree body fits a box of sqrt((15² + 6²) / 2) each way.
    let diag = ListenerBody {
        heading: std::f32::consts::FRAC_PI_4,
        ..b
    };
    let e = diag.footprint().half_extents();
    let want = ((15.0f32 * 15.0 + 6.0 * 6.0) / 2.0).sqrt();
    assert!(
        (e.x - want).abs() < 1e-3 && (e.y - want).abs() < 1e-3,
        "{e}"
    );
}

#[test]
fn presence_bands() {
    let t = tuning();
    let at = |dz: f32| body_ahead(0.0, dz).presence(spawn().z, &t);
    assert_eq!(at(0.0), BodyPresence::Absence);
    assert_eq!(at(-5.0), BodyPresence::Absence);
    // No gap between the bands (Q303): just out of the slice it is a ghost.
    assert_eq!(at(5.5), BodyPresence::Ghost(GhostLayer::Below));
    assert_eq!(at(-8.0), BodyPresence::Ghost(GhostLayer::Above));
    assert_eq!(at(20.0), BodyPresence::Ghost(GhostLayer::Below));
    assert_eq!(at(30.0), BodyPresence::Ghost(GhostLayer::Below));
    assert_eq!(at(-30.0), BodyPresence::Ghost(GhostLayer::Above));
    assert_eq!(at(-40.0), BodyPresence::Ghost(GhostLayer::Above));
    assert_eq!(at(60.0), BodyPresence::Away);
    t.validate().expect("defaults are valid");
}

/// The overlay absorbs exactly the footprint's water cells, never touches
/// the stream, restores what the body leaves, and patches only around it.
#[test]
fn overlay_writes_water_only_and_restores_what_it_leaves() {
    let s0 = spawn();
    let (s, mut m) = stream_at(Vec2::new(s0.x, s0.y), s0.z);
    let pure = s.active().expect("active").clone();
    let mut o = ListenerOverlay::default();
    // In front of the sub, half into chamber A's north wall (r 45 m).
    let mut b = body_ahead(40.0, 2.0);
    apply(&mut o, &s, true, &[b], &mut m);
    assert_eq!(*m.window, expected(&s, &[b]));
    assert!(m.patched.is_empty(), "a refill needs no patch");
    assert_eq!(
        **s.active().expect("active"),
        *pure,
        "the stream is untouched"
    );
    let written = o.absence_cells().len();
    let inside = b
        .silhouette(&tuning().silhouette)
        .cells(CellRect::window(s.origin(), N))
        .len();
    assert!(written > 50, "{written} absorber cells");
    let ellipse = b.footprint().cells(CellRect::window(s.origin(), N)).len();
    assert!(written <= inside && inside < ellipse);
    assert!(
        written < ellipse * 3 / 4,
        "the creature and the rock under it: {written} of {ellipse}"
    );
    for c in o.absence_cells() {
        assert_eq!(m.cell(*c, N), listener_cell(0));
    }

    // The same tick again: the snapshot is reused, nothing to patch.
    let w = m.window.clone();
    let mut m = snapshot(&s, StreamStep::Unchanged);
    apply(&mut o, &s, false, &[b], &mut m);
    assert!(Arc::ptr_eq(&w, &m.window));
    assert!(m.patched.is_empty());

    // It moves 3 m west: one patch over the old and the new footprint.
    let old_cells = o.absence_cells().to_vec();
    b.pos.x -= 3.0;
    let mut m = snapshot(&s, StreamStep::Unchanged);
    apply(&mut o, &s, false, &[b], &mut m);
    assert_eq!(*m.window, expected(&s, &[b]));
    assert_eq!(m.patched.len(), 1);
    let r = m.patched[0];
    for c in old_cells.iter().chain(o.absence_cells()) {
        assert!(r.contains(*c), "{c:?} outside the patch {r:?}");
    }
    assert!(r.area() <= 40 * 16, "{r:?}");
    let left: Vec<_> = old_cells
        .iter()
        .filter(|c| !o.absence_cells().contains(c))
        .collect();
    assert!(!left.is_empty());
    for c in left {
        assert_eq!(m.cell(*c, N), pure[c.toroidal_index(N)], "restored");
    }

    // It sinks out of the slice: the stream's own material, one restoring patch.
    let gone = o.absence_cells().to_vec();
    b.pos.z += 10.0;
    let mut m = snapshot(&s, StreamStep::Unchanged);
    apply(&mut o, &s, false, &[b], &mut m);
    assert!(
        Arc::ptr_eq(&m.window, &pure),
        "back to the stream's snapshot"
    );
    assert_eq!(m.patched.len(), 1);
    assert!(gone.iter().all(|c| m.patched[0].contains(*c)));
    assert!(o.absence_cells().is_empty());
    // And nothing at all on the next tick.
    let mut m = snapshot(&s, StreamStep::Unchanged);
    apply(&mut o, &s, false, &[b], &mut m);
    assert!(m.patched.is_empty());
    assert_eq!(o.stats().rebuilds, 2);
}

/// Scrolls and depth resamples keep the overlay on the new snapshot.
#[test]
fn overlay_follows_scrolls_and_resamples() {
    let s0 = spawn();
    let (mut s, mut m) = stream_at(Vec2::new(s0.x, s0.y), s0.z);
    let mut o = ListenerOverlay::default();
    let mut b = body_ahead(20.0, 0.0);
    apply(&mut o, &s, true, &[b], &mut m);
    let mut origin = s.origin();
    let mut depth = s.depth();
    for i in 0..40 {
        origin = CellCoord::new(origin.0.x + [1, 0, -1, 2][i % 4], origin.0.y + 1);
        depth += 0.1;
        b.pos.x += 0.4;
        b.pos.z += 0.1;
        let step = s.advance(origin, depth, N, false, false);
        let mut m = snapshot(&s, step);
        apply(&mut o, &s, false, &[b], &mut m);
        assert_eq!(*m.window, expected(&s, &[b]), "tick {i} ({step:?})");
        if step == StreamStep::Resampled {
            assert!(m.patched.is_empty(), "the resample replaces everything");
        }
        let window = CellRect::window(s.origin(), N);
        for r in &m.patched {
            assert!(intersect(*r, window) == Some(*r), "patch inside the window");
        }
    }
    assert!(s.stats().resamples > 0 && s.stats().scrolls > 0);
}

/// A body 30 m below: its projected footprint is solid in the lower ghost
/// slice, the stream's own ghosts untouched, and `changed` covers it.
#[test]
fn ghost_overlay_writes_the_projected_footprint() {
    let s0 = spawn();
    let (mut s, mut m) = stream_at(Vec2::new(s0.x, s0.y), s0.z);
    let mut o = ListenerOverlay::default();
    let b = body_ahead(20.0, 30.0);
    apply(&mut o, &s, true, &[b], &mut m);
    assert!(o.absence_cells().is_empty());
    assert!(o.ghost_cells(GhostLayer::Above).is_empty());
    let cells = o.ghost_cells(GhostLayer::Below).to_vec();
    assert!(cells.len() > 15, "{} ghost cells", cells.len());
    let g = m.ghosts.as_ref().expect("ghosts");
    let src = s.ghosts().expect("ghosts");
    for c in &cells {
        assert_eq!(g.cell(GhostLayer::Below, *c), GHOST_BODY_CELL);
        assert_eq!(
            g.cell(GhostLayer::Above, *c),
            src.cell(GhostLayer::Above, *c)
        );
    }
    assert!(
        Arc::ptr_eq(&g.above, &src.above),
        "the other layer is shared"
    );
    // The ghost cell under the body's centre is a footprint cell.
    let centre = ghost_coord(CellCoord::from_world(b.footprint().centre));
    assert!(cells.contains(&centre));
    // Moving it patches `changed`; leaving the band restores the slice.
    let moved = ListenerBody {
        pos: TrenchPos::new(b.pos.x + 4.0, b.pos.y, b.pos.z),
        ..b
    };
    let mut m = idle(&mut s);
    apply(&mut o, &s, false, &[moved], &mut m);
    let g = m.ghosts.as_ref().expect("ghosts");
    assert_eq!(g.changed.len(), 1);
    assert!(cells.iter().all(|c| g.changed[0].contains(*c)));
    let far = ListenerBody {
        pos: TrenchPos::new(b.pos.x, b.pos.y, b.pos.z + 30.0),
        ..b
    };
    let mut m = idle(&mut s);
    apply(&mut o, &s, false, &[far], &mut m);
    let g = m.ghosts.as_ref().expect("ghosts");
    let src = s.ghosts().expect("ghosts");
    assert!(Arc::ptr_eq(&g.below, &src.below));
    assert_eq!(g.changed.len(), 1);
    assert!(m.patched.is_empty());
}

#[test]
fn sounder_hears_bodies_in_the_beam_and_band() {
    let t = tuning();
    let s = spawn();
    let below = body_ahead(0.0, 30.0);
    let (surface, depth, d) = sounder_echo(&below, s, &t).expect("straight below");
    assert_eq!(surface, EchoSurface::Floor);
    assert_eq!(depth, s.z + 27.0, "its top face");
    assert_eq!(d, 27.0);
    let above = body_ahead(0.0, -30.0);
    let (surface, depth, _) = sounder_echo(&above, s, &t).expect("straight above");
    assert_eq!(surface, EchoSurface::Ceiling);
    assert_eq!(depth, s.z - 27.0, "its bottom face");
    // 20 m ahead its near edge is 14 m off the vertical: inside a 30° beam
    // at 27 m (15.6 m); 30 m ahead (24 m off) it is not.
    assert!(sounder_echo(&body_ahead(20.0, 30.0), s, &t).is_some());
    assert!(sounder_echo(&body_ahead(30.0, 30.0), s, &t).is_none());
    // Out of the band: nothing.
    assert!(sounder_echo(&body_ahead(0.0, 60.0), s, &t).is_none());
    // Just out of the slice it is heard too (Q303: no gap), 7 m to its top.
    let near = sounder_echo(&body_ahead(0.0, 10.0), s, &t).expect("10 m below");
    assert_eq!((near.0, near.2), (EchoSurface::Floor, 7.0));
    assert!(sounder_echo(&body_ahead(0.0, 0.0), s, &t).is_none());
}

#[test]
fn hull_contact_needs_overlap_and_depth() {
    let t = tuning();
    let motion = MotionTuning::default();
    let rock = &shared_test_sector().volume;
    let s = spawn();
    let mut sub = pinger_vessel::VesselState::new(s, 0.0, &motion);
    // The hull is a capsule: a 3 m segment, radius 1.5 m (bow 3 m ahead of
    // the centre). It touches the body (south edge 6 m from its centre)
    // when the centre is within 1.5 + 6 + 1.5 m ahead.
    let near = body_ahead(8.9, 0.0);
    let (point, normal) = hull_contact(&near, &sub, &motion, &t, rock).expect("bow touches");
    assert!(point.y > s.y, "at the bow: {point:?}");
    assert!(normal.y < -0.9, "out of the body toward the sub: {normal}");
    assert_eq!(point.z, s.z);
    assert!(hull_contact(&body_ahead(9.1, 0.0), &sub, &motion, &t, rock).is_none());
    // Too deep below (beyond the absence band) never touches.
    assert!(hull_contact(&body_ahead(0.0, 6.0), &sub, &motion, &t, rock).is_none());
    assert!(hull_contact(&body_ahead(0.0, 4.0), &sub, &motion, &t, rock).is_some());
    // Broadside (facing east, alongside it): its beam touches within 6 + 1.5 m.
    sub.heading = FRAC_PI_2;
    assert!(hull_contact(&body_ahead(7.4, 0.0), &sub, &motion, &t, rock).is_some());
    assert!(hull_contact(&body_ahead(7.6, 0.0), &sub, &motion, &t, rock).is_none());
}

/// Q353: rock between the body and the hull keeps its jaw out, however near.
#[test]
fn nothing_is_bitten_through_rock() {
    /// Open water but for a wall across the way, from `y` on, `thick` metres.
    struct Wall(f32, f32);
    impl DensityField for Wall {
        fn density(&self, p: TrenchPos) -> f32 {
            f32::from(u8::from((self.0..self.0 + self.1).contains(&p.y)))
        }
        fn gradient(&self, _: TrenchPos) -> Vec3 {
            Vec3::ZERO
        }
    }
    let (t, motion, s) = (tuning(), MotionTuning::default(), spawn());
    let sub = pinger_vessel::VesselState::new(s, 0.0, &motion);
    let body = body_ahead(8.0, 0.0);
    let bitten = |wall: Wall| hull_contact(&body, &sub, &motion, &t, &wall).is_some();
    assert!(bitten(Wall(s.y + 50.0, 2.0)), "nothing in between");
    assert!(!bitten(Wall(s.y + 4.0, 2.0)), "a wall in between");
    assert!(bitten(Wall(s.y - 9.0, 2.0)), "a wall behind the sub");
}

#[test]
fn bbox_and_intersect() {
    let a = [CellCoord::new(1, 2), CellCoord::new(5, -1)];
    let b = [CellCoord::new(-3, 4)];
    let r = bbox(&a, &b).expect("cells");
    assert_eq!(r, CellRect::new(CellCoord::new(-3, -1), 9, 6));
    assert_eq!(bbox(&[], &[]), None);
    let clip = CellRect::new(CellCoord::new(0, 0), 4, 4);
    assert_eq!(
        intersect(r, clip),
        Some(CellRect::new(CellCoord::new(0, 0), 4, 4))
    );
    assert_eq!(
        intersect(CellRect::new(CellCoord::new(4, 0), 2, 2), clip),
        None
    );
}
