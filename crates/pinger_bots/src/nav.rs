//! Dead reckoning from the cockpit's compass and speed log, the way a
//! submarine navigator keeps a plot.

use crate::geom::{Xy, mean_bearing};

/// A position kept by integrating speed along heading.
#[derive(Debug, Clone, Default)]
pub struct DeadReckoner {
    pos: Xy,
    last: Option<(f64, f32, f32)>,
    travelled_m: f32,
}

impl DeadReckoner {
    /// Starting at the origin.
    pub fn new() -> Self {
        Self::default()
    }

    /// Advance to game time `t_s` with the gauges reading `speed_mps` (along
    /// the heading, astern negative) and `heading_deg`. The speed and heading
    /// between two readings are taken as their means.
    pub fn update(&mut self, t_s: f64, speed_mps: f32, heading_deg: f32) {
        if let Some((t0, v0, h0)) = self.last {
            let dt = (t_s - t0).max(0.0) as f32;
            let v = 0.5 * (v0 + speed_mps);
            let h = mean_bearing(h0, heading_deg);
            self.pos += Xy::from_bearing(h, v * dt);
            self.travelled_m += (v * dt).abs();
        }
        self.last = Some((t_s, speed_mps, heading_deg));
    }

    /// Where the plot says the sub is.
    pub fn position(&self) -> Xy {
        self.pos
    }

    /// Metres run through the water so far.
    pub fn travelled_m(&self) -> f32 {
        self.travelled_m
    }

    /// Move the plot by `correction` (a fix on a landmark).
    pub fn correct(&mut self, correction: Xy) {
        self.pos += correction;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integrates_speed_along_heading() {
        let mut dr = DeadReckoner::new();
        dr.update(0.0, 0.0, 90.0);
        dr.update(2.0, 2.0, 90.0); // mean 1 m/s for 2 s, east
        dr.update(4.0, 2.0, 90.0);
        let p = dr.position();
        assert!((p.x - 6.0).abs() < 1e-4 && p.y.abs() < 1e-4, "{p:?}");
        dr.update(5.0, -2.0, 0.0); // mean 0 m/s
        dr.update(6.0, -2.0, 0.0); // astern: south
        let p = dr.position();
        assert!((p.y + 2.0).abs() < 1e-4, "{p:?}");
        assert!((dr.travelled_m() - 8.0).abs() < 1e-4);
        dr.correct(Xy::new(-6.0, 2.0));
        assert!(dr.position().length() < 1e-4);
    }
}
