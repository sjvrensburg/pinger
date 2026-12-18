//! Screen → logical window → toroidal texel: the composite's geometry in Rust.
//!
//! Each function mirrors the WGSL function of the same name in
//! `assets/shaders/crt_composite.wgsl` (keep in sync), operation for
//! operation, so tests and the CPU scope raster (P1-13) agree with the GPU.
//!
//! Coordinates:
//! * `uv`: the full-screen quad, `(0, 0)` top-left, `(1, 1)` bottom-right.
//! * scope coordinates `c`: the scope area (left `scope_fraction` of the
//!   width) as `[-1, 1]²`, `y` up.
//! * logical cells: relative to the wave window origin, `0..n`, `y` north.
//! * storage texel: `(origin + floor(logical)) mod n` (ADR 0003), the texel
//!   of the phosphor display texture (`CellCoord::toroidal_index` order).

use bevy::math::{IVec2, UVec2, Vec2};

use super::params::CrtParams;

/// `uv` → scope coordinates, or `None` in the reserved right strip.
pub fn scope_coords(uv: Vec2, scope_fraction: f32) -> Option<Vec2> {
    if uv.x > scope_fraction {
        return None;
    }
    Some(Vec2::new(
        uv.x / scope_fraction * 2.0 - 1.0,
        1.0 - uv.y * 2.0,
    ))
}

/// Barrel distortion of the tube face: where on the flat image a point of
/// the curved face looks. Off the tube when either result is outside `[-1, 1]`.
pub fn barrel(c: Vec2, curvature: f32, aspect: f32) -> Vec2 {
    let d = c * Vec2::new(aspect, 1.0);
    let r2 = d.dot(d) / (aspect * aspect + 1.0);
    c * (1.0 + curvature * r2)
}

/// Rotate `v` counter-clockwise by `angle` radians.
pub fn rotate(v: Vec2, angle: f32) -> Vec2 {
    let (s, c) = angle.sin_cos();
    Vec2::new(c * v.x - s * v.y, s * v.x + c * v.y)
}

/// Scope coordinates (after [`barrel`]) → cells from the PPI centre (`x`
/// east, `y` north), or `None` outside the PPI circle.
pub fn ppi_offset(
    c: Vec2,
    aspect: f32,
    ppi_radius: f32,
    view_cells: f32,
    rotation: f32,
) -> Option<Vec2> {
    let p = c * Vec2::new(aspect, 1.0);
    if p.length() > ppi_radius {
        return None;
    }
    Some(rotate(p / ppi_radius * (view_cells * 0.5), rotation))
}

/// Logical cell position → storage texel, or `None` outside the window.
/// `origin_wrapped` is the window origin `rem_euclid(n)`.
pub fn logical_to_storage(logical: Vec2, origin_wrapped: IVec2, n: u32) -> Option<UVec2> {
    let l = logical.floor().as_ivec2();
    let n = n as i32;
    if l.x < 0 || l.y < 0 || l.x >= n || l.y >= n {
        return None;
    }
    // Both terms are in 0..n, so the sum is in 0..2n and `%` is a wrap.
    Some(((origin_wrapped + l) % n).as_uvec2())
}

/// Brightness of a persistence value: `1 − exp(−gain · x)`, 0 for `x ≤ 0`.
pub fn tone(x: f32, gain: f32) -> f32 {
    1.0 - (-gain * x.max(0.0)).exp()
}

/// The whole chain for one screen point: the storage texel it shows, if any.
pub fn screen_to_storage(uv: Vec2, p: &CrtParams) -> Option<UVec2> {
    let aspect = p.scope_aspect();
    let c = barrel(scope_coords(uv, p.scope_fraction)?, p.curvature, aspect);
    if c.x.abs() > 1.0 || c.y.abs() > 1.0 {
        return None;
    }
    let off = ppi_offset(c, aspect, p.ppi_radius, p.view_cells, p.rotation)?;
    logical_to_storage(p.view_centre + off, p.origin_wrapped, p.grid_size)
}

#[cfg(test)]
mod tests {
    use pinger_core::CellCoord;

    use super::*;
    use crate::crt::params::CrtFrameInputs;
    use crate::crt::tuning::CrtTuning;

    fn params(tuning: CrtTuning, origin: CellCoord, centre: Vec2, rotation: f32) -> CrtParams {
        CrtParams::build(
            &tuning,
            &CrtFrameInputs {
                origin,
                grid_size: 512,
                view_centre: centre,
                rotation,
                resolution: Vec2::new(1600.0, 900.0),
                frame: 0,
                seed: 0,
                sub: None,
            },
        )
    }

    /// The storage texel of world cell `w`, the ADR 0003 way.
    fn storage_of(w: CellCoord, n: u32) -> UVec2 {
        let i = w.toroidal_index(n);
        UVec2::new(i as u32 % n, i as u32 / n)
    }

    #[test]
    fn logical_to_storage_is_the_toroidal_index_with_wrap_around() {
        let n = 512u32;
        let origins = [
            CellCoord::new(0, 0),
            CellCoord::new(-1, -1),
            CellCoord::new(300, 450),
            CellCoord::new(-1023, 2049),
            CellCoord::new(511, -512),
        ];
        let logicals = [
            Vec2::new(0.0, 0.0),
            Vec2::new(0.99, 511.5),
            Vec2::new(211.5, 61.25),
            Vec2::new(511.0, 511.0),
            Vec2::new(255.0, 300.7),
        ];
        for origin in origins {
            let wrapped = IVec2::new(
                origin.0.x.rem_euclid(n as i32),
                origin.0.y.rem_euclid(n as i32),
            );
            for l in logicals {
                let world = CellCoord(origin.0 + l.floor().as_ivec2());
                assert_eq!(
                    logical_to_storage(l, wrapped, n),
                    Some(storage_of(world, n)),
                    "origin {origin:?} logical {l}"
                );
            }
            // Outside the logical window: nothing (never the wrapped-around side).
            for l in [Vec2::new(-0.5, 3.0), Vec2::new(3.0, 512.0)] {
                assert_eq!(logical_to_storage(l, wrapped, n), None);
            }
        }
    }

    #[test]
    fn scrolling_keeps_world_cells_on_the_same_texel() {
        // The window moves by (+37, -5); the same world cell is the same texel.
        let n = 512u32;
        let a = CellCoord::new(500, 10);
        let b = CellCoord::new(537, 5);
        let wrap = |o: CellCoord| IVec2::new(o.0.x.rem_euclid(512), o.0.y.rem_euclid(512));
        let world = IVec2::new(700, 200);
        let la = (world - a.0).as_vec2() + 0.5;
        let lb = (world - b.0).as_vec2() + 0.5;
        assert_eq!(
            logical_to_storage(la, wrap(a), n),
            logical_to_storage(lb, wrap(b), n)
        );
    }

    #[test]
    fn right_strip_is_reserved() {
        let p = params(
            CrtTuning::default(),
            CellCoord::new(0, 0),
            Vec2::splat(256.0),
            0.0,
        );
        assert_eq!(scope_coords(Vec2::new(0.89, 0.5), p.scope_fraction), None);
        assert_eq!(screen_to_storage(Vec2::new(0.95, 0.5), &p), None);
        assert!(scope_coords(Vec2::new(0.87, 0.5), p.scope_fraction).is_some());
    }

    #[test]
    fn north_up_clean_geometry() {
        let t = CrtTuning::default().effects_off();
        let origin = CellCoord::new(-40, 900);
        let centre = Vec2::new(256.5, 256.5);
        let p = params(t, origin, centre, 0.0);
        let wrapped = p.origin_wrapped;
        let at = |l: Vec2| logical_to_storage(l, wrapped, 512);
        // The middle of the scope area shows the view centre.
        let mid = Vec2::new(t.scope_fraction * 0.5, 0.5);
        assert_eq!(screen_to_storage(mid, &p), at(centre));
        // Up the screen is north (+y), right is east (+x).
        let r = t.view_cells * 0.5 * 0.9;
        let up = Vec2::new(mid.x, 0.5 - 0.5 * t.ppi_radius * 0.9);
        assert_eq!(screen_to_storage(up, &p), at(centre + Vec2::new(0.0, r)));
        let aspect = p.scope_aspect();
        let right = Vec2::new(mid.x + mid.x * t.ppi_radius * 0.9 / aspect, 0.5);
        let got = screen_to_storage(right, &p).expect("inside the PPI");
        let want = at(centre + Vec2::new(r, 0.0)).expect("inside the window");
        assert!(
            got.as_ivec2().distance_squared(want.as_ivec2()) <= 1,
            "{got} vs {want}"
        );
        // Outside the PPI circle: nothing.
        assert_eq!(screen_to_storage(Vec2::new(0.01, 0.5), &p), None);
    }

    #[test]
    fn rotation_turns_the_view() {
        // Rotation 90°: the top of the screen shows west.
        let t = CrtTuning::default().effects_off();
        let centre = Vec2::splat(256.5);
        let p = params(t, CellCoord::new(0, 0), centre, std::f32::consts::FRAC_PI_2);
        let mid = Vec2::new(t.scope_fraction * 0.5, 0.5);
        let r = t.view_cells * 0.5 * 0.5;
        let up = Vec2::new(mid.x, 0.5 - 0.5 * t.ppi_radius * 0.5);
        assert_eq!(
            screen_to_storage(up, &p),
            logical_to_storage(centre + Vec2::new(-r, 0.0), p.origin_wrapped, 512)
        );
    }

    #[test]
    fn curvature_pushes_corners_off_the_tube() {
        let aspect = 1408.0 / 900.0;
        assert_eq!(barrel(Vec2::ZERO, 0.2, aspect), Vec2::ZERO);
        assert_eq!(
            barrel(Vec2::new(0.7, -0.4), 0.0, aspect),
            Vec2::new(0.7, -0.4)
        );
        let corner = barrel(Vec2::new(0.99, 0.99), 0.06, aspect);
        assert!(corner.x > 1.0 && corner.y > 1.0);
    }

    #[test]
    fn tone_is_zero_at_zero_and_saturates() {
        assert_eq!(tone(0.0, 1.5), 0.0);
        assert_eq!(tone(-1.0, 1.5), 0.0);
        assert!(tone(0.35, 1.5) > 0.3 && tone(0.35, 1.5) < 0.5);
        assert!(tone(10.0, 1.5) > 0.999);
    }
}
