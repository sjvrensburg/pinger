//! Terrain as a continuous field, for anything that moves through the trench.
//!
//! The vessel motion model (P2-05) collides against `&dyn DensityField`
//! without knowing how the terrain is stored. `pinger_trench` implements it
//! for `TrenchSectorVolume` by trilinear interpolation; tests can implement it
//! for analytic shapes.

use glam::Vec3;

use crate::coords::TrenchPos;
use crate::units::SOLID_DENSITY_THRESHOLD;

/// Solid-rock density at any point of the trench.
///
/// * **Density** is dimensionless, `0.0` = open water, `1.0` = fully solid,
///   the continuous counterpart of [`Cell::density`](crate::Cell::density).
///   A point is solid at or above [`SOLID_DENSITY_THRESHOLD`].
/// * **Gradient** is the spatial derivative of the density, in 1/m, with
///   components `x` east, `y` north, `z` depth (positive down). It points
///   toward increasing density, i.e. **into rock**, so `-gradient` pushes out
///   of a wall. It is zero inside uniform water or uniform rock.
///
/// Implementations must return finite values for every finite position,
/// including positions far outside any stored data. The trait is
/// object-safe, and `Send + Sync` so a field can be shared with rayon workers
/// or held in a Bevy resource.
pub trait DensityField: Send + Sync {
    /// Density at `p`, in `[0, 1]`.
    fn density(&self, p: TrenchPos) -> f32;

    /// Gradient of [`density`](Self::density) at `p`, in 1/m (points into rock).
    fn gradient(&self, p: TrenchPos) -> Vec3;

    /// Whether `p` counts as solid (density at or above
    /// [`SOLID_DENSITY_THRESHOLD`]).
    fn is_solid(&self, p: TrenchPos) -> bool {
        self.density(p) >= SOLID_DENSITY_THRESHOLD
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rock below `depth`, with a linear ramp `width` metres wide.
    struct Floor {
        depth: f32,
        width: f32,
    }

    impl DensityField for Floor {
        fn density(&self, p: TrenchPos) -> f32 {
            (0.5 + (p.z - self.depth) / self.width).clamp(0.0, 1.0)
        }

        fn gradient(&self, p: TrenchPos) -> Vec3 {
            let d = 0.5 + (p.z - self.depth) / self.width;
            if (0.0..=1.0).contains(&d) {
                Vec3::Z / self.width
            } else {
                Vec3::ZERO
            }
        }
    }

    #[test]
    fn trait_is_object_safe_and_is_solid_uses_threshold() {
        let floor = Floor {
            depth: 100.0,
            width: 2.0,
        };
        let field: &dyn DensityField = &floor;
        assert!(!field.is_solid(TrenchPos::new(0.0, 0.0, 99.9)));
        assert!(field.is_solid(TrenchPos::new(0.0, 0.0, 100.0)));
        assert!(field.gradient(TrenchPos::new(0.0, 0.0, 100.0)).z > 0.0);
    }
}
