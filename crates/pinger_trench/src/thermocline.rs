//! Thermoclines: horizontal boundaries where sound loses most of its energy.

use serde::{Deserialize, Serialize};

/// A sharp temperature gradient at a fixed depth.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Thermocline {
    /// Depth of the boundary, metres (positive down).
    pub depth_m: f32,
    /// Fraction of acoustic energy lost crossing it, `[0, 1]`. GDD: 0.95..0.98.
    pub energy_loss: f32,
}

impl Thermocline {
    /// Transmission loss in dB for one crossing.
    pub fn transmission_loss_db(&self) -> f32 {
        -10.0 * (1.0 - self.energy_loss).max(1e-6).log10()
    }

    /// Whether a straight path between two depths crosses this boundary.
    pub fn separates(&self, z_a: f32, z_b: f32) -> bool {
        (z_a < self.depth_m) != (z_b < self.depth_m)
    }
}

/// Total loss in dB between two depths across a set of thermoclines.
pub fn crossing_loss_db(layers: &[Thermocline], z_a: f32, z_b: f32) -> f32 {
    layers
        .iter()
        .filter(|t| t.separates(z_a, z_b))
        .map(Thermocline::transmission_loss_db)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    #[test]
    fn ninety_five_percent_loss_is_about_13_db() {
        let t = Thermocline {
            depth_m: 3100.0,
            energy_loss: 0.95,
        };
        assert_relative_eq!(t.transmission_loss_db(), 13.0103, epsilon = 1e-3);
    }

    #[test]
    fn crossing_loss_counts_only_layers_between() {
        let layers = [
            Thermocline {
                depth_m: 3100.0,
                energy_loss: 0.95,
            },
            Thermocline {
                depth_m: 3300.0,
                energy_loss: 0.98,
            },
        ];
        assert_eq!(crossing_loss_db(&layers, 3000.0, 3050.0), 0.0);
        assert!(crossing_loss_db(&layers, 3000.0, 3200.0) > 13.0);
        assert!(crossing_loss_db(&layers, 3400.0, 3000.0) > 29.0);
    }
}
