//! Plane geometry in the bot's own frame: metres east (`x`) and north (`y`)
//! of where the bot started, and compass bearings (degrees clockwise from
//! north), the convention of the cockpit compass.

use serde::{Deserialize, Serialize};

/// A point or offset in the bot's frame: metres east and north.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Xy {
    /// Metres east.
    pub x: f32,
    /// Metres north.
    pub y: f32,
}

impl Xy {
    /// The origin.
    pub const ZERO: Xy = Xy { x: 0.0, y: 0.0 };

    /// `(x, y)`.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// The offset `distance_m` metres along compass `bearing_deg`.
    pub fn from_bearing(bearing_deg: f32, distance_m: f32) -> Self {
        let r = bearing_deg.to_radians();
        Self::new(r.sin() * distance_m, r.cos() * distance_m)
    }

    /// Length.
    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }

    /// Distance to `other`.
    pub fn distance(self, other: Xy) -> f32 {
        (other - self).length()
    }

    /// Compass bearing of this offset, degrees in `[0, 360)` (0 for zero).
    pub fn bearing_deg(self) -> f32 {
        if self.x == 0.0 && self.y == 0.0 {
            return 0.0;
        }
        wrap_deg(self.x.atan2(self.y).to_degrees())
    }

    /// Compass bearing from `self` to `to`.
    pub fn bearing_to(self, to: Xy) -> f32 {
        (to - self).bearing_deg()
    }

    /// Dot product.
    pub fn dot(self, o: Xy) -> f32 {
        self.x * o.x + self.y * o.y
    }

    /// `self · k`.
    pub fn scale(self, k: f32) -> Xy {
        Xy::new(self.x * k, self.y * k)
    }
}

impl std::ops::Add for Xy {
    type Output = Xy;
    fn add(self, o: Xy) -> Xy {
        Xy::new(self.x + o.x, self.y + o.y)
    }
}

impl std::ops::Sub for Xy {
    type Output = Xy;
    fn sub(self, o: Xy) -> Xy {
        Xy::new(self.x - o.x, self.y - o.y)
    }
}

impl std::ops::AddAssign for Xy {
    fn add_assign(&mut self, o: Xy) {
        self.x += o.x;
        self.y += o.y;
    }
}

/// `deg` wrapped into `[0, 360)`.
pub fn wrap_deg(deg: f32) -> f32 {
    let w = deg.rem_euclid(360.0);
    if w >= 360.0 { 0.0 } else { w }
}

/// The signed turn from `from` to `to`, degrees in `(-180, 180]`: positive
/// is clockwise (to starboard).
pub fn turn_deg(from: f32, to: f32) -> f32 {
    let d = (to - from).rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

/// Mean of two compass bearings (the shorter way round).
pub fn mean_bearing(a: f32, b: f32) -> f32 {
    wrap_deg(a + turn_deg(a, b) / 2.0)
}

/// A straight track from `from` to `to`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    /// Start.
    pub from: Xy,
    /// End.
    pub to: Xy,
}

impl Track {
    /// Length, metres.
    pub fn length(&self) -> f32 {
        self.from.distance(self.to)
    }

    /// Unit direction (north for a zero-length track).
    fn dir(&self) -> Xy {
        let d = self.to - self.from;
        let l = d.length();
        if l > 1e-6 {
            d.scale(1.0 / l)
        } else {
            Xy::new(0.0, 1.0)
        }
    }

    /// Bearing of the track.
    pub fn bearing_deg(&self) -> f32 {
        self.dir().bearing_deg()
    }

    /// Metres along the track of `p`'s projection (negative before `from`).
    pub fn along(&self, p: Xy) -> f32 {
        (p - self.from).dot(self.dir())
    }

    /// Signed cross-track distance of `p`, metres: positive right of the
    /// track (seen facing along it).
    pub fn cross(&self, p: Xy) -> f32 {
        let d = self.dir();
        let rel = p - self.from;
        // Right-hand normal of (dx, dy) in an east/north frame is (dy, -dx).
        rel.x * d.y - rel.y * d.x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearings_follow_the_compass() {
        assert_eq!(Xy::new(0.0, 1.0).bearing_deg(), 0.0);
        assert!((Xy::new(1.0, 0.0).bearing_deg() - 90.0).abs() < 1e-4);
        assert!((Xy::new(0.0, -1.0).bearing_deg() - 180.0).abs() < 1e-4);
        assert!((Xy::new(-1.0, 0.0).bearing_deg() - 270.0).abs() < 1e-4);
        let p = Xy::from_bearing(60.0, 10.0);
        assert!((p.bearing_deg() - 60.0).abs() < 1e-3);
        assert!((p.length() - 10.0).abs() < 1e-4);
    }

    #[test]
    fn turns_take_the_short_way() {
        assert_eq!(turn_deg(350.0, 10.0), 20.0);
        assert_eq!(turn_deg(10.0, 350.0), -20.0);
        assert_eq!(turn_deg(0.0, 180.0), 180.0);
        assert!((mean_bearing(350.0, 10.0) - 0.0).abs() < 1e-4);
        assert!((mean_bearing(80.0, 100.0) - 90.0).abs() < 1e-4);
    }

    #[test]
    fn track_along_and_cross() {
        let t = Track {
            from: Xy::ZERO,
            to: Xy::new(10.0, 0.0),
        };
        assert!((t.bearing_deg() - 90.0).abs() < 1e-4);
        let p = Xy::new(4.0, -3.0);
        assert!((t.along(p) - 4.0).abs() < 1e-5);
        // Facing east, south is to the right.
        assert!((t.cross(p) - 3.0).abs() < 1e-5);
    }
}
