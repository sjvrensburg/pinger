//! Whether a ping has just lit amber ghost contours the pilot can see (Q314),
//! for Moss's one-time line about them ([`super::moss`]).
//!
//! The amber itself lives in the phosphor, which the windowed game keeps on
//! the GPU only. So this asks the same question of what both wave backends
//! are given ([`WaveTickInput`]): as a ping's front passes `reach_m`, how many
//! cells of a dashed contour ([`ghost_contour`], the phosphor's own test) lie
//! within `reach_m` of where it was fired, in water, with a straight line of
//! water to them and, for a Sweep, inside its cone? The solver decides which
//! cells a ping really lights; out to 45 m the count follows the CPU
//! phosphor's closely (`tests/moss_comms.rs` compares the two).
//!
//! A Listener above or below is drawn in the same amber dashes. Moss's line
//! says "rock", so with a body among the contours in view the answer is 0.
//!
//! It only makes Moss speak: a stateless reading of this tick's wave input,
//! so there is nothing to hash.

use bevy::math::Vec2;
use pinger_acoustics::ghost::{
    GHOST_ABOVE, GHOST_BELOW, GhostContourParams, GhostTuning, ghost_contour,
};
use pinger_acoustics::gpu::solid_density_min;
use pinger_core::units::CELL_SIZE_M;
use pinger_core::{Cell, CellCoord, MaterialId};
use pinger_trench::window::ghost_coord;

use crate::wave::WaveTickInput;

/// A Sweep's cone: the unit heading and the cosine of the half angle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cone {
    /// Unit vector along the beam.
    pub heading: Vec2,
    /// Cosine of the half angle.
    pub cos_half: f32,
}

/// The most contour cells in view of a ping whose front passed `reach_m` this
/// tick (0: no front did, or a creature's body is among them). `cone` gives a ping's cone by its id, `None` for
/// one that goes all round.
pub fn contour_cells_lit(
    input: &WaveTickInput,
    tuning: &GhostTuning,
    reach_m: f32,
    cone: impl Fn(u32) -> Option<Cone>,
) -> u32 {
    let step_m = input.substeps as f32 * input.timing.courant * CELL_SIZE_M;
    input
        .pings
        .iter()
        .filter(|p| p.front_m >= reach_m && p.front_m - step_m < reach_m)
        .map(|p| in_view(input, tuning, p.origin, reach_m, cone(p.id)))
        .max()
        .unwrap_or(0)
}

fn in_view(
    input: &WaveTickInput,
    tuning: &GhostTuning,
    from: Vec2,
    reach_m: f32,
    cone: Option<Cone>,
) -> u32 {
    let Some((streamed, ghost, window)) = input
        .streamed
        .as_ref()
        .and_then(|s| Some((s, s.ghost_input()?, s.ghost_window()?)))
    else {
        return 0;
    };
    let solid_min = solid_density_min();
    let params = GhostContourParams {
        origin: window.origin.0,
        size: window.size,
        solid_density_min: u32::from(solid_min),
        dash: [tuning.dash_above.gpu(), tuning.dash_below.gpu()],
    };
    let n = input.grid_size;
    let water = |c: CellCoord| {
        let l = c.0 - input.window_origin.0;
        l.x >= 0
            && l.y >= 0
            && l.x < n as i32
            && l.y < n as i32
            && streamed.cell(c, n).density < solid_min
    };
    let centre = CellCoord::from_world(from).0;
    let r = (reach_m / CELL_SIZE_M).ceil() as i32;
    let mut count = 0;
    for y in -r..=r {
        for x in -r..=r {
            let c = CellCoord::new(centre.x + x, centre.y + y);
            let d = Vec2::new(x as f32, y as f32) * CELL_SIZE_M;
            let dist = d.length();
            if dist > reach_m
                || cone.is_some_and(|k| d.dot(k.heading) < dist * k.cos_half)
                || !water(c)
            {
                continue;
            }
            let layers = ghost_contour(&params, &ghost, c);
            if layers == 0 {
                continue;
            }
            let steps = (dist / CELL_SIZE_M).ceil() as u32;
            let clear = (1..steps)
                .all(|i| water(CellCoord::from_world(from + d * (i as f32 / steps as f32))));
            if !clear {
                continue;
            }
            let slot = ghost_coord(c).toroidal_index(window.size);
            let body = |layer: usize, cells: &[Cell]| {
                layers & (1 << layer) != 0 && cells[slot].material == MaterialId::Absorber as u8
            };
            if body(GHOST_ABOVE, ghost.above) || body(GHOST_BELOW, ghost.below) {
                return 0;
            }
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pinger_acoustics::phosphor::PingFront;

    use super::*;
    use crate::trench::GhostSlices;
    use crate::wave::StreamedMaterial;

    const N: u32 = 64;

    /// A ping fired at cell (32, 32) whose front is at `front_m`, rock above
    /// from x = 42 on, and a wall in the sub's own slice at x = `wall`.
    fn input(front_m: f32, wall: Option<i32>) -> WaveTickInput {
        let mut window = vec![Cell::WATER; (N * N) as usize];
        if let Some(x) = wall {
            for y in 0..N as i32 {
                window[CellCoord::new(x, y).toroidal_index(N)] = Cell::solid(MaterialId::Rock);
            }
        }
        let m = N / 2;
        let below = vec![Cell::WATER; (m * m) as usize];
        let mut above = below.clone();
        for y in 0..m as i32 {
            for x in 21..m as i32 {
                above[CellCoord::new(x, y).toroidal_index(m)] = Cell::solid(MaterialId::Rock);
            }
        }
        WaveTickInput {
            grid_size: N,
            substeps: 2,
            streamed: Some(StreamedMaterial {
                window: Arc::new(window),
                resampled: false,
                patched: Vec::new(),
                ghosts: Some(GhostSlices {
                    origin: CellCoord::new(0, 0),
                    size: m,
                    depth: 100.0,
                    changed: Vec::new(),
                    above: Arc::new(above),
                    below: Arc::new(below),
                    generation: 0,
                }),
            }),
            pings: vec![PingFront {
                id: 1,
                origin: Vec2::new(32.5, 32.5),
                front_m,
            }],
            ..WaveTickInput::default()
        }
    }

    fn lit(input: &WaveTickInput, reach_m: f32, cone: Option<Cone>) -> u32 {
        contour_cells_lit(input, &GhostTuning::default(), reach_m, |_| cone)
    }

    #[test]
    fn contours_count_once_as_the_front_passes_the_reach() {
        assert!(lit(&input(20.5, None), 20.0, None) > 12);
        assert_eq!(lit(&input(19.0, None), 20.0, None), 0, "not there yet");
        assert_eq!(lit(&input(30.0, None), 20.0, None), 0, "long past");
        assert_eq!(lit(&input(8.5, None), 8.0, None), 0, "none that near");
    }

    #[test]
    fn a_listener_among_them_is_not_called_rock() {
        let mut i = input(20.5, None);
        let g = i.streamed.as_mut().and_then(|s| s.ghosts.as_mut());
        let g = g.expect("ghosts");
        let below = Arc::make_mut(&mut g.below);
        for y in 10..13 {
            for x in 12..18 {
                below[CellCoord::new(x, y).toroidal_index(N / 2)] =
                    crate::ai::listener_body::GHOST_BODY_CELL;
            }
        }
        assert_eq!(lit(&i, 20.0, None), 0);
    }

    #[test]
    fn rock_in_the_way_and_a_beam_pointing_elsewhere_hide_them() {
        assert_eq!(lit(&input(20.5, Some(38)), 20.0, None), 0, "behind a wall");
        assert!(lit(&input(20.5, Some(60)), 20.0, None) > 12, "wall beyond");
        let beam = |x| {
            Some(Cone {
                heading: Vec2::new(x, 0.0),
                cos_half: 35f32.to_radians().cos(),
            })
        };
        assert!(lit(&input(20.5, None), 20.0, beam(1.0)) > 0);
        assert_eq!(lit(&input(20.5, None), 20.0, beam(-1.0)), 0, "aft");
    }
}
