//! Vessel motion: heading, throttle, cavitation, ballast, buoyancy, collisions.
//!
//! [`step`] advances a [`VesselState`] by `dt` seconds under a
//! [`MotionInput`], against any terrain [`DensityField`], with the constants
//! of a [`MotionTuning`]. It is pure and deterministic: the same state,
//! input, field, tuning and `dt` give bit-identical results (all `f32`, no
//! hidden state, a fixed operation order). The Bevy bridge (P2-08) calls it
//! once per fixed tick (`FIXED_TICK_HZ`).
//!
//! # Conventions
//! * Position is a [`TrenchPos`]: `x` east, `y` north, `z` **depth, positive
//!   down**, metres. Velocity uses the same axes, m/s.
//! * **Heading** is a compass angle in **radians**: `0` = north, clockwise
//!   positive (`π/2` = east), kept in `[0, 2π)`. Forward is
//!   `(sin h, cos h)`, starboard `(cos h, −sin h)`.
//! * Yaw input and yaw rate are positive clockwise (to starboard).
//!
//! # Horizontal motion
//! Thrust `throttle · max_thrust_n` acts along the heading. Drag is
//! anisotropic: weak along the heading, strong across it (the keel), each
//! `linear · v + quadratic · v²`, so the sub goes where it points (heading +
//! throttle, no strafe; review B2). The yaw thrusters drive the yaw rate
//! toward `yaw · max_yaw_rate`, independent of speed, with a short spin-up
//! (`yaw_response_s`). With thrusters off there is no thrust and no yaw.
//!
//! **Effective throttle** is the commanded throttle clamped to `[-1, 1]`,
//! zero with the thrusters off, and capped at `±crawl_fraction` while silent
//! running. It is stored in [`VesselState::throttle`] for the resources and
//! noise models. **Cavitation** uses the effective throttle: the propeller
//! cavitates when it actually turns fast, `|throttle| > cavitation_threshold`
//! (strictly greater), so silent running never cavitates.
//!
//! # Ballast and buoyancy
//! The fill fraction `b` (`0` empty/light, `1` full/heavy) gives a vertical
//! force `buoyancy_n_per_fill · (b − neutral_fill(z))`, positive = down,
//! against vertical drag (terminal velocity). The neutral fill drops slowly
//! with depth (hull compression), so a sub trimmed neutral at one depth is
//! heavy below it and light above it: neutral is an unstable balance.
//!
//! * **Trim calibration.** The state remembers
//!   [`neutral_trim`](VesselState::neutral_trim): the fill the trim computer
//!   believes is neutral. It is set to `neutral_fill(z)` at the current depth
//!   whenever the trim lever **changes** and whenever
//!   [`MotionInput::retrim`] is set. The pumps' target is
//!   `neutral_trim + offset` with offset `−trim_offset` / `0` / `+trim_offset`
//!   for positive / neutral / negative trim.
//! * **Depth hold (Q293).** With the lever at neutral the trim computer
//!   brakes: while the sub moves vertically faster than `hold_deadband_mps`
//!   it keeps calibrating to the depth it is passing and sets the pumps'
//!   target `hold_gain · v_z` fill against the motion (at most
//!   `trim_offset`). So neutral means "stop here": from the lever's full
//!   vertical speed the sub stops in about 2 m and 3 s, where coasting on
//!   drag alone took over 5 m and 18 s (the lead's second dive: 19 retrims
//!   near a recorder whose reach is 6 m). The braking is pump work, so it is
//!   heard like any other. Inside the deadband the pumps rest, and the sub
//!   holds within a metre for minutes; over longer the unstable balance
//!   still creeps and a `retrim` corrects it. `hold_gain` 0 switches the
//!   brake off (the lever then only calibrates, as before Q293).
//! * **Pumps** move `b` toward the target at `pump_rate · cold_factor` fill/s.
//!   They are noisy while moving: [`VesselState::pump_flow`] is their signed
//!   rate (fill/s, positive = taking water on) averaged over the last step.
//! * **Blow / flood** change `b` by `∓blow_delta` / `+flood_delta` at once (a
//!   loud burst, reported in [`StepEvents`]). They shift `neutral_trim` by the
//!   same amount, so the pumps do not quietly undo them: after a flood the
//!   sub stays heavy and sinks silently (the GDD's thermocline drop) until
//!   the pilot re-trims, which runs the (loud) pumps back. For the same
//!   reason they switch the depth hold off
//!   ([`depth_hold`](VesselState::depth_hold)) until the next calibration
//!   (a lever change or a `retrim`).
//!
//! # Cold
//! The hull temperature belongs to the resources model (P2-06). `step` takes
//! a response factor instead, [`MotionInput::cold_factor`] (from
//! [`MotionTuning::cold_factor`]), which scales the pump rate and the yaw
//! spin-up rate. Blow and flood stay instant.
//!
//! # Collisions
//! The hull is an ellipsoid (`hull_length_m` along the heading, `hull_beam_m`
//! across, `hull_height_m` tall) sampled at fixed points on its surface. After
//! each substep, a sample in rock (density at or above the threshold) is pushed
//! out along `−gradient` by its linearised depth `(d − threshold) / |∇d|`,
//! deepest first, and the velocity's component into the wall is reflected
//! with `restitution` (impacts slower than `impact_min_speed` just stop:
//! resting contact). The fastest impact of a step is reported. Samples deep
//! in uniform rock (zero gradient) cannot be resolved and are ignored: a sub
//! placed inside rock moves through it until it reaches a surface.
//!
//! **No tunnelling.** A step is split into substeps so that no hull point
//! moves more than `substep_max_travel_m` (< 0.5 m) per substep, counting
//! translation, acceleration and rotation. A 1-cell wall is 1 m thick in the
//! field, and the samples are at most [`MAX_HULL_SAMPLE_SPACING_M`] apart, so
//! a sample that enters a wall is caught before it reaches the wall's
//! mid-plane, where the gradient still points back the way it came.
//!
//! [`MAX_HULL_SAMPLE_SPACING_M`]: crate::tuning::MAX_HULL_SAMPLE_SPACING_M

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};
use pinger_core::units::SOLID_DENSITY_THRESHOLD;
use pinger_core::{DensityField, TrenchPos};
use serde::{Deserialize, Serialize};

use crate::systems::TrimState;
use crate::tuning::MotionTuning;

/// Gradients shorter than this, 1/m, give no usable push-out direction.
const MIN_GRADIENT: f32 = 1e-6;

/// The sub's physical state. Hash every field by bit pattern for replays.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VesselState {
    /// Hull centre, metres (`z` depth, positive down).
    pub pos: TrenchPos,
    /// Velocity, m/s (`x` east, `y` north, `z` down).
    pub vel: Vec3,
    /// Compass heading, radians, `[0, 2π)`, 0 = north, clockwise positive.
    pub heading: f32,
    /// Yaw rate, radians per second, positive clockwise.
    pub yaw_rate: f32,
    /// Effective throttle of the last step, `[-1, 1]` (see the module docs).
    pub throttle: f32,
    /// Whether the propeller cavitated in the last step.
    pub cavitating: bool,
    /// Ballast fill fraction, `[0, 1]`.
    pub ballast: f32,
    /// The fill the trim computer takes as neutral (module docs).
    pub neutral_trim: f32,
    /// The trim lever position seen last step (changes re-calibrate).
    pub trim: TrimState,
    /// Whether the neutral lever brakes vertical motion (Q293, module
    /// docs): on from every calibration, off from a blow or a flood.
    pub depth_hold: bool,
    /// Pump flow over the last step, fill per second, positive = flooding.
    /// Non-zero means the pumps ran (noisy).
    pub pump_flow: f32,
    /// Whether the hull touched rock in the last step.
    pub in_contact: bool,
}

impl Default for VesselState {
    fn default() -> Self {
        Self::new(TrenchPos::default(), 0.0, &MotionTuning::default())
    }
}

impl VesselState {
    /// A sub at rest at `pos`, facing `heading` (radians, compass), trimmed
    /// neutral for that depth.
    pub fn new(pos: TrenchPos, heading: f32, tuning: &MotionTuning) -> Self {
        let neutral = tuning.neutral_fill(pos.z);
        Self {
            pos,
            vel: Vec3::ZERO,
            heading: wrap_heading(heading),
            yaw_rate: 0.0,
            throttle: 0.0,
            cavitating: false,
            ballast: neutral,
            neutral_trim: neutral,
            trim: TrimState::Neutral,
            depth_hold: true,
            pump_flow: 0.0,
            in_contact: false,
        }
    }

    /// Unit vector along the heading, `(x east, y north)`.
    pub fn forward(&self) -> Vec2 {
        let (s, c) = self.heading.sin_cos();
        Vec2::new(s, c)
    }

    /// Heading in compass degrees, `[0, 360)`.
    pub fn heading_deg(&self) -> f32 {
        self.heading.to_degrees()
    }

    /// Whether the depth hold is braking now (Q293): the lever at neutral,
    /// the hold on, and the sub moving vertically faster than the deadband.
    pub fn braking(&self, tuning: &MotionTuning) -> bool {
        self.trim == TrimState::Neutral
            && self.depth_hold
            && tuning.hold_gain > 0.0
            && self.vel.z.abs() > tuning.hold_deadband_mps
    }

    /// The fill the pumps are driving toward.
    pub fn ballast_target(&self, tuning: &MotionTuning) -> f32 {
        let brake = if self.braking(tuning) {
            (-tuning.hold_gain * self.vel.z).clamp(-tuning.trim_offset, tuning.trim_offset)
        } else {
            0.0
        };
        (self.neutral_trim + trim_offset(self.trim, tuning) + brake).clamp(0.0, 1.0)
    }
}

/// The pilot's demands for one step. Levers are absolute; `retrim`, `blow`
/// and `flood` are one-shot (set them on one step only).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionInput {
    /// Throttle in `[-1, 1]`, positive ahead. Clamped; NaN counts as 0.
    pub throttle: f32,
    /// Yaw in `[-1, 1]`, positive clockwise. Clamped; NaN counts as 0.
    pub yaw: f32,
    /// Trim lever. A change re-calibrates neutral at the current depth.
    pub trim: TrimState,
    /// Re-calibrate neutral at the current depth without moving the lever.
    pub retrim: bool,
    /// Blow ballast this step.
    pub blow: bool,
    /// Flood ballast this step.
    pub flood: bool,
    /// Silent running: throttle capped at `crawl_fraction`.
    pub silent_running: bool,
    /// Thrusters (main and yaw) powered.
    pub thrusters: bool,
    /// Pump and yaw response factor, `(0, 1]`, from
    /// [`MotionTuning::cold_factor`] of the hull temperature (P2-06).
    /// `1` = warm. Clamped to `[0, 1]`; NaN counts as 1.
    pub cold_factor: f32,
}

impl Default for MotionInput {
    fn default() -> Self {
        Self {
            throttle: 0.0,
            yaw: 0.0,
            trim: TrimState::Neutral,
            retrim: false,
            blow: false,
            flood: false,
            silent_running: false,
            thrusters: true,
            cold_factor: 1.0,
        }
    }
}

/// A hull impact.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Impact {
    /// Speed into the wall along its normal just before the hit, m/s (> 0).
    pub speed: f32,
    /// Unit wall normal, pointing out of the rock.
    pub normal: Vec3,
    /// Hull point that hit, metres.
    pub point: TrenchPos,
}

/// What happened during one [`step`] that the noise, resources and damage
/// models need beyond the state.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct StepEvents {
    /// A blow fired: the fill actually vented (may be 0 with empty tanks).
    pub blow: Option<f32>,
    /// A flood fired: the fill actually taken on (may be 0 with full tanks).
    pub flood: Option<f32>,
    /// Fill moved by the pumps this step, signed (positive = flooding).
    pub pumped: f32,
    /// The fastest impact this step, if any reached `impact_min_speed`.
    pub impact: Option<Impact>,
    /// Number of substeps taken (diagnostics).
    pub substeps: u32,
}

/// Advance `state` by `dt` seconds. See the [module docs](self).
///
/// A `dt` that is not finite and positive changes nothing.
pub fn step(
    state: &mut VesselState,
    input: &MotionInput,
    field: &dyn DensityField,
    tuning: &MotionTuning,
    dt: f32,
) -> StepEvents {
    let mut events = StepEvents::default();
    if !(dt > 0.0 && dt.is_finite()) {
        return events;
    }

    // --- levers --------------------------------------------------------
    let throttle = effective_throttle(input, tuning);
    let yaw_demand = if input.thrusters {
        unit(input.yaw)
    } else {
        0.0
    };
    let cold = if input.cold_factor.is_nan() {
        1.0
    } else {
        input.cold_factor.clamp(0.0, 1.0)
    };
    state.throttle = throttle;
    state.cavitating = throttle.abs() > tuning.cavitation_threshold;

    if input.trim != state.trim || input.retrim {
        state.trim = input.trim;
        state.neutral_trim = tuning.neutral_fill(state.pos.z);
        state.depth_hold = true;
    }

    // --- impulses (before the pumps, so they act on this step) ----------
    if input.blow {
        let new = (state.ballast - tuning.blow_delta).max(0.0);
        let vented = state.ballast - new;
        state.ballast = new;
        state.neutral_trim = (state.neutral_trim - vented).clamp(0.0, 1.0);
        state.depth_hold = false;
        events.blow = Some(vented);
    }
    if input.flood {
        let new = (state.ballast + tuning.flood_delta).min(1.0);
        let taken = new - state.ballast;
        state.ballast = new;
        state.neutral_trim = (state.neutral_trim + taken).clamp(0.0, 1.0);
        state.depth_hold = false;
        events.flood = Some(taken);
    }

    // --- substeps ---------------------------------------------------------
    let hull = hull_samples(tuning);
    let yaw_target = yaw_demand * tuning.max_yaw_rate();
    let pump_max = tuning.pump_rate * cold;
    // The depth hold (Q293) calibrates to the depth it is braking through.
    if state.braking(tuning) {
        state.neutral_trim = tuning.neutral_fill(state.pos.z);
    }
    let target = state.ballast_target(tuning);
    let inv_mass = 1.0 / tuning.mass_kg;
    // Bounds for the substep size: the largest external acceleration and the
    // fastest any hull point can move through rotation.
    let a_max = (tuning.max_thrust_n + tuning.buoyancy_n_per_fill) * inv_mass;
    let reach = 0.5
        * tuning
            .hull_length_m
            .max(tuning.hull_beam_m)
            .max(tuning.hull_height_m);
    let spin_max = state.yaw_rate.abs().max(tuning.max_yaw_rate()) * reach;

    let mut remaining = dt;
    let mut contact = false;
    let mut pumped = 0.0;
    while remaining > 0.0 && events.substeps < tuning.max_substeps {
        let speed_bound = state.vel.length() + tuning.substep_max_s * a_max + spin_max;
        let mut h = remaining.min(tuning.substep_max_s);
        if speed_bound > 0.0 {
            h = h.min(tuning.substep_max_travel_m / speed_bound);
        }
        // The last allowed substep takes whatever is left.
        if events.substeps + 1 == tuning.max_substeps {
            h = remaining;
        }
        remaining -= h;
        events.substeps += 1;

        // Yaw thrusters spin up toward the demand (slower when cold).
        let k = if tuning.yaw_response_s > 0.0 {
            (h * cold / tuning.yaw_response_s).min(1.0)
        } else {
            1.0
        };
        state.yaw_rate += (yaw_target - state.yaw_rate) * k;
        state.heading = wrap_heading(state.heading + state.yaw_rate * h);

        // Pumps.
        let delta = (target - state.ballast).clamp(-pump_max * h, pump_max * h);
        state.ballast = (state.ballast + delta).clamp(0.0, 1.0);
        pumped += delta;

        // Forces, then drag semi-implicitly (stable for any h, never flips
        // the sign of a velocity component, exact terminal velocities).
        let (s, c) = state.heading.sin_cos();
        let fwd = Vec3::new(s, c, 0.0);
        let stbd = Vec3::new(c, -s, 0.0);
        // The quadratic drag uses the speed at the start of the substep, so a
        // steady state solves `linear · v + quadratic · v² = force` exactly.
        let (u0, w0, vz0) = (state.vel.dot(fwd), state.vel.dot(stbd), state.vel.z);
        let excess = state.ballast - tuning.neutral_fill(state.pos.z);
        let u = (u0 + h * throttle * tuning.max_thrust_n * inv_mass)
            / (1.0
                + h * (tuning.drag_forward_linear + tuning.drag_forward_quadratic * u0.abs())
                    * inv_mass);
        let w = w0
            / (1.0
                + h * (tuning.drag_lateral_linear + tuning.drag_lateral_quadratic * w0.abs())
                    * inv_mass);
        let vz = (vz0 + h * excess * tuning.buoyancy_n_per_fill * inv_mass)
            / (1.0
                + h * (tuning.drag_vertical_linear + tuning.drag_vertical_quadratic * vz0.abs())
                    * inv_mass);
        state.vel = fwd * u + stbd * w + Vec3::Z * vz;

        let p = Vec3::new(state.pos.x, state.pos.y, state.pos.z) + state.vel * h;
        state.pos = TrenchPos::new(p.x, p.y, p.z);

        contact |= resolve_contacts(state, field, tuning, &hull, &mut events);
    }

    state.pump_flow = pumped / dt;
    state.in_contact = contact;
    events.pumped = pumped;
    events
}

/// The throttle the motors actually apply (module docs).
pub fn effective_throttle(input: &MotionInput, tuning: &MotionTuning) -> f32 {
    if !input.thrusters {
        return 0.0;
    }
    let t = unit(input.throttle);
    if input.silent_running {
        t.clamp(-tuning.crawl_fraction, tuning.crawl_fraction)
    } else {
        t
    }
}

/// Clamp to `[-1, 1]`, NaN to 0.
fn unit(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(-1.0, 1.0) }
}

fn wrap_heading(h: f32) -> f32 {
    if !h.is_finite() {
        return 0.0;
    }
    let w = h.rem_euclid(TAU);
    // rem_euclid can round up to exactly TAU for tiny negative inputs.
    if w >= TAU { 0.0 } else { w }
}

fn trim_offset(trim: TrimState, tuning: &MotionTuning) -> f32 {
    match trim {
        TrimState::Positive => -tuning.trim_offset,
        TrimState::Neutral => 0.0,
        TrimState::Negative => tuning.trim_offset,
    }
}

/// Hull sample points in the hull frame `(forward, starboard, down)`, metres:
/// rings of constant polar angle about the long axis, bow and stern poles
/// included once each.
fn hull_samples(tuning: &MotionTuning) -> Vec<Vec3> {
    let a = 0.5 * tuning.hull_length_m;
    let b = 0.5 * tuning.hull_beam_m;
    let c = 0.5 * tuning.hull_height_m;
    let rings = tuning.hull_rings.max(2);
    let segments = tuning.hull_segments.max(3);
    let mut points = Vec::with_capacity(((rings - 1) * segments + 2) as usize);
    points.push(Vec3::new(a, 0.0, 0.0));
    for i in 1..rings {
        let (st, ct) = (PI * i as f32 / rings as f32).sin_cos();
        for j in 0..segments {
            let (sp, cp) = (TAU * j as f32 / segments as f32).sin_cos();
            points.push(Vec3::new(a * ct, b * st * cp, c * st * sp));
        }
    }
    points.push(Vec3::new(-a, 0.0, 0.0));
    points
}

/// Push the hull out of rock and bounce the velocity. Returns whether any
/// sample touched rock.
fn resolve_contacts(
    state: &mut VesselState,
    field: &dyn DensityField,
    tuning: &MotionTuning,
    hull: &[Vec3],
    events: &mut StepEvents,
) -> bool {
    let mut touched = false;
    for _ in 0..tuning.contact_iterations {
        let (s, c) = state.heading.sin_cos();
        let fwd = Vec3::new(s, c, 0.0);
        let stbd = Vec3::new(c, -s, 0.0);
        let centre = Vec3::new(state.pos.x, state.pos.y, state.pos.z);

        // Deepest resolvable sample (first one wins ties: stable order).
        let mut deepest: Option<(f32, Vec3, Vec3)> = None;
        for local in hull {
            let p = centre + fwd * local.x + stbd * local.y + Vec3::Z * local.z;
            let tp = TrenchPos::new(p.x, p.y, p.z);
            let d = field.density(tp);
            if d.is_nan() || d < SOLID_DENSITY_THRESHOLD {
                continue;
            }
            let g = field.gradient(tp);
            let len = g.length();
            if !(len > MIN_GRADIENT && len.is_finite()) {
                continue;
            }
            let depth = (d - SOLID_DENSITY_THRESHOLD) / len;
            if deepest.is_none_or(|(best, _, _)| depth > best) {
                deepest = Some((depth, -g / len, p));
            }
        }
        let Some((depth, normal, point)) = deepest else {
            break;
        };
        touched = true;

        let push = (depth + tuning.contact_skin_m).min(tuning.contact_max_push_m);
        let p = centre + normal * push;
        state.pos = TrenchPos::new(p.x, p.y, p.z);

        let vn = state.vel.dot(normal);
        if vn < 0.0 {
            let speed = -vn;
            if speed >= tuning.impact_min_speed {
                state.vel -= (1.0 + tuning.restitution) * vn * normal;
                if events.impact.is_none_or(|i| speed > i.speed) {
                    events.impact = Some(Impact {
                        speed,
                        normal,
                        point: TrenchPos::new(point.x, point.y, point.z),
                    });
                }
            } else {
                state.vel -= vn * normal;
            }
        }
    }
    touched
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::{assert_abs_diff_eq, assert_relative_eq};
    use glam::IVec3;
    use pinger_core::{Cell, MaterialId};
    use pinger_trench::TrenchSectorVolume;
    use proptest::prelude::*;
    use std::f32::consts::FRAC_PI_2;

    const DT: f32 = 1.0 / 60.0;
    const Z0: f32 = 3000.0;

    /// Open water everywhere (no collisions).
    struct OpenWater;

    impl DensityField for OpenWater {
        fn density(&self, _: TrenchPos) -> f32 {
            0.0
        }
        fn gradient(&self, _: TrenchPos) -> Vec3 {
            Vec3::ZERO
        }
    }

    fn tuning() -> MotionTuning {
        MotionTuning::default()
    }

    fn sub_at(x: f32, y: f32, z: f32, heading: f32) -> VesselState {
        VesselState::new(TrenchPos::new(x, y, z), heading, &tuning())
    }

    /// Run `seconds` of fixed ticks with `input`; returns all events.
    fn run(
        state: &mut VesselState,
        input: &MotionInput,
        field: &dyn DensityField,
        seconds: f32,
        dt: f32,
    ) -> Vec<StepEvents> {
        let t = tuning();
        let n = (seconds / dt).round() as usize;
        (0..n).map(|_| step(state, input, field, &t, dt)).collect()
    }

    fn water_sector(w: u32, h: u32, slices: u32) -> TrenchSectorVolume {
        TrenchSectorVolume::new(w, h, slices, Z0, Cell::WATER)
    }

    fn rock() -> Cell {
        Cell::solid(MaterialId::Rock)
    }

    #[test]
    fn heading_is_compass_radians() {
        let east = sub_at(0.0, 0.0, Z0, FRAC_PI_2);
        assert_abs_diff_eq!(east.forward().x, 1.0, epsilon = 1e-6);
        assert_abs_diff_eq!(east.heading_deg(), 90.0, epsilon = 1e-4);
        assert_eq!(sub_at(0.0, 0.0, Z0, -FRAC_PI_2).heading, 1.5 * PI);
        // Positive yaw turns clockwise: north toward east.
        let mut s = sub_at(0.0, 0.0, Z0, 0.0);
        let input = MotionInput {
            yaw: 1.0,
            ..Default::default()
        };
        run(&mut s, &input, &OpenWater, 1.0, DT);
        assert!(s.heading > 0.0 && s.heading < FRAC_PI_2);
    }

    #[test]
    fn full_throttle_reaches_top_speed_along_the_heading() {
        let t = tuning();
        let mut s = sub_at(0.0, 0.0, Z0, FRAC_PI_2);
        let input = MotionInput {
            throttle: 1.0,
            ..Default::default()
        };
        run(&mut s, &input, &OpenWater, 30.0, DT);
        assert_relative_eq!(s.vel.x, t.top_speed(), max_relative = 1e-4);
        assert_abs_diff_eq!(s.vel.y, 0.0, epsilon = 1e-5);
        assert_abs_diff_eq!(s.pos.z, Z0, epsilon = 1e-3);
    }

    #[test]
    fn yaw_rate_is_independent_of_speed() {
        let input = MotionInput {
            yaw: 1.0,
            ..Default::default()
        };
        let mut still = sub_at(0.0, 0.0, Z0, 0.0);
        let mut fast = still;
        fast.vel = Vec3::new(0.0, tuning().top_speed(), 0.0);
        let fast_input = MotionInput {
            throttle: 1.0,
            ..input
        };
        for _ in 0..120 {
            step(&mut still, &input, &OpenWater, &tuning(), DT);
            step(&mut fast, &fast_input, &OpenWater, &tuning(), DT);
            assert_eq!(still.yaw_rate.to_bits(), fast.yaw_rate.to_bits());
            assert_eq!(still.heading.to_bits(), fast.heading.to_bits());
        }
        assert_relative_eq!(still.yaw_rate, tuning().max_yaw_rate(), max_relative = 1e-3);
    }

    #[test]
    fn turning_at_speed_carries_the_velocity_round() {
        // No strafe: after a 90° turn the sub moves along its new heading.
        let mut s = sub_at(0.0, 0.0, Z0, 0.0);
        let throttle = MotionInput {
            throttle: 1.0,
            ..Default::default()
        };
        run(&mut s, &throttle, &OpenWater, 20.0, DT);
        let turn = MotionInput {
            yaw: 1.0,
            ..throttle
        };
        while s.heading < FRAC_PI_2 {
            step(&mut s, &turn, &OpenWater, &tuning(), DT);
        }
        run(&mut s, &throttle, &OpenWater, 10.0, DT);
        let along = s.vel.truncate().dot(s.forward());
        let across = s.vel.truncate().perp_dot(s.forward()).abs();
        assert!(across < 0.02 * along, "along {along}, across {across}");
    }

    #[test]
    fn silent_running_caps_throttle() {
        let t = tuning();
        let mut s = sub_at(0.0, 0.0, Z0, 0.0);
        let input = MotionInput {
            throttle: 1.0,
            silent_running: true,
            ..Default::default()
        };
        run(&mut s, &input, &OpenWater, 60.0, DT);
        assert_eq!(s.throttle, t.crawl_fraction);
        assert!(!s.cavitating);
        assert_relative_eq!(
            s.vel.y,
            t.speed_at_throttle(t.crawl_fraction),
            max_relative = 1e-4
        );
        let reverse = MotionInput {
            throttle: -1.0,
            ..input
        };
        step(&mut s, &reverse, &OpenWater, &t, DT);
        assert_eq!(s.throttle, -t.crawl_fraction);
        // Thrusters off: nothing, whatever the lever says.
        let off = MotionInput {
            thrusters: false,
            silent_running: false,
            ..input
        };
        step(&mut s, &off, &OpenWater, &t, DT);
        assert_eq!(s.throttle, 0.0);
    }

    #[test]
    fn cavitation_starts_exactly_at_the_threshold() {
        let t = tuning();
        let mut s = sub_at(0.0, 0.0, Z0, 0.0);
        let at = |throttle: f32, s: &mut VesselState| {
            let input = MotionInput {
                throttle,
                ..Default::default()
            };
            step(s, &input, &OpenWater, &t, DT);
            s.cavitating
        };
        let limit = t.cavitation_threshold;
        assert!(!at(limit, &mut s), "at the threshold: not yet");
        assert!(at(limit.next_up(), &mut s), "just above: cavitating");
        assert!(!at(limit.next_down(), &mut s));
        assert!(at(-limit.next_up(), &mut s), "astern too");
        // A raised threshold (upgrade) moves the onset.
        let upgraded = MotionTuning {
            cavitation_threshold: 0.95,
            ..t.clone()
        };
        let input = MotionInput {
            throttle: 0.9,
            ..Default::default()
        };
        step(&mut s, &input, &OpenWater, &upgraded, DT);
        assert!(!s.cavitating);
    }

    #[test]
    fn negative_trim_reaches_terminal_velocity_within_ten_seconds() {
        let t = tuning();
        let mut s = sub_at(0.0, 0.0, Z0, 0.0);
        let input = MotionInput {
            trim: TrimState::Negative,
            ..Default::default()
        };
        let v_t = t.terminal_vertical_speed(t.trim_offset);
        let mut reached = None;
        for i in 1..=(30.0 / DT) as usize {
            step(&mut s, &input, &OpenWater, &t, DT);
            if reached.is_none() && s.vel.z >= 0.95 * v_t {
                reached = Some(i as f32 * DT);
            }
        }
        let reached = reached.expect("reaches terminal velocity");
        assert!(reached <= 10.0, "95 % of terminal after {reached} s");
        // The drift of the neutral fill with depth adds a little as it sinks.
        assert_relative_eq!(s.vel.z, v_t, max_relative = 0.05);
        // Positive trim rises the same way.
        let mut up = sub_at(0.0, 0.0, Z0, 0.0);
        let rise = MotionInput {
            trim: TrimState::Positive,
            ..Default::default()
        };
        run(&mut up, &rise, &OpenWater, 10.0, DT);
        assert!(up.vel.z <= -0.95 * v_t * 0.95, "rising at {}", up.vel.z);
    }

    /// Q293: the neutral lever is "stop here". From the lever's full
    /// vertical speed the sub stops in about 2 m and holds within a metre
    /// for a minute with no correction, and at rest the pumps are silent.
    #[test]
    fn the_neutral_lever_brakes_and_holds_the_depth() {
        let t = tuning();
        for (lever, sign) in [(TrimState::Negative, 1.0), (TrimState::Positive, -1.0)] {
            let mut s = sub_at(0.0, 0.0, Z0 + 50.0, 0.0);
            let moving = MotionInput {
                trim: lever,
                ..Default::default()
            };
            run(&mut s, &moving, &OpenWater, 10.0, DT);
            assert!(sign * s.vel.z > 0.9, "moving at {}", s.vel.z);
            let z_neutral = s.pos.z;
            let neutral = MotionInput::default();
            // It brakes with the pumps: heard, like any pump work.
            let ev = run(&mut s, &neutral, &OpenWater, 4.0, DT);
            assert!(ev.iter().any(|e| e.pumped != 0.0));
            assert!(s.vel.z.abs() < 0.05, "still moving at {}", s.vel.z);
            let stop = sign * (s.pos.z - z_neutral);
            assert!((0.5..2.5).contains(&stop), "{lever:?}: stopped in {stop} m");
            // Then it stays: within a metre for a minute, the pumps at rest.
            run(&mut s, &neutral, &OpenWater, 2.0, DT);
            let z_held = s.pos.z;
            let mut worst: f32 = 0.0;
            for _ in 0..(60.0 / DT) as usize {
                let ev = step(&mut s, &neutral, &OpenWater, &t, DT);
                assert_eq!(ev.pumped, 0.0, "pumps at rest");
                assert_eq!(s.pump_flow, 0.0);
                worst = worst.max((s.pos.z - z_held).abs());
            }
            assert!(worst <= 1.0, "{lever:?}: strayed {worst} m in 60 s");
        }
    }

    /// Without the brake (`hold_gain` 0, the rule before Q293) the sub
    /// coasts on drag alone and then creeps on, until one `retrim`.
    #[test]
    fn without_the_brake_neutral_coasts_and_needs_one_correction() {
        let t = MotionTuning {
            hold_gain: 0.0,
            ..tuning()
        };
        let go = |s: &mut VesselState, input: &MotionInput, seconds: f32| {
            for _ in 0..(seconds / DT).round() as usize {
                step(s, input, &OpenWater, &t, DT);
            }
        };
        let mut s = sub_at(0.0, 0.0, Z0 + 50.0, 0.0);
        let sink = MotionInput {
            trim: TrimState::Negative,
            ..Default::default()
        };
        go(&mut s, &sink, 10.0);
        let z_neutral = s.pos.z;
        let neutral = MotionInput::default();
        go(&mut s, &neutral, 20.0);
        let coast = s.pos.z - z_neutral;
        assert!(coast > 4.0, "coasted only {coast} m");
        let mut uncorrected = s;
        let z_settled = s.pos.z;

        // "Corrected once": one step with `retrim` set, then neutral held.
        go(
            &mut s,
            &MotionInput {
                retrim: true,
                ..neutral
            },
            DT,
        );
        let z_c = s.pos.z;
        let mut worst: f32 = 0.0;
        for _ in 0..(60.0 / DT) as usize {
            step(&mut s, &neutral, &OpenWater, &t, DT);
            worst = worst.max((s.pos.z - z_c).abs());
        }
        assert!(worst <= 1.0, "corrected: strayed {worst} m in 60 s");

        // Without the correction it creeps away by more than a metre.
        go(&mut uncorrected, &neutral, 60.0);
        let drift = uncorrected.pos.z - z_settled;
        assert!(drift > 1.0, "uncorrected drift only {drift} m in 60 s");
        assert!(drift > 2.0 * worst);
    }

    /// A blow or a flood is not undone by the hold: the sub keeps rising or
    /// sinking with the pumps quiet until the pilot calibrates again.
    #[test]
    fn a_flood_or_a_blow_switches_the_hold_off_until_a_retrim() {
        let neutral = MotionInput::default();
        for (flood, sign) in [(true, 1.0), (false, -1.0)] {
            let mut s = sub_at(0.0, 0.0, Z0 + 50.0, 0.0);
            run(
                &mut s,
                &MotionInput {
                    flood,
                    blow: !flood,
                    ..neutral
                },
                &OpenWater,
                DT,
                DT,
            );
            assert!(!s.depth_hold);
            let ev = run(&mut s, &neutral, &OpenWater, 10.0, DT);
            assert!(ev.iter().all(|e| e.pumped == 0.0), "the pumps stay quiet");
            assert!(sign * s.vel.z > 1.0, "still going at {}", s.vel.z);
            // One retrim: the hold is back and stops her.
            run(
                &mut s,
                &MotionInput {
                    retrim: true,
                    ..neutral
                },
                &OpenWater,
                DT,
                DT,
            );
            assert!(s.depth_hold);
            run(&mut s, &neutral, &OpenWater, 8.0, DT);
            assert!(s.vel.z.abs() < 0.05, "stopped: {}", s.vel.z);
        }
    }

    #[test]
    fn neutral_fill_drifts_with_depth() {
        let t = tuning();
        assert!(t.neutral_fill(3100.0) < t.neutral_fill(3000.0));
        // A sub trimmed at 3000 m and placed 20 m deeper sinks; 20 m higher, rises.
        let mut deep = sub_at(0.0, 0.0, Z0, 0.0);
        deep.pos.z += 20.0;
        let mut high = sub_at(0.0, 0.0, Z0, 0.0);
        high.pos.z -= 20.0;
        run(&mut deep, &MotionInput::default(), &OpenWater, 5.0, DT);
        run(&mut high, &MotionInput::default(), &OpenWater, 5.0, DT);
        assert!(deep.vel.z > 0.0 && high.vel.z < 0.0);
    }

    #[test]
    fn pumps_converge_to_target_and_report_activity_while_moving() {
        let t = tuning();
        let mut s = sub_at(0.0, 0.0, Z0, 0.0);
        let start = s.ballast;
        let input = MotionInput {
            trim: TrimState::Negative,
            ..Default::default()
        };
        let target = start + t.trim_offset;
        let mut ticks = 0;
        loop {
            let ev = step(&mut s, &input, &OpenWater, &t, DT);
            ticks += 1;
            if s.ballast == target {
                break;
            }
            assert!(ev.pumped > 0.0);
            assert_relative_eq!(s.pump_flow, t.pump_rate, max_relative = 1e-3);
            assert!(ticks < 10_000, "never converged");
        }
        assert_eq!(s.ballast_target(&t), target);
        // ~ trim_offset / pump_rate = 1.25 s.
        assert_abs_diff_eq!(
            ticks as f32 * DT,
            t.trim_offset / t.pump_rate,
            epsilon = 0.05
        );
        // At the target the pumps fall silent.
        let ev = step(&mut s, &input, &OpenWater, &t, DT);
        assert_eq!(ev.pumped, 0.0);
        assert_eq!(s.pump_flow, 0.0);
        assert_eq!(s.ballast, target);
    }

    #[test]
    fn cold_slows_the_pumps() {
        let t = tuning();
        let time_to_trim = |cold_factor: f32| {
            let mut s = sub_at(0.0, 0.0, Z0, 0.0);
            let input = MotionInput {
                trim: TrimState::Positive,
                cold_factor,
                ..Default::default()
            };
            let target = s.ballast - t.trim_offset;
            let mut n = 0;
            while s.ballast > target + 1e-6 {
                step(&mut s, &input, &OpenWater, &t, DT);
                n += 1;
            }
            n as f32 * DT
        };
        let warm = time_to_trim(1.0);
        let cold = time_to_trim(t.cold_factor(t.cold_temp_c));
        assert_relative_eq!(cold / warm, 1.0 / t.cold_min_factor, max_relative = 0.02);
    }

    #[test]
    fn blow_and_flood_change_ballast_at_once_and_emit_events() {
        let t = tuning();
        let mut s = sub_at(0.0, 0.0, Z0, 0.0);
        let b0 = s.ballast;
        let ev = step(
            &mut s,
            &MotionInput {
                flood: true,
                ..Default::default()
            },
            &OpenWater,
            &t,
            DT,
        );
        assert_eq!(ev.flood, Some(b0 + t.flood_delta - b0));
        assert_eq!(ev.blow, None);
        assert_relative_eq!(s.ballast, b0 + t.flood_delta, max_relative = 1e-6);
        // The pumps do not undo it: the sub sinks silently.
        let evs = run(&mut s, &MotionInput::default(), &OpenWater, 10.0, DT);
        assert!(
            evs.iter()
                .all(|e| e.pumped == 0.0 && e.blow.is_none() && e.flood.is_none())
        );
        assert!(s.vel.z > 1.0, "sinking at {}", s.vel.z);

        let b1 = s.ballast;
        let ev = step(
            &mut s,
            &MotionInput {
                blow: true,
                ..Default::default()
            },
            &OpenWater,
            &t,
            DT,
        );
        assert_relative_eq!(
            ev.blow.expect("blow event"),
            t.blow_delta,
            max_relative = 1e-5
        );
        assert_relative_eq!(s.ballast, b1 - t.blow_delta, max_relative = 1e-5);

        // Empty tanks: the blow still fires (valves hiss), venting nothing.
        s.ballast = 0.0;
        s.neutral_trim = 0.0;
        let ev = step(
            &mut s,
            &MotionInput {
                blow: true,
                ..Default::default()
            },
            &OpenWater,
            &t,
            DT,
        );
        assert_eq!(ev.blow, Some(0.0));
        assert_eq!(s.ballast, 0.0);
    }

    /// A sector with a 1-cell (1 m) wall across x = `wall` (cells
    /// `wall..wall + 1`), at all depths.
    fn one_cell_wall(wall: i32) -> TrenchSectorVolume {
        let mut v = water_sector(64, 64, 12);
        v.fill_box(IVec3::new(wall, 0, 0), IVec3::new(wall + 1, 64, 12), rock());
        v
    }

    #[test]
    fn no_tunnelling_through_a_one_cell_wall_at_top_speed() {
        let t = tuning();
        let wall = 40;
        let field = one_cell_wall(wall);
        // The wall's solid band is x in [40, 41]; its mid-plane is 40.5.
        let mid = wall as f32 + 0.5;
        let half = 0.5 * t.hull_length_m;
        let beam = 0.5 * t.hull_beam_m;
        for dt in [DT, 1.0 / 30.0, 0.1, 0.5] {
            for heading_deg in [90.0_f32, 60.0, 120.0, 75.0] {
                for speed in [t.top_speed(), 3.0 * t.top_speed()] {
                    let mut s = sub_at(20.0, 32.0, 3025.0, heading_deg.to_radians());
                    s.vel = Vec3::new(s.forward().x, s.forward().y, 0.0) * speed;
                    let input = MotionInput {
                        throttle: 1.0,
                        ..Default::default()
                    };
                    // Eastward reach of the (horizontal) hull ellipse.
                    let (sh, ch) = s.heading.sin_cos();
                    let reach = ((half * sh).powi(2) + (beam * ch).powi(2)).sqrt();
                    let mut hit = false;
                    for _ in 0..(40.0 / dt) as usize {
                        let ev = step(&mut s, &input, &field, &t, dt);
                        hit |= ev.impact.is_some();
                        assert!(
                            s.pos.x + reach < mid,
                            "crossed: x {} (dt {dt}, heading {heading_deg}, v {speed})",
                            s.pos.x
                        );
                    }
                    assert!(hit, "never hit the wall (dt {dt}, heading {heading_deg})");
                    // Resting against the wall face (x = 40), give or take
                    // the hull curvature between samples.
                    let gap = wall as f32 - (s.pos.x + reach);
                    assert!(
                        (-0.15..0.05).contains(&gap),
                        "gap {gap} (heading {heading_deg})"
                    );
                }
            }
        }
    }

    #[test]
    fn no_tunnelling_through_a_one_metre_plate_at_terminal_velocity() {
        let t = tuning();
        // A single slice of partial density makes a horizontal plate whose
        // solid band (density >= 0.5) is about 1 m thick around 3050 m.
        let mut field = water_sector(64, 64, 20);
        let slice = 10;
        let plate = Cell {
            material: MaterialId::Rock as u8,
            density: 142,
        };
        field.fill_box(
            IVec3::new(0, 0, slice),
            IVec3::new(64, 64, slice + 1),
            plate,
        );
        let plate_z = field.slice_depth(slice as u32);
        let thickness = 10.0 * (1.0 - 0.5 / plate.density_f32());
        assert!((0.95..=1.05).contains(&thickness), "plate {thickness} m");
        let half = 0.5 * t.hull_height_m;
        for dt in [DT, 0.1, 0.5] {
            // Tanks full: the fastest the sub can ever sink here.
            let mut s = sub_at(32.0, 32.0, 3030.0, 0.3);
            s.ballast = 1.0;
            s.neutral_trim = 1.0;
            // As after floods: the hold does not pump them back out.
            s.depth_hold = false;
            let v_t = t.terminal_vertical_speed(1.0 - t.neutral_fill(3030.0));
            for start in [v_t, 3.0 * v_t] {
                let mut s = s;
                s.vel = Vec3::Z * start;
                let mut hit = false;
                for _ in 0..(30.0 / dt) as usize {
                    let ev = step(&mut s, &MotionInput::default(), &field, &t, dt);
                    hit |= ev.impact.is_some();
                    assert!(s.pos.z + half < plate_z, "crossed: z {} (dt {dt})", s.pos.z);
                }
                assert!(hit, "never hit the plate (dt {dt})");
                assert!(s.in_contact, "resting on the plate");
                assert!(s.pos.z + half < plate_z - 0.4, "z {}", s.pos.z);
            }
        }
    }

    #[test]
    fn head_on_impact_bounces_with_restitution() {
        let t = tuning();
        let mut field = water_sector(64, 64, 12);
        field.fill_box(IVec3::new(40, 0, 0), IVec3::new(64, 64, 12), rock());
        let mut s = sub_at(30.0, 32.0, 3025.0, FRAC_PI_2);
        s.vel = Vec3::X * 2.0;
        let impact = loop {
            let before = s.vel.x;
            let ev = step(&mut s, &MotionInput::default(), &field, &t, DT);
            if let Some(i) = ev.impact {
                assert!(i.speed <= before && i.speed > 0.99 * before);
                break i;
            }
            assert!(s.pos.x < 40.0, "missed the wall");
        };
        assert_abs_diff_eq!(impact.normal.x, -1.0, epsilon = 1e-5);
        assert_abs_diff_eq!(impact.point.x, s.pos.x + 3.0, epsilon = 0.3);
        assert_relative_eq!(-s.vel.x, t.restitution * impact.speed, max_relative = 1e-4);
        // The bow stops at the wall surface (x = 39.5 + 0.5: the 0.5 crossing).
        assert_abs_diff_eq!(s.pos.x + 3.0, 40.0, epsilon = 0.01);
    }

    #[test]
    fn resting_on_the_floor_is_not_an_impact_every_tick() {
        let mut field = water_sector(64, 64, 12);
        field.fill_box(IVec3::new(0, 0, 8), IVec3::new(64, 64, 12), rock());
        let mut s = sub_at(32.0, 32.0, 3020.0, 0.0);
        let sink = MotionInput {
            trim: TrimState::Negative,
            ..Default::default()
        };
        let evs = run(&mut s, &sink, &field, 30.0, DT);
        assert!(evs.iter().any(|e| e.impact.is_some()), "landed");
        let late = run(&mut s, &sink, &field, 5.0, DT);
        assert!(late.iter().all(|e| e.impact.is_none()));
        assert!(s.in_contact);
        // The floor crossing is half-way between slices 7 and 8: 3037.5 m.
        assert_abs_diff_eq!(s.pos.z + 1.5, 3037.5, epsilon = 0.05);
        assert!(s.vel.length() < 1e-3);
    }

    #[test]
    fn same_inputs_give_bit_identical_states() {
        let t = tuning();
        let mut field = water_sector(64, 64, 12);
        field.fill_box(IVec3::new(45, 0, 0), IVec3::new(64, 64, 12), rock());
        let script = |i: usize| MotionInput {
            throttle: if i % 300 < 200 { 1.0 } else { -0.4 },
            yaw: ((i / 50) % 3) as f32 - 1.0,
            trim: [TrimState::Neutral, TrimState::Negative, TrimState::Positive][(i / 400) % 3],
            flood: i == 100,
            blow: i == 700,
            silent_running: i % 1000 > 800,
            cold_factor: 0.6,
            ..Default::default()
        };
        let simulate = || {
            let mut s = sub_at(30.0, 32.0, 3025.0, 1.0);
            let mut log = Vec::new();
            for i in 0..1200 {
                let ev = step(&mut s, &script(i), &field, &t, DT);
                log.push((state_bits(&s), ev));
            }
            log
        };
        let a = simulate();
        let b = simulate();
        assert!(a == b, "runs diverged");
    }

    fn state_bits(s: &VesselState) -> Vec<u32> {
        vec![
            s.pos.x.to_bits(),
            s.pos.y.to_bits(),
            s.pos.z.to_bits(),
            s.vel.x.to_bits(),
            s.vel.y.to_bits(),
            s.vel.z.to_bits(),
            s.heading.to_bits(),
            s.yaw_rate.to_bits(),
            s.throttle.to_bits(),
            s.ballast.to_bits(),
            s.neutral_trim.to_bits(),
            s.pump_flow.to_bits(),
            u32::from(s.cavitating),
            u32::from(s.in_contact),
            s.trim as u32,
        ]
    }

    #[test]
    fn bad_dt_changes_nothing() {
        let t = tuning();
        let mut s = sub_at(0.0, 0.0, Z0, 0.0);
        s.vel = Vec3::ONE;
        let before = s;
        for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            step(&mut s, &MotionInput::default(), &OpenWater, &t, dt);
            assert_eq!(s, before);
        }
    }

    #[test]
    fn serde_round_trips() {
        let mut s = sub_at(1.0, 2.0, 3003.0, 0.5);
        s.vel = Vec3::new(0.1, 0.2, 0.3);
        let text = ron::to_string(&s).expect("serialise");
        assert_eq!(ron::from_str::<VesselState>(&text).expect("parse"), s);
        let input = MotionInput {
            throttle: 0.5,
            flood: true,
            ..Default::default()
        };
        let text = ron::to_string(&input).expect("serialise");
        assert_eq!(ron::from_str::<MotionInput>(&text).expect("parse"), input);
        let empty: MotionInput = ron::from_str("()").expect("parse");
        assert_eq!(empty, MotionInput::default());
    }

    fn finite_state(s: &VesselState) -> bool {
        [
            s.pos.x,
            s.pos.y,
            s.pos.z,
            s.vel.x,
            s.vel.y,
            s.vel.z,
            s.heading,
            s.yaw_rate,
            s.throttle,
            s.ballast,
            s.neutral_trim,
            s.pump_flow,
        ]
        .iter()
        .all(|v| v.is_finite())
    }

    fn any_lever() -> impl Strategy<Value = f32> {
        prop_oneof![
            -1.5f32..1.5,
            Just(f32::NAN),
            Just(f32::INFINITY),
            Just(f32::NEG_INFINITY),
        ]
    }

    fn any_trim() -> impl Strategy<Value = TrimState> {
        prop_oneof![
            Just(TrimState::Positive),
            Just(TrimState::Neutral),
            Just(TrimState::Negative),
        ]
    }

    fn any_input() -> impl Strategy<Value = MotionInput> {
        (
            any_lever(),
            any_lever(),
            any_trim(),
            any::<[bool; 5]>(),
            prop_oneof![0.0f32..1.2, Just(f32::NAN)],
        )
            .prop_map(|(throttle, yaw, trim, b, cold_factor)| MotionInput {
                throttle,
                yaw,
                trim,
                retrim: b[0],
                blow: b[1],
                flood: b[2],
                silent_running: b[3],
                thrusters: b[4],
                cold_factor,
            })
    }

    /// A small cave: rock with a carved box, so samples see walls, rock
    /// interior and the closed outside of the sector.
    fn cave() -> TrenchSectorVolume {
        let mut v = TrenchSectorVolume::solid(48, 48, 10, Z0);
        v.fill_box(IVec3::new(8, 8, 2), IVec3::new(40, 40, 8), Cell::WATER);
        v.fill_box(IVec3::new(20, 8, 2), IVec3::new(21, 40, 8), rock());
        v
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn never_produces_nan_or_inf(
            x in -60.0f32..110.0,
            y in -60.0f32..110.0,
            z in 2950.0f32..3100.0,
            heading in -20.0f32..20.0,
            vel in prop::array::uniform3(-10.0f32..10.0),
            ballast in 0.0f32..=1.0,
            yaw_rate in -2.0f32..2.0,
            inputs in prop::collection::vec(any_input(), 1..40),
            dt in 1e-4f32..0.5,
        ) {
            let t = tuning();
            let field = cave();
            let mut s = VesselState::new(TrenchPos::new(x, y, z), heading, &t);
            s.vel = Vec3::from_array(vel);
            s.ballast = ballast;
            s.yaw_rate = yaw_rate;
            for input in &inputs {
                let ev = step(&mut s, input, &field, &t, dt);
                prop_assert!(finite_state(&s), "{s:?} after {input:?}");
                prop_assert!((0.0..=1.0).contains(&s.ballast));
                prop_assert!((0.0..TAU).contains(&s.heading));
                if let Some(i) = ev.impact {
                    prop_assert!(i.speed.is_finite() && i.normal.is_finite());
                }
            }
        }
    }
}
