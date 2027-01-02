//! A creature in the game (P3-03 glue, P3-05): its identity, its body, its
//! brain and ears, and the kinematics that move the body.
//!
//! # Body
//! A creature's body is a sphere of `radius_m` ([`BodyTuning`]; flattened
//! to `half_height_m` vertically if given, an [`Extent`]) with a
//! position (`z` depth, positive down), a velocity and a compass heading.
//! It is **kinematic**: [`steer`] turns the brain's [`Intent`] into a
//! desired velocity (toward the waypoint, at the intent's speed, slowing to
//! stop on it: `v ≤ sqrt(2·a·d)`), changes the velocity by at most
//! `accel_mps2 · dt` per tick, and [`move_body`] moves it without passing
//! through rock:
//!
//! 1. The body is **clear** at a point when its centre and the six points
//!    `radius_m` away along ±x, ±y (and `half_height_m` along ±z) are all water (density below
//!    [`SOLID_DENSITY_THRESHOLD`]; a NaN density counts as rock).
//! 2. The whole step is taken if the body is clear at its end.
//! 3. Otherwise the step **slides**: its component into the wall (along the
//!    density gradient at the deepest blocked sample) is removed, from the
//!    step and from the velocity, and the rest is tried once more.
//! 4. Otherwise the body stays where it is and stops.
//!
//! Steps are at most a few centimetres (creatures move ≤ 3.5 m/s), far
//! below the 1 m wall cells, so nothing tunnels. Everything is plain `f32`
//! arithmetic in a fixed order: deterministic.
//!
//! # Attached
//! An attached creature (the Latcher, P3-05) has no motion of its own: its
//! body sits at a fixed point of the sub's hull ([`Attachment::offset`], in
//! the sub's frame) and moves with it ([`Attachment::world_pos`]).

use bevy::math::Vec3;
use pinger_core::units::SOLID_DENSITY_THRESHOLD;
use pinger_core::{DensityField, Emission, StableHasher, TrenchPos};
use pinger_fauna::{Brain, BrainState, CreatureBrain, Intent};
use serde::{Deserialize, Serialize};

use crate::acoustics::Ear;

/// A creature's stable id in a dive: its index in the spawn list, from 1.
/// Everything per creature (RNG streams, update order, the checksum) is
/// keyed and ordered by it, never by `Entity`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub struct CreatureId(pub u32);

/// What kind of creature it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Species {
    /// Slow silt-bed hull parasite (P3-05).
    Latcher,
    /// The big patrolling hunter (P3-06; the runtime moves it, its body
    /// effects and strike are P3-06's).
    Listener,
    /// The ambusher of the silt beds (Q356).
    Siltback,
}

impl Species {
    /// Short name for logs, overlays and the spectator map.
    pub fn label(self) -> &'static str {
        match self {
            Self::Latcher => "latcher",
            Self::Listener => "listener",
            Self::Siltback => "siltback",
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::Latcher => 0,
            Self::Listener => 1,
            Self::Siltback => 2,
        }
    }
}

/// How far a body keeps its centre from rock: horizontally and vertically,
/// metres (an axis-aligned ellipsoid probed at six points; a plain `f32` is
/// a sphere of that radius).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    /// Along ±x and ±y, metres.
    pub horizontal_m: f32,
    /// Along ±z, metres.
    pub vertical_m: f32,
}

impl From<f32> for Extent {
    fn from(r: f32) -> Self {
        Self {
            horizontal_m: r,
            vertical_m: r,
        }
    }
}

impl Extent {
    /// The larger of the two, metres.
    pub fn max_m(self) -> f32 {
        self.horizontal_m.max(self.vertical_m)
    }

    fn probe(self, d: Vec3) -> Vec3 {
        Vec3::new(
            d.x * self.horizontal_m,
            d.y * self.horizontal_m,
            d.z * self.vertical_m,
        )
    }
}

/// The shape and agility of a species' body (`creatures.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BodyTuning {
    /// Collision radius, metres (> 0): how close the body comes to rock
    /// horizontally (and vertically, unless `half_height_m` is given).
    pub radius_m: f32,
    /// How close the body comes to rock vertically, metres (> 0; `None`:
    /// `radius_m`, a sphere). The Listener is flat: 12 m wide, 6 m tall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub half_height_m: Option<f32>,
    /// Most change of velocity per second, m/s² (> 0).
    pub accel_mps2: f32,
    /// Touching the sub: the body's surface within this of the hull's
    /// surface, metres (>= 0). See [`hull_gap_m`].
    pub contact_gap_m: f32,
}

impl Default for BodyTuning {
    fn default() -> Self {
        Self {
            radius_m: 0.6,
            half_height_m: None,
            accel_mps2: 0.5,
            contact_gap_m: 1.0,
        }
    }
}

impl BodyTuning {
    /// The body's clearance from rock ([`Extent`]).
    pub fn extent(&self) -> Extent {
        Extent {
            horizontal_m: self.radius_m,
            vertical_m: self.half_height_m.unwrap_or(self.radius_m),
        }
    }

    /// Reject values the body cannot move with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("radius_m", self.radius_m),
            ("accel_mps2", self.accel_mps2),
            ("contact_gap_m", self.contact_gap_m),
        ] {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
        }
        if let Some(h) = self.half_height_m
            && !(h.is_finite() && h > 0.0)
        {
            return Err(format!("half_height_m {h} must be > 0"));
        }
        if !(self.radius_m > 0.0 && self.accel_mps2 > 0.0 && self.contact_gap_m >= 0.0) {
            return Err(format!(
                "need radius_m > 0, accel_mps2 > 0, contact_gap_m >= 0: {self:?}"
            ));
        }
        Ok(())
    }
}

/// A creature's kinematic body. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Body {
    /// Centre, metres (`z` depth, positive down).
    pub pos: TrenchPos,
    /// Velocity, m/s (`z` positive down).
    pub vel: Vec3,
    /// Compass heading, radians (0 north, clockwise); kept when it stops.
    pub heading: f32,
}

impl Body {
    /// At rest at `pos`, facing north.
    pub fn at(pos: TrenchPos) -> Self {
        Self {
            pos,
            ..Self::default()
        }
    }

    /// Speed, m/s.
    pub fn speed(&self) -> f32 {
        self.vel.length()
    }

    fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32s(&[
            self.pos.x,
            self.pos.y,
            self.pos.z,
            self.vel.x,
            self.vel.y,
            self.vel.z,
            self.heading,
        ]);
    }
}

/// The sub's hull as an ellipsoid frame: where it is, which way it faces
/// and its half-axes (from `MotionTuning`'s hull length, beam and height).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hull {
    /// Hull centre, metres.
    pub pos: TrenchPos,
    /// Compass heading, radians.
    pub heading: f32,
    /// Half-axes (forward, starboard, down), metres.
    pub half: Vec3,
}

impl Hull {
    /// `world` (a point) in the hull's frame: (forward, starboard, down).
    pub fn to_local(&self, world: TrenchPos) -> Vec3 {
        let d = Vec3::new(
            world.x - self.pos.x,
            world.y - self.pos.y,
            world.z - self.pos.z,
        );
        let (s, c) = self.heading.sin_cos();
        Vec3::new(d.x * s + d.y * c, d.x * c - d.y * s, d.z)
    }

    /// A point of the hull's frame in the world.
    pub fn to_world(&self, local: Vec3) -> TrenchPos {
        let (s, c) = self.heading.sin_cos();
        // forward (s, c, 0), starboard (c, -s, 0), down (0, 0, 1).
        TrenchPos::new(
            self.pos.x + local.x * s + local.y * c,
            self.pos.y + local.x * c - local.y * s,
            self.pos.z + local.z,
        )
    }

    /// The point of the hull's surface on the ray from its centre through
    /// `local` (the centre's forward point for the centre itself).
    pub fn surface_toward(&self, local: Vec3) -> Vec3 {
        let q = (local / self.half).length();
        if q > 0.0 && q.is_finite() {
            local / q
        } else {
            Vec3::new(self.half.x, 0.0, 0.0)
        }
    }
}

/// How far the surface of a body of `radius_m` at `pos` is from the hull's
/// surface, metres, measured along the ray from the hull's centre
/// (negative: overlapping). Exact for a sphere hull, a close estimate for
/// the sub's 6 × 3 × 3 m ellipsoid; contact needs no more.
pub fn hull_gap_m(hull: &Hull, pos: TrenchPos, radius_m: f32) -> f32 {
    let local = hull.to_local(pos);
    let surface = hull.surface_toward(local);
    local.length() - surface.length() - radius_m
}

/// Where an attached creature holds on. See the [module docs](self#attached).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Attachment {
    /// Its body centre in the sub's frame (forward, starboard, down),
    /// metres: on the hull's surface, where it touched.
    pub offset: Vec3,
    /// Seconds the sub has been dark and still in a row (P3-05 detach
    /// path (a)).
    pub still_dark_s: f32,
}

impl Attachment {
    /// Attach at the hull surface point nearest the direction of `pos`.
    pub fn at(hull: &Hull, pos: TrenchPos) -> Self {
        Self {
            offset: hull.surface_toward(hull.to_local(pos)),
            still_dark_s: 0.0,
        }
    }

    /// Where it is in the world on a hull now at `hull`.
    pub fn world_pos(&self, hull: &Hull) -> TrenchPos {
        hull.to_world(self.offset)
    }

    fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32s(&[
            self.offset.x,
            self.offset.y,
            self.offset.z,
            self.still_dark_s,
        ]);
    }
}

/// One creature (an entity with this component exists per creature during
/// a dive). Everything here is gameplay state and hashed; see the
/// [`ai`](super) module docs for the per-tick order.
#[derive(bevy::prelude::Component, Debug, Clone, PartialEq)]
pub struct Creature {
    /// Stable id (update order, RNG streams, checksum order).
    pub id: CreatureId,
    /// What it is.
    pub species: Species,
    /// Where it is and how it moves.
    pub body: Body,
    /// What it thinks (`pinger_fauna`, P3-04).
    pub brain: CreatureBrain,
    /// Which sounds in flight it has been given (`crate::acoustics`).
    pub ear: Ear,
    /// Holding on to the sub's hull (attach-mode species).
    pub attached: Option<Attachment>,
    /// The sounds it made this tick (so its ear can skip them).
    pub own_sounds: Vec<Emission>,
    /// The brain's last intent.
    pub intent: Intent,
    /// The point it is swimming for, kept for a few ticks.
    pub course: Course,
    /// How many sounds it perceived on its last tick (for overlays).
    pub heard_last_tick: u32,
    /// Seconds before it can take hold of (touch) the hull again after
    /// letting go (0: it can).
    pub regrip_s: f32,
    /// It is done with the sub and on its way home: it hears nothing and takes
    /// hold of nothing until it is there (the Siltback, [`super::siltback`]).
    pub going_home: bool,
}

impl Creature {
    /// A creature of `species` at rest at `pos` with `brain`.
    pub fn new(id: CreatureId, species: Species, pos: TrenchPos, brain: CreatureBrain) -> Self {
        Self {
            id,
            species,
            body: Body::at(pos),
            brain,
            ear: Ear::new(),
            attached: None,
            own_sounds: Vec::new(),
            intent: Intent::HOLD,
            course: Course::default(),
            heard_last_tick: 0,
            regrip_s: 0.0,
            going_home: false,
        }
    }

    /// Short state label: the brain's (`attack` reads `attached` while
    /// holding on).
    pub fn state_label(&self) -> &'static str {
        if self.attached.is_some() {
            "attached"
        } else {
            self.brain.state().label()
        }
    }

    /// Feed the whole creature into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(u64::from(self.id.0))
            .write(&[self.species.code()]);
        self.body.hash_into(h);
        self.brain.hash_into(h);
        self.ear.hash_into(h);
        match &self.attached {
            Some(a) => {
                h.write_bool(true);
                a.hash_into(h);
            }
            None => {
                h.write_bool(false);
            }
        }
        h.write_u64(self.own_sounds.len() as u64);
        for e in &self.own_sounds {
            e.hash_into(h);
        }
        self.intent.hash_into(h);
        self.course.hash_into(h);
        h.write_u64(u64::from(self.heard_last_tick))
            .write_f32(self.regrip_s)
            .write_bool(self.going_home);
    }
}

/// The six probe directions of the body's clearance test.
const PROBES: [Vec3; 6] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Y,
    Vec3::NEG_Y,
    Vec3::Z,
    Vec3::NEG_Z,
];

fn offset(p: TrenchPos, d: Vec3) -> TrenchPos {
    TrenchPos::new(p.x + d.x, p.y + d.y, p.z + d.z)
}

fn blocked(field: &dyn DensityField, p: TrenchPos) -> Option<f32> {
    let d = field.density(p);
    (d.is_nan() || d >= SOLID_DENSITY_THRESHOLD).then_some(if d.is_nan() { 1.0 } else { d })
}

/// The deepest blocked sample of a body of `radius_m` at `pos` (centre
/// first, then the probes in [`PROBES`] order; the first wins ties), or
/// `None` if the body is clear. See the [module docs](self).
pub fn obstruction(
    field: &dyn DensityField,
    pos: TrenchPos,
    extent: impl Into<Extent>,
) -> Option<TrenchPos> {
    let extent = extent.into();
    let mut deepest: Option<(f32, TrenchPos)> = None;
    let samples = std::iter::once(pos).chain(PROBES.iter().map(|&d| offset(pos, extent.probe(d))));
    for p in samples {
        if let Some(d) = blocked(field, p)
            && deepest.is_none_or(|(best, _)| d > best)
        {
            deepest = Some((d, p));
        }
    }
    deepest.map(|(_, p)| p)
}

/// Move `body` by its velocity for `dt` seconds without entering rock: the
/// whole step, else the step slid along the wall, else not at all. See the
/// [module docs](self).
pub fn move_body(body: &mut Body, field: &dyn DensityField, extent: impl Into<Extent>, dt: f32) {
    let extent = extent.into();
    let step = body.vel * dt;
    if step == Vec3::ZERO {
        return;
    }
    let to = offset(body.pos, step);
    let Some(hit) = obstruction(field, to, extent) else {
        body.pos = to;
        return;
    };
    let g = field.gradient(hit);
    let len = g.length();
    if len > 1e-6 && len.is_finite() {
        // The gradient points into rock: drop the step's part along it.
        let n = g / len;
        let into = step.dot(n);
        if into > 0.0 {
            let slid = step - into * n;
            let to = offset(body.pos, slid);
            if obstruction(field, to, extent).is_none() {
                body.pos = to;
                let v_in = body.vel.dot(n);
                if v_in > 0.0 {
                    body.vel -= v_in * n;
                }
                return;
            }
        }
    }
    body.vel = Vec3::ZERO;
}

/// The velocity `body` wants for `intent`: toward the waypoint (its depth
/// replaced by `depth_target_m` when given) at the intent's speed, but no
/// faster than lets it stop on the waypoint at `accel_mps2`; zero when
/// holding.
pub fn desired_velocity(body: &Body, intent: &Intent, accel_mps2: f32) -> Vec3 {
    let Some(w) = intent.waypoint else {
        return Vec3::ZERO;
    };
    let z = intent.depth_target_m.unwrap_or(w.z);
    let d = Vec3::new(w.x - body.pos.x, w.y - body.pos.y, z - body.pos.z);
    let dist = d.length();
    if dist <= 1e-4 {
        return Vec3::ZERO;
    }
    let speed = intent
        .speed_mps
        .max(0.0)
        .min((2.0 * accel_mps2 * dist).sqrt());
    d / dist * speed
}

/// Spacing of the samples of [`line_of_water`], metres.
pub const LINE_OF_WATER_STEP_M: f32 = 1.0;

/// The start of the line is looked at more closely, this far apart and this
/// often: a knob of rock between two samples stops a body that is next to it.
const NEAR_STEP_M: f32 = 0.2;
const NEAR_STEPS: u32 = 10;

/// Whether the body can go straight from `a` to `b`: it is clear
/// ([`obstruction`]) at `b` and every [`LINE_OF_WATER_STEP_M`] on the way.
/// The whole body is checked, not its centre: a 12 m wide Listener sent down
/// a line only its middle fits wedged against the first narrow place, in one
/// trip of four (Q354).
pub fn line_of_water(
    field: &dyn DensityField,
    a: TrenchPos,
    b: TrenchPos,
    extent: impl Into<Extent>,
) -> bool {
    let extent = extent.into();
    if obstruction(field, b, extent).is_some() {
        return false;
    }
    let d = Vec3::new(b.x - a.x, b.y - a.y, b.z - a.z);
    let n = (d.length() / LINE_OF_WATER_STEP_M).ceil().max(1.0) as u32;
    let at = |i: u32| offset(a, d * (i as f32 / n as f32));
    // The centre first: it settles most lines at a seventh of the price.
    (1..n).all(|i| blocked(field, at(i)).is_none())
        && (1..n).all(|i| obstruction(field, at(i), extent).is_none())
        && (1..=NEAR_STEPS).all(|i| {
            let m = i as f32 * NEAR_STEP_M;
            m >= d.length() || obstruction(field, offset(a, d * (m / d.length())), extent).is_none()
        })
}

/// The point the brain's state is heading for, if it has one in the open:
/// its target when investigating or hunting, home when idle. Patrol legs
/// and holding are left to the brain.
pub fn brain_goal(brain: &CreatureBrain) -> Option<TrenchPos> {
    match brain.state() {
        BrainState::Investigate { target } | BrainState::Hunt { target } => Some(target),
        BrainState::Idle => Some(brain.memory().territory.home),
        _ => None,
    }
}

/// Where a body of `radius_m` can be closest to `goal`: `goal` itself if
/// the body is clear there, else `goal` moved away from the rock (against
/// the density gradient at the deepest blocked sample) in 1 m steps, at
/// most `radius_m`, until it is clear; `None` if that never clears. A target
/// on a floor or against a wall (a sound from a sub lying on the silt) is
/// then still a place a big body can steer for, a body's radius off the
/// rock, instead of one it can never reach.
pub fn clear_goal(
    field: &dyn DensityField,
    goal: TrenchPos,
    extent: impl Into<Extent>,
) -> Option<TrenchPos> {
    let extent = extent.into();
    let Some(hit) = obstruction(field, goal, extent) else {
        return Some(goal);
    };
    let g = field.gradient(hit);
    let len = g.length();
    if !(len > 1e-6 && len.is_finite()) {
        return None;
    }
    let away = -g / len;
    let reach = extent.max_m();
    let steps = reach.ceil().max(1.0) as u32;
    (1..=steps)
        .map(|k| offset(goal, away * (k as f32).min(reach)))
        .find(|p| obstruction(field, *p, extent).is_none())
}

/// How far to the side [`detour`] looks for a way round, metres.
const DETOUR_REACH_M: [f32; 3] = [4.0, 8.0, 12.0];

/// A point to go by on the way from `pos` to `to`, when the body does not fit
/// through on the straight line: of the points up to 12 m away (sixteen
/// bearings, level and sloping) with room for the body all the way there and
/// on to `to`, the one that makes the shortest way (the first on a tie).
/// `None` if the body does not fit at `to`, or if there is no such point.
pub fn detour(
    field: &dyn DensityField,
    pos: TrenchPos,
    to: TrenchPos,
    extent: impl Into<Extent>,
) -> Option<TrenchPos> {
    let extent = extent.into();
    if obstruction(field, to, extent).is_some() {
        return None;
    }
    let length = |a: TrenchPos, b: TrenchPos| Vec3::new(b.x - a.x, b.y - a.y, b.z - a.z).length();
    let mut vias: Vec<(f32, TrenchPos)> = (0..16)
        .map(|k| (k as f32 * std::f32::consts::TAU / 16.0).sin_cos())
        .flat_map(|(s, c)| [0.0, -0.5, 0.5].map(|slope| Vec3::new(s, c, slope)))
        .flat_map(|dir| DETOUR_REACH_M.map(|reach| offset(pos, dir * reach)))
        .map(|via| (length(pos, via) + length(via, to), via))
        .collect();
    // Shortest way first (a stable sort, so ties keep their order).
    vias.sort_by(|a, b| a.0.total_cmp(&b.0));
    vias.into_iter().map(|(_, via)| via).find(|&via| {
        line_of_water(field, pos, via, extent) && line_of_water(field, via, to, extent)
    })
}

/// `intent` steered so that the body gets there, when the brain is moving:
///
/// * straight at `goal` (or the nearest point the body fits,
///   [`clear_goal`]), if there is room for the body all the way
///   ([`line_of_water`]). The nav graph routes round rock; across open water
///   it would detour through the node nearest a jittery target (a chamber's
///   centre, a passage mouth);
/// * else at its nav waypoint, or, when a corner of rock is in the way of
///   that, by way of a [`detour`] round it.
///
/// Arrival stays the brain's call (it holds once within its arrive radius of
/// the goal).
pub fn local_shortcut(
    intent: &Intent,
    goal: Option<TrenchPos>,
    pos: TrenchPos,
    extent: impl Into<Extent>,
    field: &dyn DensityField,
) -> Intent {
    let extent = extent.into();
    let Some(w) = intent.waypoint else {
        return *intent;
    };
    let by = |p: TrenchPos| Intent {
        waypoint: Some(p),
        depth_target_m: Some(p.z),
        ..*intent
    };
    let goal = goal.and_then(|g| clear_goal(field, g, extent));
    if let Some(g) = goal
        && w != g
        && line_of_water(field, pos, g, extent)
    {
        return by(g);
    }
    let w = TrenchPos::new(w.x, w.y, intent.depth_target_m.unwrap_or(w.z));
    if line_of_water(field, pos, w, extent) {
        return *intent;
    }
    detour(field, pos, w, extent).map_or(*intent, by)
}

/// How many ticks a [`Course`] is kept before it is looked at again: a
/// quarter of a second, in which a hunting Listener swims less than a metre.
pub const COURSE_TICKS: u32 = 15;

/// The point a free creature is swimming for ([`local_shortcut`]), kept for
/// [`COURSE_TICKS`]: looking for the way asks for the rock at hundreds of
/// points, too many for every tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Course {
    to: Option<TrenchPos>,
    ticks_left: u32,
}

impl Course {
    /// `intent` with the course's point for its waypoint. Holding ends the
    /// course; the speed is always the intent's own.
    pub fn follow(
        &mut self,
        intent: &Intent,
        goal: Option<TrenchPos>,
        pos: TrenchPos,
        extent: impl Into<Extent>,
        field: &dyn DensityField,
    ) -> Intent {
        if intent.waypoint.is_none() {
            *self = Self::default();
            return *intent;
        }
        if self.ticks_left == 0 || self.to.is_none() {
            let by = local_shortcut(intent, goal, pos, extent, field);
            self.to = by
                .waypoint
                .map(|w| TrenchPos::new(w.x, w.y, by.depth_target_m.unwrap_or(w.z)));
            self.ticks_left = COURSE_TICKS;
        }
        self.ticks_left -= 1;
        Intent {
            waypoint: self.to,
            depth_target_m: self.to.map(|w| w.z),
            ..*intent
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        h.write_bool(self.to.is_some());
        if let Some(p) = self.to {
            h.write_f32s(&[p.x, p.y, p.z]);
        }
        h.write_u64(u64::from(self.ticks_left));
    }
}

/// Slower than this, m/s, a body keeps its heading.
pub const HEADING_MIN_SPEED_MPS: f32 = 0.05;

/// One tick of steering and motion: accelerate toward
/// [`desired_velocity`] (at most `accel_mps2 · dt`), turn to face the
/// horizontal motion, and [`move_body`].
pub fn steer(
    body: &mut Body,
    intent: &Intent,
    tuning: &BodyTuning,
    field: &dyn DensityField,
    dt: f32,
) {
    let want = desired_velocity(body, intent, tuning.accel_mps2);
    let dv = want - body.vel;
    let max_dv = tuning.accel_mps2 * dt;
    let len = dv.length();
    body.vel += if len > max_dv {
        dv * (max_dv / len)
    } else {
        dv
    };
    // Never step past the waypoint (the last few millimetres of braking
    // are sharper than `accel_mps2` allows in whole ticks).
    if let Some(w) = intent.waypoint {
        let z = intent.depth_target_m.unwrap_or(w.z);
        let to = Vec3::new(w.x - body.pos.x, w.y - body.pos.y, z - body.pos.z);
        let dist = to.length();
        if dist > 1e-6 {
            let dir = to / dist;
            let along = body.vel.dot(dir);
            if along * dt > dist {
                body.vel -= dir * (along - dist / dt);
            }
        }
    }
    move_body(body, field, tuning.extent(), dt);
    // Turn only when really moving (a creature settling on a point by a
    // few millimetres does not spin round).
    if body.vel.x.hypot(body.vel.y) > HEADING_MIN_SPEED_MPS {
        body.heading = body
            .vel
            .x
            .atan2(body.vel.y)
            .rem_euclid(std::f32::consts::TAU);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rock below `floor` and east of `wall` (x), with a 2 m linear ramp.
    struct Basin {
        floor: f32,
        wall: f32,
    }

    impl DensityField for Basin {
        fn density(&self, p: TrenchPos) -> f32 {
            let f = 0.5 + (p.z - self.floor) / 2.0;
            let w = 0.5 + (p.x - self.wall) / 2.0;
            f.max(w).clamp(0.0, 1.0)
        }

        fn gradient(&self, p: TrenchPos) -> Vec3 {
            let f = 0.5 + (p.z - self.floor) / 2.0;
            let w = 0.5 + (p.x - self.wall) / 2.0;
            if f >= w {
                Vec3::new(0.0, 0.0, 0.5)
            } else {
                Vec3::new(0.5, 0.0, 0.0)
            }
        }
    }

    const DT: f32 = 1.0 / 60.0;

    fn go(to: TrenchPos, speed: f32) -> Intent {
        Intent {
            waypoint: Some(to),
            speed_mps: speed,
            depth_target_m: Some(to.z),
            ..Intent::HOLD
        }
    }

    #[test]
    fn reaches_a_waypoint_without_overshoot_and_within_its_speed() {
        let field = Basin {
            floor: 100.0,
            wall: 100.0,
        };
        let t = BodyTuning::default();
        let mut b = Body::at(TrenchPos::new(0.0, 0.0, 50.0));
        let goal = TrenchPos::new(0.0, 20.0, 50.0);
        let mut top = 0.0f32;
        for _ in 0..60 * 60 {
            steer(&mut b, &go(goal, 1.5), &t, &field, DT);
            top = top.max(b.speed());
            assert!(b.pos.y <= goal.y + 0.05, "overshot: {:?}", b.pos);
        }
        assert!((b.pos.y - goal.y).abs() < 0.1, "{:?}", b.pos);
        assert!(top <= 1.5 + 1e-4, "{top}");
        assert!(top > 1.4, "got up to speed: {top}");
        assert!(b.heading.abs() < 1e-3, "faces north: {}", b.heading);
    }

    #[test]
    fn acceleration_is_limited() {
        let field = Basin {
            floor: 100.0,
            wall: 100.0,
        };
        let t = BodyTuning {
            accel_mps2: 0.5,
            ..BodyTuning::default()
        };
        let mut b = Body::at(TrenchPos::new(0.0, 0.0, 50.0));
        let far = TrenchPos::new(0.0, 500.0, 50.0);
        for _ in 0..60 {
            let before = b.vel;
            steer(&mut b, &go(far, 3.0), &t, &field, DT);
            assert!((b.vel - before).length() <= 0.5 * DT + 1e-6);
        }
        assert!((b.speed() - 0.5).abs() < 1e-3, "0.5 m/s after 1 s");
        // Holding brakes at the same rate.
        for _ in 0..30 {
            steer(&mut b, &Intent::HOLD, &t, &field, DT);
        }
        assert!((b.speed() - 0.25).abs() < 1e-3, "{}", b.speed());
    }

    #[test]
    fn never_enters_rock_and_slides_along_walls() {
        let field = Basin {
            floor: 100.0,
            wall: 50.0,
        };
        let t = BodyTuning::default();
        // Aim diagonally into the floor: it ends on the floor, further east,
        // never in rock.
        let mut b = Body::at(TrenchPos::new(0.0, 0.0, 95.0));
        let target = TrenchPos::new(30.0, 0.0, 120.0);
        for _ in 0..60 * 60 {
            steer(&mut b, &go(target, 1.5), &t, &field, DT);
            assert!(
                obstruction(&field, b.pos, t.radius_m).is_none(),
                "{:?}",
                b.pos
            );
        }
        assert!(b.pos.z > 98.0, "down at the floor: {:?}", b.pos);
        assert!(b.pos.x > 20.0, "slid east along it: {:?}", b.pos);
        // Straight into the wall's corner: stops, still clear.
        let corner = TrenchPos::new(80.0, 0.0, 130.0);
        for _ in 0..60 * 60 {
            steer(&mut b, &go(corner, 1.5), &t, &field, DT);
            assert!(
                obstruction(&field, b.pos, t.radius_m).is_none(),
                "{:?}",
                b.pos
            );
        }
        assert!(b.pos.x < 50.0 && b.pos.z < 100.0, "{:?}", b.pos);
    }

    #[test]
    fn shortcuts_only_through_open_water() {
        let field = Basin {
            floor: 100.0,
            wall: 50.0,
        };
        let pos = TrenchPos::new(0.0, 0.0, 90.0);
        let via_node = go(TrenchPos::new(-20.0, 0.0, 90.0), 1.0);
        // Open water to the goal: straight there, same speed.
        let goal = TrenchPos::new(10.0, 10.0, 95.0);
        let i = local_shortcut(&via_node, Some(goal), pos, 0.6, &field);
        assert_eq!(i.waypoint, Some(goal));
        assert_eq!(i.depth_target_m, Some(95.0));
        assert_eq!(i.speed_mps, 1.0);
        // Rock in the way (past the wall, or in the floor): the brain's route.
        for blocked in [
            TrenchPos::new(60.0, 0.0, 90.0),
            TrenchPos::new(0.0, 0.0, 105.0),
        ] {
            assert_eq!(
                local_shortcut(&via_node, Some(blocked), pos, 0.6, &field),
                via_node
            );
        }
        // Holding stays holding.
        assert_eq!(
            local_shortcut(&Intent::HOLD, Some(goal), pos, 0.6, &field),
            Intent::HOLD
        );
    }

    /// Open water but for a slab of rock across the way north, `|y| < 1`, that
    /// leaves the water west of `x = gap`.
    struct Slab {
        gap: f32,
    }

    impl DensityField for Slab {
        fn density(&self, p: TrenchPos) -> f32 {
            (0.5 + (1.0 - p.y.abs()).min(p.x - self.gap) / 2.0).clamp(0.0, 1.0)
        }

        fn gradient(&self, p: TrenchPos) -> Vec3 {
            if 1.0 - p.y.abs() < p.x - self.gap {
                Vec3::new(0.0, -0.5 * p.y.signum(), 0.0)
            } else {
                Vec3::new(0.5, 0.0, 0.0)
            }
        }
    }

    /// Q354: the middle of a big body fits past the slab's end, the body does
    /// not. It goes round, and a straight push would have wedged it.
    #[test]
    fn a_big_body_goes_round_a_corner_its_middle_would_clear() {
        let field = Slab { gap: 2.0 };
        let t = BodyTuning {
            radius_m: 6.0,
            half_height_m: Some(3.0),
            accel_mps2: 1.0,
            contact_gap_m: 1.0,
        };
        let (from, to) = (
            TrenchPos::new(0.0, -14.0, 50.0),
            TrenchPos::new(0.0, 14.0, 50.0),
        );
        assert!(line_of_water(&field, from, to, 0.5), "a small one fits");
        assert!(!line_of_water(&field, from, to, t.extent()));
        let via = detour(&field, from, to, t.extent()).expect("a way round");
        assert!(via.x <= -4.0 + 1e-3, "{via:?}");

        let mut b = Body::at(from);
        let mut course = Course::default();
        for _ in 0..60 * 30 {
            let i = course.follow(&go(to, 3.5), Some(to), b.pos, t.extent(), &field);
            steer(&mut b, &i, &t, &field, DT);
        }
        assert!((b.pos.y - to.y).abs() < 0.2, "{:?}", b.pos);
        // Nowhere to go at all: the brain's way, as it is.
        let walled = Slab { gap: -500.0 };
        assert_eq!(detour(&walled, from, to, t.extent()), None);
        let i = go(to, 3.5);
        assert_eq!(local_shortcut(&i, Some(to), from, t.extent(), &walled), i);
    }

    #[test]
    fn a_course_is_kept_a_quarter_second_and_dropped_when_holding() {
        let field = Basin {
            floor: 100.0,
            wall: 100.0,
        };
        let pos = TrenchPos::new(0.0, 0.0, 50.0);
        let (a, b) = (
            TrenchPos::new(0.0, 20.0, 50.0),
            TrenchPos::new(20.0, 0.0, 50.0),
        );
        let mut c = Course::default();
        let to = |c: &mut Course, p| c.follow(&go(p, 1.0), Some(p), pos, 0.6, &field).waypoint;
        assert_eq!(to(&mut c, a), Some(a));
        for _ in 1..COURSE_TICKS {
            assert_eq!(to(&mut c, b), Some(a), "kept");
        }
        assert_eq!(to(&mut c, b), Some(b), "looked at again");
        assert_eq!(
            c.follow(&Intent::HOLD, Some(a), pos, 0.6, &field),
            Intent::HOLD
        );
        assert_eq!(to(&mut c, a), Some(a), "a new one at once");
    }

    #[test]
    fn nan_density_is_rock() {
        struct Void;
        impl DensityField for Void {
            fn density(&self, _: TrenchPos) -> f32 {
                f32::NAN
            }
            fn gradient(&self, _: TrenchPos) -> Vec3 {
                Vec3::ZERO
            }
        }
        let mut b = Body::at(TrenchPos::new(0.0, 0.0, 0.0));
        b.vel = Vec3::X;
        move_body(&mut b, &Void, 0.5, DT);
        assert_eq!(b.pos, TrenchPos::new(0.0, 0.0, 0.0));
        assert_eq!(b.vel, Vec3::ZERO);
    }

    #[test]
    fn hull_frame_round_trips_and_measures_the_gap() {
        let hull = Hull {
            pos: TrenchPos::new(10.0, 20.0, 3040.0),
            heading: std::f32::consts::FRAC_PI_2, // facing east
            half: Vec3::new(3.0, 1.5, 1.5),
        };
        // 5 m east is 5 m ahead.
        let ahead = TrenchPos::new(15.0, 20.0, 3040.0);
        let l = hull.to_local(ahead);
        assert!((l - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-4, "{l}");
        let back = hull.to_world(l);
        assert!((back.x - ahead.x).abs() < 1e-4 && (back.y - ahead.y).abs() < 1e-4);
        // Starboard of an east-facing hull is south.
        let s = hull.to_world(Vec3::new(0.0, 2.0, 0.0));
        assert!(
            (s.y - 18.0).abs() < 1e-4 && (s.x - 10.0).abs() < 1e-4,
            "{s:?}"
        );
        // Gaps: 5 m ahead is 2 m off the bow (minus the radius); 2 m to
        // starboard is 0.5 m off the side.
        assert!((hull_gap_m(&hull, ahead, 0.5) - 1.5).abs() < 1e-4);
        let side = hull.to_world(Vec3::new(0.0, 2.0, 0.0));
        assert!((hull_gap_m(&hull, side, 0.0) - 0.5).abs() < 1e-4);
        // Attaching puts the body on the surface, and it follows the hull.
        let a = Attachment::at(&hull, side);
        assert!((a.offset - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-4);
        let turned = Hull {
            heading: 0.0,
            ..hull
        };
        let p = a.world_pos(&turned);
        assert!(
            (p.x - 11.5).abs() < 1e-4 && (p.y - 20.0).abs() < 1e-4,
            "{p:?}"
        );
    }
}
