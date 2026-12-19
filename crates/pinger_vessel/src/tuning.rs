//! Tunable numbers of the vessel motion model ([`crate::motion`]).
//!
//! Every constant the motion model uses lives in [`MotionTuning`], which
//! loads from RON with `#[serde(default)]` (missing fields take the
//! defaults below). The Bevy crate registers it as a tunable (P2-08) and
//! calls [`MotionTuning::validate`] on load.
//!
//! Units: SI throughout (kg, N, m, s), except angles a human edits in RON
//! (`*_deg_s`), which are degrees; the motion state itself is in radians.
//! "Fill" is the ballast fill fraction, `0` = tanks empty (lightest),
//! `1` = tanks full (heaviest).
//!
//! # What the defaults give
//! (Computed by [`MotionTuning::steady_speed`]; tests pin them.)
//! * Top speed ahead **3.0 m/s**, crawl (silent running) **≈ 0.86 m/s**,
//!   cavitation from **≈ 2.67 m/s** (throttle 0.8).
//! * Yaw rate **30°/s** at full yaw at any speed, reached within ≈ 1 s.
//! * Negative or positive trim: vertical terminal velocity **1.0 m/s**;
//!   trim plus a flood **≈ 1.67 m/s**; tanks full at 3000 m **≈ 2.15 m/s**.
//! * Neutral fill drifts by **1e-4 fill per metre** of depth (hull
//!   compression): a sub trimmed neutral and then moved 10 m in depth is
//!   off by 20 N and creeps away at ≈ 4 cm/s, faster the further it goes.

use serde::{Deserialize, Serialize};

/// All constants of the vessel motion model. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionTuning {
    // --- mass and propulsion -------------------------------------------
    /// Mass of the sub including entrained water, kg.
    pub mass_kg: f32,
    /// Main thruster force at throttle 1, N (`thrust = throttle · max_thrust_n`).
    pub max_thrust_n: f32,
    /// Quadratic drag along the heading, N per (m/s)².
    pub drag_forward_quadratic: f32,
    /// Linear drag along the heading, N per m/s. Keeps a coasting sub from
    /// drifting on for ever at low speed, where quadratic drag vanishes.
    pub drag_forward_linear: f32,
    /// Quadratic drag across the heading (the keel), N per (m/s)². Much
    /// larger than forward drag, so the sub goes where it points (no strafe).
    pub drag_lateral_quadratic: f32,
    /// Linear drag across the heading, N per m/s.
    pub drag_lateral_linear: f32,
    /// Throttle cap while silent running, `(0, 1]` of full throttle.
    pub crawl_fraction: f32,
    /// The sub cavitates while `|effective throttle| > cavitation_threshold`
    /// (strictly). Upgrades raise it.
    pub cavitation_threshold: f32,

    // --- yaw -----------------------------------------------------------
    /// Yaw rate at full yaw input, degrees per second. Independent of speed.
    pub max_yaw_rate_deg_s: f32,
    /// Time constant of the yaw thrusters spinning up or down, s (0 = instant).
    /// Divided by the cold factor: a cold sub turns in more slowly.
    pub yaw_response_s: f32,

    // --- ballast and buoyancy ------------------------------------------
    /// Net weight per unit of fill above neutral, N. The vertical force is
    /// `buoyancy_n_per_fill · (fill − neutral_fill(z))`, positive = down.
    pub buoyancy_n_per_fill: f32,
    /// Quadratic vertical drag, N per (m/s)².
    pub drag_vertical_quadratic: f32,
    /// Linear vertical drag, N per m/s.
    pub drag_vertical_linear: f32,
    /// Fill that is neutral at the surface (`z = 0`).
    pub neutral_fill_surface: f32,
    /// How much the neutral fill drops per metre of depth (hull compression
    /// makes the sub displace less, so it needs less water to be neutral).
    /// Neutral trim set at one depth is therefore heavy below it and light
    /// above it: depth holding is unstable and needs occasional re-trimming.
    pub neutral_fill_per_m: f32,
    /// Fill offset of positive / negative trim from neutral.
    pub trim_offset: f32,
    /// Ballast pump rate, fill per second (multiplied by the cold factor).
    pub pump_rate: f32,
    /// Depth hold (Q293): with the trim lever at neutral, the pumps' target
    /// is this much fill against each m/s of vertical speed (at most
    /// `trim_offset`). 0: no brake, the sub coasts on drag alone.
    pub hold_gain: f32,
    /// The depth hold rests while the vertical speed is within this, m/s,
    /// so a sub at rest runs no pumps (pump flow is noise).
    pub hold_deadband_mps: f32,
    /// Fill vented at once by a blow (compressed air: loud).
    pub blow_delta: f32,
    /// Fill taken on at once by a flood (vents open: loud).
    pub flood_delta: f32,

    // --- cold ----------------------------------------------------------
    /// At or above this hull temperature, °C, pumps and yaw respond fully.
    pub warm_temp_c: f32,
    /// At or below this hull temperature, °C, they are at `cold_min_factor`.
    pub cold_temp_c: f32,
    /// Response factor when fully cold, `(0, 1]`.
    pub cold_min_factor: f32,

    // --- hull and collisions -------------------------------------------
    /// Hull ellipsoid length along the heading, m.
    pub hull_length_m: f32,
    /// Hull ellipsoid beam (width), m.
    pub hull_beam_m: f32,
    /// Hull ellipsoid height, m.
    pub hull_height_m: f32,
    /// Collision sample rings from bow to stern (poles included as 1 point each).
    pub hull_rings: u32,
    /// Collision samples around each ring.
    pub hull_segments: u32,
    /// Fraction of the normal speed kept (reversed) after an impact.
    pub restitution: f32,
    /// Contacts slower than this, m/s, are resting contact: no bounce, no
    /// impact event (so a sub sitting on the floor does not "impact" every tick).
    pub impact_min_speed: f32,

    // --- numerics ------------------------------------------------------
    /// Longest integration substep, s.
    pub substep_max_s: f32,
    /// Most any hull point may move in one substep, m. Must stay below half
    /// the thinnest wall (a 1-cell wall is 1 m thick) so a push-out never
    /// crosses a wall's mid-plane: this is what prevents tunnelling.
    pub substep_max_travel_m: f32,
    /// Hard cap on substeps per step (only reached at absurd speeds).
    pub max_substeps: u32,
    /// Push-out passes per substep.
    pub contact_iterations: u32,
    /// Extra distance pushed beyond the wall surface, m. The default 0 leaves
    /// the hull exactly on the surface, so a sub resting on rock registers
    /// contact on every substep ([`VesselState::in_contact`](crate::VesselState::in_contact) stays set).
    pub contact_skin_m: f32,
    /// Largest single push-out, m (guards against tiny gradients).
    pub contact_max_push_m: f32,
}

impl Default for MotionTuning {
    fn default() -> Self {
        Self {
            mass_kg: 5000.0,
            // 500 · 3² + 150 · 3 = 4950: top speed 3.0 m/s.
            max_thrust_n: 4950.0,
            drag_forward_quadratic: 500.0,
            drag_forward_linear: 150.0,
            drag_lateral_quadratic: 5000.0,
            drag_lateral_linear: 1500.0,
            crawl_fraction: 0.1,
            cavitation_threshold: 0.8,

            max_yaw_rate_deg_s: 30.0,
            yaw_response_s: 0.25,

            // 0.1 trim · 20000 = 2000 N = 1500 · 1² + 500 · 1: 1.0 m/s.
            buoyancy_n_per_fill: 20000.0,
            drag_vertical_quadratic: 1500.0,
            drag_vertical_linear: 500.0,
            // 0.6 at 3000 m, 0.1 at 8000 m.
            neutral_fill_surface: 0.9,
            neutral_fill_per_m: 1.0e-4,
            trim_offset: 0.1,
            pump_rate: 0.08,
            hold_gain: 0.4,
            hold_deadband_mps: 0.03,
            blow_delta: 0.15,
            flood_delta: 0.15,

            warm_temp_c: 10.0,
            cold_temp_c: 2.0,
            cold_min_factor: 0.25,

            hull_length_m: 6.0,
            hull_beam_m: 3.0,
            hull_height_m: 3.0,
            hull_rings: 12,
            hull_segments: 16,
            restitution: 0.2,
            impact_min_speed: 0.05,

            substep_max_s: 1.0 / 60.0,
            substep_max_travel_m: 0.25,
            max_substeps: 512,
            contact_iterations: 4,
            contact_skin_m: 0.0,
            contact_max_push_m: 0.5,
        }
    }
}

/// Largest allowed distance between neighbouring hull collision samples, m:
/// a 1-cell wall or pillar must not fit between them.
pub const MAX_HULL_SAMPLE_SPACING_M: f32 = 1.0;

impl MotionTuning {
    /// Ballast fill that is neutral at depth `z` (metres, positive down),
    /// clamped to `[0, 1]`.
    pub fn neutral_fill(&self, z: f32) -> f32 {
        (self.neutral_fill_surface - self.neutral_fill_per_m * z).clamp(0.0, 1.0)
    }

    /// Pump and yaw response factor at hull temperature `temp_c` (°C): `1` at
    /// or above [`warm_temp_c`](Self::warm_temp_c), falling linearly to
    /// [`cold_min_factor`](Self::cold_min_factor) at
    /// [`cold_temp_c`](Self::cold_temp_c). A non-finite temperature counts as
    /// fully cold. The hull temperature is owned by the resources model
    /// (P2-06); pass the result as [`MotionInput::cold_factor`](crate::MotionInput::cold_factor).
    pub fn cold_factor(&self, temp_c: f32) -> f32 {
        if !temp_c.is_finite() {
            return self.cold_min_factor;
        }
        let t =
            ((temp_c - self.cold_temp_c) / (self.warm_temp_c - self.cold_temp_c)).clamp(0.0, 1.0);
        self.cold_min_factor + (1.0 - self.cold_min_factor) * t
    }

    /// Maximum yaw rate, radians per second.
    pub fn max_yaw_rate(&self) -> f32 {
        self.max_yaw_rate_deg_s.to_radians()
    }

    /// Steady speed, m/s, under a constant force `force_n` against drag
    /// `linear · v + quadratic · v²` (the positive root).
    pub fn steady_speed(force_n: f32, linear: f32, quadratic: f32) -> f32 {
        let f = force_n.abs();
        if quadratic > 0.0 {
            (-linear + (linear * linear + 4.0 * quadratic * f).sqrt()) / (2.0 * quadratic)
        } else if linear > 0.0 {
            f / linear
        } else {
            f32::INFINITY
        }
    }

    /// Steady speed ahead at `throttle` (effective, `[-1, 1]`), m/s.
    pub fn speed_at_throttle(&self, throttle: f32) -> f32 {
        Self::steady_speed(
            throttle * self.max_thrust_n,
            self.drag_forward_linear,
            self.drag_forward_quadratic,
        )
    }

    /// Top speed ahead (throttle 1), m/s.
    pub fn top_speed(&self) -> f32 {
        self.speed_at_throttle(1.0)
    }

    /// Vertical terminal speed with `excess_fill` fill above (or below) neutral, m/s.
    pub fn terminal_vertical_speed(&self, excess_fill: f32) -> f32 {
        Self::steady_speed(
            excess_fill * self.buoyancy_n_per_fill,
            self.drag_vertical_linear,
            self.drag_vertical_quadratic,
        )
    }

    /// Largest distance between neighbouring hull samples, m (meridian or ring).
    pub fn hull_sample_spacing(&self) -> f32 {
        let a = 0.5 * self.hull_length_m;
        let r = 0.5 * self.hull_beam_m.max(self.hull_height_m);
        // Arc steps bound the chords: along a meridian the ellipse arc per
        // ring is at most π·max(a, r)/rings; around a ring, 2π·r/segments.
        let meridian = std::f32::consts::PI * a.max(r) / self.hull_rings.max(1) as f32;
        let ring = std::f32::consts::TAU * r / self.hull_segments.max(1) as f32;
        meridian.max(ring)
    }

    /// Reject values the model cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("mass_kg", self.mass_kg),
            ("drag_forward_quadratic", self.drag_forward_quadratic),
            ("drag_lateral_quadratic", self.drag_lateral_quadratic),
            ("drag_vertical_quadratic", self.drag_vertical_quadratic),
            ("buoyancy_n_per_fill", self.buoyancy_n_per_fill),
            ("pump_rate", self.pump_rate),
            ("hull_length_m", self.hull_length_m),
            ("hull_beam_m", self.hull_beam_m),
            ("hull_height_m", self.hull_height_m),
            ("substep_max_s", self.substep_max_s),
            ("contact_max_push_m", self.contact_max_push_m),
        ];
        for (name, v) in positive {
            if !(v > 0.0 && v.is_finite()) {
                return Err(format!("{name} {v} must be > 0 and finite"));
            }
        }
        let non_negative = [
            ("max_thrust_n", self.max_thrust_n),
            ("drag_forward_linear", self.drag_forward_linear),
            ("drag_lateral_linear", self.drag_lateral_linear),
            ("drag_vertical_linear", self.drag_vertical_linear),
            ("max_yaw_rate_deg_s", self.max_yaw_rate_deg_s),
            ("yaw_response_s", self.yaw_response_s),
            ("neutral_fill_per_m", self.neutral_fill_per_m),
            ("hold_gain", self.hold_gain),
            ("hold_deadband_mps", self.hold_deadband_mps),
            ("impact_min_speed", self.impact_min_speed),
            ("contact_skin_m", self.contact_skin_m),
        ];
        for (name, v) in non_negative {
            if !(v >= 0.0 && v.is_finite()) {
                return Err(format!("{name} {v} must be >= 0 and finite"));
            }
        }
        let unit = [
            ("cavitation_threshold", self.cavitation_threshold),
            ("neutral_fill_surface", self.neutral_fill_surface),
            ("trim_offset", self.trim_offset),
            ("blow_delta", self.blow_delta),
            ("flood_delta", self.flood_delta),
            ("restitution", self.restitution),
        ];
        for (name, v) in unit {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{name} {v} outside [0, 1]"));
            }
        }
        for (name, v) in [
            ("crawl_fraction", self.crawl_fraction),
            ("cold_min_factor", self.cold_min_factor),
        ] {
            if !(v > 0.0 && v <= 1.0) {
                return Err(format!("{name} {v} outside (0, 1]"));
            }
        }
        if !(self.warm_temp_c > self.cold_temp_c
            && self.warm_temp_c.is_finite()
            && self.cold_temp_c.is_finite())
        {
            return Err(format!(
                "warm_temp_c {} must be above cold_temp_c {}",
                self.warm_temp_c, self.cold_temp_c
            ));
        }
        if self.hull_rings < 2 || self.hull_segments < 3 {
            return Err(format!(
                "hull_rings {} must be >= 2 and hull_segments {} >= 3",
                self.hull_rings, self.hull_segments
            ));
        }
        let spacing = self.hull_sample_spacing();
        if spacing > MAX_HULL_SAMPLE_SPACING_M {
            return Err(format!(
                "hull samples {spacing:.2} m apart; at most {MAX_HULL_SAMPLE_SPACING_M} m \
                 (raise hull_rings / hull_segments)"
            ));
        }
        if !(self.substep_max_travel_m > 0.0 && self.substep_max_travel_m < 0.5) {
            return Err(format!(
                "substep_max_travel_m {} outside (0, 0.5): must stay below half a 1-cell wall",
                self.substep_max_travel_m
            ));
        }
        if self.contact_skin_m >= self.substep_max_travel_m {
            return Err(format!(
                "contact_skin_m {} must be below substep_max_travel_m {}",
                self.contact_skin_m, self.substep_max_travel_m
            ));
        }
        if self.max_substeps == 0 || self.contact_iterations == 0 {
            return Err("max_substeps and contact_iterations must be >= 1".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_abs_diff_eq;

    #[test]
    fn defaults_validate_and_give_the_documented_numbers() {
        let t = MotionTuning::default();
        t.validate().expect("defaults are valid");
        assert_abs_diff_eq!(t.top_speed(), 3.0, epsilon = 1e-5);
        assert_abs_diff_eq!(t.speed_at_throttle(t.crawl_fraction), 0.856, epsilon = 1e-3);
        assert_abs_diff_eq!(
            t.speed_at_throttle(t.cavitation_threshold),
            2.668,
            epsilon = 1e-3
        );
        assert_abs_diff_eq!(
            t.terminal_vertical_speed(t.trim_offset),
            1.0,
            epsilon = 1e-5
        );
        assert_abs_diff_eq!(
            t.terminal_vertical_speed(t.trim_offset + t.flood_delta),
            1.667,
            epsilon = 1e-3
        );
        assert_abs_diff_eq!(
            t.terminal_vertical_speed(1.0 - t.neutral_fill(3000.0)),
            2.149,
            epsilon = 1e-3
        );
        assert_abs_diff_eq!(t.neutral_fill(3000.0), 0.6, epsilon = 1e-6);
        assert!(t.hull_sample_spacing() <= MAX_HULL_SAMPLE_SPACING_M);
    }

    #[test]
    fn validate_rejects_bad_values() {
        let bad = [
            MotionTuning {
                mass_kg: 0.0,
                ..Default::default()
            },
            MotionTuning {
                crawl_fraction: 0.0,
                ..Default::default()
            },
            MotionTuning {
                cavitation_threshold: f32::NAN,
                ..Default::default()
            },
            MotionTuning {
                hull_rings: 3,
                ..Default::default()
            },
            MotionTuning {
                substep_max_travel_m: 0.5,
                ..Default::default()
            },
            MotionTuning {
                warm_temp_c: 1.0,
                ..Default::default()
            },
            MotionTuning {
                restitution: 1.5,
                ..Default::default()
            },
        ];
        for t in bad {
            assert!(t.validate().is_err(), "{t:?}");
        }
    }

    #[test]
    fn cold_factor_ramps_between_the_temperatures() {
        let t = MotionTuning::default();
        assert_eq!(t.cold_factor(20.0), 1.0);
        assert_eq!(t.cold_factor(t.warm_temp_c), 1.0);
        assert_eq!(t.cold_factor(t.cold_temp_c), t.cold_min_factor);
        assert_eq!(t.cold_factor(-5.0), t.cold_min_factor);
        assert_eq!(t.cold_factor(f32::NAN), t.cold_min_factor);
        let mid = t.cold_factor(0.5 * (t.warm_temp_c + t.cold_temp_c));
        assert_abs_diff_eq!(mid, 0.5 * (1.0 + t.cold_min_factor), epsilon = 1e-6);
    }

    #[test]
    fn ron_round_trip_and_missing_fields_default() {
        let t = MotionTuning::default();
        let text = ron::to_string(&t).expect("serialise");
        let back: MotionTuning = ron::from_str(&text).expect("parse");
        assert_eq!(back, t);
        let partial: MotionTuning = ron::from_str("(max_thrust_n: 1000.0)").expect("parse");
        assert_eq!(partial.max_thrust_n, 1000.0);
        assert_eq!(partial.mass_kg, t.mass_kg);
    }
}
