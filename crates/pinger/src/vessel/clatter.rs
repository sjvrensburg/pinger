//! Clatter charges (P3-07): decoys the sub throws, which sink, land and
//! then click like pings, so a creature that hunts by ear goes to them
//! instead of the sub.
//!
//! # Inventory and launch
//! A dive starts with `charges` of them ([`ClatterTuning`],
//! `assets/tuning/clatter.ron`; 3 in the vertical slice). Each
//! `PilotAction::Decoy` (in issue order, while the dive has not ended)
//! launches one if any are left and does nothing otherwise. A charge leaves
//! the launcher at the sub's hull centre, at `launch_speed_mps` along the
//! sub's heading, pitched `launch_pitch_deg` below the horizontal, on top
//! of the sub's own velocity: the pilot aims by turning the sub. The launch
//! is one of the sub's own sounds, a small thunk
//! ([`EmissionKind::ClatterLaunch`], `launch_level_db` 100 dB, Low; open
//! question Q69): about as far-reaching as idling thrusters.
//!
//! # Flight
//! A point that sinks (simple ballistic motion with linear drag), per fixed
//! tick `dt`, semi-implicit:
//!
//! ```text
//! v ← v + (g·down − k·v)·dt        g = sink_accel_mps2, k = drag_per_s
//! p ← p + v·dt                      (terminal sink speed g / k)
//! ```
//!
//! If the step's end is solid rock (`DensityField::is_solid`), the charge
//! **lands**: it stops at the last open point of the step (bisected to a
//! sixteenth of the step) and lodges there, velocity zero, for good (open
//! question Q68). It never enters rock. Landing **arms** it; so does
//! `arm_after_s` of flight without landing (a charge thrown over a deep
//! drop arms on the way down and keeps sinking until it lands).
//!
//! # Clicks
//! On arming, the charge draws its clicks from the run seed's
//! [`CLATTER_STREAM`] sub-stream, per charge index
//! (`derive(CLATTER_STREAM).derive_index(index)`), so they never depend on
//! anything else in the run: a count `n` uniform in
//! `[clicks_min, clicks_max]` (3–6), and click `i` (`0..n`) at
//!
//! ```text
//! t_i = click_span_s / n · (i + ½ + click_jitter · (u_i − ½))     u_i uniform in [0, 1)
//! ```
//!
//! seconds after arming (rounded to whole ticks, at least one tick), so the
//! clicks spread over `click_span_s` (10 s) in order, with irregular gaps.
//! Each is one [`EmissionKind::ClatterClick`] impulse from the charge's
//! position at that tick: `click_level_db` 150 dB, `click_band` High,
//! `click_duration_s`. Creatures hear them as they hear any loud impulse
//! (a ping at 150 dB); the pilot's hydrophone hears them as `clatter.click`
//! cues with a bearing, never as its own sound (`EmissionKind::is_foreign`).
//! A click is **not a ping**: it makes no wave ping and so never lights the
//! scope (open question Q68). After its last click a charge is spent and
//! stays where it lies, silent.
//!
//! # Order and determinism
//! `FixedUpdate`, [`ClatterSystems::Step`], in a dive: after the vessel
//! step and every other producer of sounds this tick (the creatures'
//! [`AiSystems::Emit`](crate::ai::AiSystems::Emit)), before the passive
//! sweep, the HUD and [`AcousticsSystems::Record`]. Existing charges move
//! and click first, then this tick's launches. [`ClatterState`] (the
//! charges left and every charge launched this dive, in launch order) is
//! inserted on entering a dive, removed on leaving it, and hashed in
//! `DeterminismSystems::Contribute`.
//!
//! # Fairness (ADR 0008)
//! The fair observation carries only the charges left (the HUD's `DECOYS`
//! row, `HudFrame.decoys`) and what the hydrophone hears; where the charges
//! are is oracle data (`OracleObservation.decoys`, the replay viewer's
//! map).

use bevy::prelude::*;
use pinger_agent_protocol::{PilotAction, PilotCommand};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, DensityField, Emission, EmissionKind, Seed, StableHasher, TrenchPos};
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use super::{DiveEnded, Vessel, VesselSystems};
use crate::acoustics::AcousticsSystems;
use crate::ai::AiSystems;
use crate::command::CurrentCommands;
use crate::determinism::{DeterminismSystems, StateHash};
use crate::emission::SoundEmitted;
use crate::perception::PerceptionSystems;
use crate::runtime::RunSeed;
use crate::sim::SimTick;
use crate::state::AppState;
use crate::trench::CurrentSector;
use crate::tuning::Tuned;

/// The labelled sub-stream of the run seed the clicks draw from.
pub const CLATTER_STREAM: &str = "vessel/clatter";

/// Most charges a dive may start with.
pub const MAX_CHARGES: u8 = 32;

/// Most clicks one charge may make.
pub const MAX_CLICKS: u8 = 64;

/// The clatter charges' constants (`assets/tuning/clatter.ron`). See the
/// [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClatterTuning {
    /// Charges carried at the start of a dive (`<= 32`).
    pub charges: u8,
    /// Launch speed relative to the sub, m/s (>= 0).
    pub launch_speed_mps: f32,
    /// Launch direction below the horizontal along the heading, degrees
    /// (`[-90, 90]`; negative throws upward).
    pub launch_pitch_deg: f32,
    /// Net downward acceleration (weight less buoyancy), m/s² (> 0).
    pub sink_accel_mps2: f32,
    /// Linear drag, 1/s (> 0): terminal sink speed `sink_accel / drag`.
    pub drag_per_s: f32,
    /// A charge still in flight arms after this long, seconds (>= 0).
    pub arm_after_s: f32,
    /// Fewest clicks per charge (>= 1).
    pub clicks_min: u8,
    /// Most clicks per charge (`[clicks_min, 64]`).
    pub clicks_max: u8,
    /// The clicks spread over this long after arming, seconds (> 0).
    pub click_span_s: f32,
    /// How irregular the gaps are, a fraction of a slot (`[0, 1]`).
    pub click_jitter: f32,
    /// Source level of a click, dB at 1 m.
    pub click_level_db: f32,
    /// A click's band.
    pub click_band: Band,
    /// How long a click lasts, seconds (> 0).
    pub click_duration_s: f32,
    /// Source level of the launch thunk, dB at 1 m.
    pub launch_level_db: f32,
    /// The thunk's band.
    pub launch_band: Band,
    /// How long the thunk lasts, seconds (> 0).
    pub launch_duration_s: f32,
}

impl Default for ClatterTuning {
    fn default() -> Self {
        Self {
            charges: 3,
            launch_speed_mps: 12.0,
            launch_pitch_deg: 15.0,
            sink_accel_mps2: 0.6,
            drag_per_s: 0.4,
            arm_after_s: 15.0,
            clicks_min: 3,
            clicks_max: 6,
            click_span_s: 10.0,
            click_jitter: 0.8,
            click_level_db: 150.0,
            click_band: Band::High,
            click_duration_s: 0.05,
            launch_level_db: 100.0,
            launch_band: Band::Low,
            launch_duration_s: 0.15,
        }
    }
}

impl ClatterTuning {
    /// Reject values the charges cannot work with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("launch_speed_mps", self.launch_speed_mps),
            ("launch_pitch_deg", self.launch_pitch_deg),
            ("sink_accel_mps2", self.sink_accel_mps2),
            ("drag_per_s", self.drag_per_s),
            ("arm_after_s", self.arm_after_s),
            ("click_span_s", self.click_span_s),
            ("click_jitter", self.click_jitter),
            ("click_level_db", self.click_level_db),
            ("click_duration_s", self.click_duration_s),
            ("launch_level_db", self.launch_level_db),
            ("launch_duration_s", self.launch_duration_s),
        ] {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
        }
        if self.charges > MAX_CHARGES {
            return Err(format!("charges {} above {MAX_CHARGES}", self.charges));
        }
        if self.launch_speed_mps < 0.0 || self.arm_after_s < 0.0 {
            return Err("launch_speed_mps and arm_after_s must be >= 0".into());
        }
        if !(-90.0..=90.0).contains(&self.launch_pitch_deg) {
            return Err(format!(
                "launch_pitch_deg {} outside [-90, 90]",
                self.launch_pitch_deg
            ));
        }
        if self.sink_accel_mps2 <= 0.0 || self.drag_per_s <= 0.0 {
            return Err("sink_accel_mps2 and drag_per_s must be > 0".into());
        }
        if !(1 <= self.clicks_min
            && self.clicks_min <= self.clicks_max
            && self.clicks_max <= MAX_CLICKS)
        {
            return Err(format!(
                "need 1 <= clicks_min ({}) <= clicks_max ({}) <= {MAX_CLICKS}",
                self.clicks_min, self.clicks_max
            ));
        }
        if self.click_span_s <= 0.0 || self.click_duration_s <= 0.0 || self.launch_duration_s <= 0.0
        {
            return Err("click_span_s and the durations must be > 0".into());
        }
        if !(0.0..=1.0).contains(&self.click_jitter) {
            return Err(format!("click_jitter {} outside [0, 1]", self.click_jitter));
        }
        Ok(())
    }

    /// The terminal sink speed, m/s.
    pub fn terminal_sink_mps(&self) -> f32 {
        self.sink_accel_mps2 / self.drag_per_s
    }
}

/// One charge thrown this dive. See the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct ClatterCharge {
    /// Launch order in the dive, from 0.
    pub index: u32,
    /// The fixed tick it was launched on.
    pub launched_tick: u64,
    /// Position, metres (`z` depth, positive down).
    pub pos: TrenchPos,
    /// Velocity, m/s (`z` down).
    pub vel: Vec3,
    /// It lies against rock (and moves no more).
    pub landed: bool,
    /// The tick it armed on, once armed.
    pub armed_tick: Option<u64>,
    /// The ticks of its clicks (drawn on arming), increasing.
    pub clicks: Vec<u64>,
    /// How many of them it has made.
    pub clicked: u32,
}

impl ClatterCharge {
    /// Charge `index`, launched on `tick` from a sub at `pos` moving at
    /// `vel`, facing compass `heading` (radians).
    pub fn launch(
        index: u32,
        tick: u64,
        pos: TrenchPos,
        vel: Vec3,
        heading: f32,
        tuning: &ClatterTuning,
    ) -> Self {
        let (sh, ch) = heading.sin_cos();
        let (sp, cp) = tuning.launch_pitch_deg.to_radians().sin_cos();
        let dir = Vec3::new(sh * cp, ch * cp, sp);
        Self {
            index,
            launched_tick: tick,
            pos,
            vel: vel + dir * tuning.launch_speed_mps,
            landed: false,
            armed_tick: None,
            clicks: Vec::new(),
            clicked: 0,
        }
    }

    /// Armed (its clicks are drawn).
    pub fn armed(&self) -> bool {
        self.armed_tick.is_some()
    }

    /// Armed, and every click made.
    pub fn spent(&self) -> bool {
        self.armed() && self.clicked as usize >= self.clicks.len()
    }

    /// Clicks still to come (0 before arming).
    pub fn clicks_left(&self) -> u32 {
        (self.clicks.len() as u32).saturating_sub(self.clicked)
    }

    /// `sinking`, `armed` (clicking) or `spent`.
    pub fn state_label(&self) -> &'static str {
        if !self.armed() {
            "sinking"
        } else if self.spent() {
            "spent"
        } else {
            "armed"
        }
    }

    /// One step of flight (see the [module docs](self#flight)); returns
    /// whether it landed in this step.
    pub fn fly(&mut self, field: &dyn DensityField, tuning: &ClatterTuning, dt: f32) -> bool {
        if self.landed {
            return false;
        }
        let accel = Vec3::Z * tuning.sink_accel_mps2 - self.vel * tuning.drag_per_s;
        self.vel += accel * dt;
        let step = self.vel * dt;
        let to = offset(self.pos, step);
        if !field.is_solid(to) {
            self.pos = to;
            return false;
        }
        // Bisect for the last open point of the step.
        let (mut open, mut solid) = (0.0f32, 1.0f32);
        for _ in 0..4 {
            let mid = 0.5 * (open + solid);
            if field.is_solid(offset(self.pos, step * mid)) {
                solid = mid;
            } else {
                open = mid;
            }
        }
        self.pos = offset(self.pos, step * open);
        self.vel = Vec3::ZERO;
        self.landed = true;
        true
    }

    /// Arm on `tick`: draw the clicks (see the [module docs](self#clicks)).
    pub fn arm(&mut self, tick: u64, seed: Seed, tuning: &ClatterTuning) {
        self.armed_tick = Some(tick);
        self.clicks = click_ticks(seed, self.index, tick, tuning);
        self.clicked = 0;
    }

    /// Feed every field into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(u64::from(self.index))
            .write_u64(self.launched_tick)
            .write_f32s(&[
                self.pos.x, self.pos.y, self.pos.z, self.vel.x, self.vel.y, self.vel.z,
            ])
            .write_bool(self.landed)
            .write_u64(self.armed_tick.unwrap_or(u64::MAX))
            .write_u64(self.clicks.len() as u64);
        for t in &self.clicks {
            h.write_u64(*t);
        }
        h.write_u64(u64::from(self.clicked));
    }
}

fn offset(p: TrenchPos, d: Vec3) -> TrenchPos {
    TrenchPos::new(p.x + d.x, p.y + d.y, p.z + d.z)
}

/// Uniform in `[0, 1)` from 24 random bits.
fn unit(rng: &mut ChaCha8Rng) -> f32 {
    (rng.next_u64() >> 40) as f32 / (1u64 << 24) as f32
}

/// The click ticks of charge `index` armed on `armed_tick` in a run with
/// `seed`: see the [module docs](self#clicks).
pub fn click_ticks(seed: Seed, index: u32, armed_tick: u64, tuning: &ClatterTuning) -> Vec<u64> {
    let stream = seed.derive(CLATTER_STREAM).derive_index(u64::from(index));
    let mut rng = ChaCha8Rng::seed_from_u64(stream.0);
    let (lo, hi) = (
        u64::from(tuning.clicks_min),
        u64::from(tuning.clicks_max.max(tuning.clicks_min)),
    );
    let n = lo + rng.next_u64() % (hi - lo + 1);
    let slot = tuning.click_span_s / n as f32;
    let mut out: Vec<u64> = Vec::with_capacity(n as usize);
    for i in 0..n {
        let u = unit(&mut rng);
        let t = slot * (i as f32 + 0.5 + tuning.click_jitter * (u - 0.5));
        let ticks = ((f64::from(t) * FIXED_TICK_HZ).round() as u64).max(1);
        let at = armed_tick + ticks;
        // Strictly increasing, even when a tiny span rounds two together.
        let at = out.last().map_or(at, |&prev| at.max(prev + 1));
        out.push(at);
    }
    out
}

/// The charges of this dive. See the [module docs](self).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct ClatterState {
    /// Charges left to throw.
    pub remaining: u8,
    /// Every charge thrown this dive, in launch order.
    pub charges: Vec<ClatterCharge>,
}

impl ClatterState {
    /// A dive's start: `charges` in the rack, none thrown.
    pub fn new(charges: u8) -> Self {
        Self {
            remaining: charges,
            charges: Vec::new(),
        }
    }

    /// Feed the state into a checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write(&[self.remaining])
            .write_u64(self.charges.len() as u64);
        for c in &self.charges {
            c.hash_into(h);
        }
    }
}

/// The sub as the launcher sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Launcher {
    /// Hull centre, metres.
    pub pos: TrenchPos,
    /// Velocity, m/s.
    pub vel: Vec3,
    /// Compass heading, radians.
    pub heading: f32,
}

impl Launcher {
    /// The launcher of `sub`.
    pub fn of(sub: &Vessel) -> Self {
        Self {
            pos: sub.state.pos,
            vel: sub.state.vel,
            heading: sub.state.heading,
        }
    }
}

/// How many charges `cmd` asks to throw.
pub fn commanded_decoys(cmd: &PilotCommand) -> usize {
    cmd.actions
        .iter()
        .filter(|a| matches!(a, PilotAction::Decoy))
        .count()
}

fn sound(kind: EmissionKind, pos: TrenchPos, tick: u64, db: f32, band: Band, dur: f32) -> Emission {
    Emission {
        kind,
        pos,
        t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
        source_level_db: db,
        band,
        duration_s: dur,
        directivity: None,
    }
}

/// One fixed tick of the charges (pure apart from its arguments): every
/// charge flies, arms and clicks, then `launches` new ones leave `sub`
/// while any are left. Returns the tick's sounds, in order.
pub fn step(
    state: &mut ClatterState,
    launches: usize,
    sub: Option<Launcher>,
    tick: u64,
    seed: Seed,
    field: &dyn DensityField,
    tuning: &ClatterTuning,
) -> Vec<Emission> {
    let dt = (1.0 / FIXED_TICK_HZ) as f32;
    let arm_ticks = (f64::from(tuning.arm_after_s) * FIXED_TICK_HZ).round() as u64;
    let mut out = Vec::new();
    for c in &mut state.charges {
        c.fly(field, tuning, dt);
        if !c.armed() && (c.landed || tick.saturating_sub(c.launched_tick) >= arm_ticks) {
            c.arm(tick, seed, tuning);
        }
        while let Some(&at) = c.clicks.get(c.clicked as usize) {
            if at > tick {
                break;
            }
            c.clicked += 1;
            out.push(sound(
                EmissionKind::ClatterClick,
                c.pos,
                tick,
                tuning.click_level_db,
                tuning.click_band,
                tuning.click_duration_s,
            ));
        }
    }
    let Some(sub) = sub else {
        return out;
    };
    for _ in 0..launches {
        if state.remaining == 0 {
            break;
        }
        state.remaining -= 1;
        let index = state.charges.len() as u32;
        state.charges.push(ClatterCharge::launch(
            index,
            tick,
            sub.pos,
            sub.vel,
            sub.heading,
            tuning,
        ));
        out.push(sound(
            EmissionKind::ClatterLaunch,
            sub.pos,
            tick,
            tuning.launch_level_db,
            tuning.launch_band,
            tuning.launch_duration_s,
        ));
    }
    out
}

/// The charges' systems in `FixedUpdate`. See the [module docs](self).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClatterSystems {
    /// Fly, arm, click, launch: after every other producer of sounds,
    /// before the passive sweep, the HUD and the sounds-in-flight record.
    Step,
}

/// The clatter charges. Part of [`VesselPlugin`](super::VesselPlugin).
pub struct ClatterPlugin;

impl Plugin for ClatterPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<SoundEmitted>()
            .configure_sets(
                FixedUpdate,
                ClatterSystems::Step
                    .after(VesselSystems::Step)
                    .after(AiSystems::Emit)
                    .before(AcousticsSystems::Record)
                    .before(PerceptionSystems::Passive)
                    .before(PerceptionSystems::Hud),
            )
            .add_systems(OnEnter(AppState::Dive), fill_rack)
            .add_systems(OnExit(AppState::Dive), empty_rack)
            .add_systems(
                FixedUpdate,
                step_clatter
                    .in_set(ClatterSystems::Step)
                    .run_if(in_state(AppState::Dive))
                    .run_if(resource_exists::<CurrentSector>)
                    .run_if(resource_exists::<ClatterState>),
            )
            .add_systems(
                FixedLast,
                hash_clatter.in_set(DeterminismSystems::Contribute),
            );
    }
}

fn fill_rack(mut commands: Commands, tuning: Res<Tuned<ClatterTuning>>) {
    commands.insert_resource(ClatterState::new(tuning.charges));
}

fn empty_rack(mut commands: Commands) {
    commands.remove_resource::<ClatterState>();
}

/// `FixedUpdate` ([`ClatterSystems::Step`], in a dive): [`step`] with this
/// tick's `Decoy` actions (none once the dive has ended).
#[allow(clippy::too_many_arguments)]
fn step_clatter(
    cmds: Res<CurrentCommands>,
    tick: Res<SimTick>,
    seed: Option<Res<RunSeed>>,
    sector: Res<CurrentSector>,
    tuning: Res<Tuned<ClatterTuning>>,
    ended: Option<Res<DiveEnded>>,
    subs: Query<&Vessel>,
    mut state: ResMut<ClatterState>,
    mut sounds: MessageWriter<SoundEmitted>,
) {
    let launches = if ended.is_some() {
        0
    } else {
        commanded_decoys(&cmds.pilot)
    };
    let sub = subs.iter().next().map(Launcher::of);
    let seed = seed.map_or(Seed(0), |s| s.0);
    let out = step(
        &mut state,
        launches,
        sub,
        tick.0,
        seed,
        &*sector.volume,
        &tuning,
    );
    sounds.write_batch(out.into_iter().map(SoundEmitted));
}

fn hash_clatter(state: Option<Res<ClatterState>>, mut hash: ResMut<StateHash>) {
    if let Some(state) = state {
        hash.add("clatter", |h| state.hash_into(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rock below `floor` metres, water above.
    struct Floor(f32);

    impl DensityField for Floor {
        fn density(&self, p: TrenchPos) -> f32 {
            if p.z >= self.0 { 1.0 } else { 0.0 }
        }

        fn gradient(&self, _: TrenchPos) -> Vec3 {
            Vec3::Z
        }
    }

    fn launcher() -> Launcher {
        Launcher {
            pos: TrenchPos::new(0.0, 0.0, 100.0),
            vel: Vec3::ZERO,
            heading: 0.0,
        }
    }

    fn launch_one(state: &mut ClatterState, tick: u64, field: &dyn DensityField) -> Vec<Emission> {
        step(
            state,
            1,
            Some(launcher()),
            tick,
            Seed(9),
            field,
            &ClatterTuning::default(),
        )
    }

    #[test]
    fn shipped_defaults_validate() {
        assert!(ClatterTuning::default().validate().is_ok());
        let bad = [
            ClatterTuning {
                clicks_min: 0,
                ..ClatterTuning::default()
            },
            ClatterTuning {
                clicks_min: 7,
                clicks_max: 6,
                ..ClatterTuning::default()
            },
            ClatterTuning {
                drag_per_s: 0.0,
                ..ClatterTuning::default()
            },
            ClatterTuning {
                charges: 200,
                ..ClatterTuning::default()
            },
            ClatterTuning {
                click_jitter: 1.5,
                ..ClatterTuning::default()
            },
            ClatterTuning {
                launch_pitch_deg: f32::NAN,
                ..ClatterTuning::default()
            },
        ];
        for t in bad {
            assert!(t.validate().is_err(), "{t:?}");
        }
    }

    #[test]
    fn launches_until_the_rack_is_empty_with_a_thunk_each() {
        let field = Floor(1000.0);
        let mut s = ClatterState::new(3);
        let out = step(
            &mut s,
            2,
            Some(launcher()),
            1,
            Seed(1),
            &field,
            &ClatterTuning::default(),
        );
        assert_eq!(s.remaining, 1);
        assert_eq!(s.charges.len(), 2);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|e| e.kind == EmissionKind::ClatterLaunch
            && e.pos == launcher().pos
            && e.source_level_db == 100.0));
        assert_eq!(launch_one(&mut s, 2, &field).len(), 1);
        assert_eq!(s.remaining, 0);
        let out = launch_one(&mut s, 3, &field);
        assert!(out.is_empty(), "an empty rack does nothing: {out:?}");
        assert_eq!(s.charges.len(), 3);
        assert_eq!(
            s.charges.iter().map(|c| c.index).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        // No sub, no launch.
        let mut s = ClatterState::new(3);
        step(
            &mut s,
            1,
            None,
            1,
            Seed(1),
            &field,
            &ClatterTuning::default(),
        );
        assert_eq!((s.remaining, s.charges.len()), (3, 0));
    }

    #[test]
    fn it_flies_forward_sinks_at_the_terminal_speed_and_lands_on_rock() {
        let t = ClatterTuning::default();
        let field = Floor(120.0);
        let mut s = ClatterState::new(1);
        launch_one(&mut s, 1, &field);
        let v0 = s.charges[0].vel;
        assert!(v0.y > 11.0 && v0.z > 3.0 && v0.x.abs() < 1e-5, "{v0:?}");
        let mut landed_at = None;
        for tick in 2..60 * 60 {
            step(&mut s, 0, None, tick, Seed(9), &field, &t);
            let c = &s.charges[0];
            assert!(c.pos.z < 120.0, "never in rock: {:?}", c.pos);
            if c.landed {
                landed_at = Some(tick);
                break;
            }
            if tick > 8 * 60 {
                assert!((c.vel.z - t.terminal_sink_mps()).abs() < 0.1, "{:?}", c.vel);
            }
        }
        let tick = landed_at.expect("it lands");
        let c = &s.charges[0];
        assert!(c.pos.z > 120.0 - 0.05, "on the floor: {:?}", c.pos);
        assert!(
            c.pos.y > 20.0 && c.pos.y < 30.0,
            "thrown ahead: {:?}",
            c.pos
        );
        assert_eq!(c.vel, Vec3::ZERO);
        assert_eq!(c.armed_tick, Some(tick), "landing arms it");
        // It stays.
        let at = c.pos;
        step(&mut s, 0, None, tick + 1, Seed(9), &field, &t);
        assert_eq!(s.charges[0].pos, at);
    }

    #[test]
    fn it_arms_in_open_water_after_the_timeout() {
        let t = ClatterTuning::default();
        let field = Floor(1.0e6);
        let mut s = ClatterState::new(1);
        launch_one(&mut s, 1, &field);
        let arm = 1 + (t.arm_after_s * 60.0).round() as u64;
        for tick in 2..arm {
            step(&mut s, 0, None, tick, Seed(9), &field, &t);
            assert!(!s.charges[0].armed());
        }
        step(&mut s, 0, None, arm, Seed(9), &field, &t);
        assert_eq!(s.charges[0].armed_tick, Some(arm));
        assert!(!s.charges[0].landed);
    }

    #[test]
    fn clicks_are_three_to_six_over_ten_seconds_seeded_per_charge() {
        let t = ClatterTuning::default();
        let mut counts = [0u32; 7];
        for seed in 0..200u64 {
            for index in 0..3 {
                let ticks = click_ticks(Seed(seed), index, 1000, &t);
                assert_eq!(ticks, click_ticks(Seed(seed), index, 1000, &t));
                let n = ticks.len();
                assert!((3..=6).contains(&n), "{n}");
                counts[n] += 1;
                assert!(ticks.windows(2).all(|w| w[0] < w[1]), "{ticks:?}");
                assert!(ticks[0] > 1000);
                assert!(*ticks.last().expect("clicks") <= 1000 + 600, "{ticks:?}");
            }
        }
        assert!(counts[3..=6].iter().all(|&c| c > 50), "{counts:?}");
        assert_ne!(
            click_ticks(Seed(1), 0, 0, &t),
            click_ticks(Seed(1), 1, 0, &t)
        );
        assert_ne!(
            click_ticks(Seed(1), 0, 0, &t),
            click_ticks(Seed(2), 0, 0, &t)
        );
    }

    #[test]
    fn an_armed_charge_clicks_on_its_ticks_then_is_spent() {
        let t = ClatterTuning::default();
        let field = Floor(101.0);
        let mut s = ClatterState::new(1);
        launch_one(&mut s, 1, &field);
        let mut clicks = Vec::new();
        for tick in 2..60 * 30 {
            for e in step(&mut s, 0, None, tick, Seed(9), &field, &t) {
                assert_eq!(e.kind, EmissionKind::ClatterClick);
                assert_eq!(e.source_level_db, 150.0);
                assert_eq!(e.pos, s.charges[0].pos);
                clicks.push(tick);
            }
        }
        let c = &s.charges[0];
        assert!(c.spent());
        assert_eq!(c.state_label(), "spent");
        assert_eq!(clicks, c.clicks);
        assert_eq!(
            c.clicks,
            click_ticks(Seed(9), 0, c.armed_tick.expect("armed"), &t)
        );
    }

    #[test]
    fn hash_sees_the_state() {
        let hash = |s: &ClatterState| {
            let mut h = StableHasher::new();
            s.hash_into(&mut h);
            h.finish()
        };
        let field = Floor(1000.0);
        let mut a = ClatterState::new(3);
        let h0 = hash(&a);
        launch_one(&mut a, 1, &field);
        let h1 = hash(&a);
        assert_ne!(h0, h1);
        step(
            &mut a,
            0,
            None,
            2,
            Seed(9),
            &field,
            &ClatterTuning::default(),
        );
        assert_ne!(hash(&a), h1, "it moved");
    }
}
