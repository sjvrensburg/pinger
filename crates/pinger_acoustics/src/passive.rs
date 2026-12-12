//! The passive ambient sweep (P2-18): a slow, silent, rotating beam that
//! faintly paints nearby walls between pings.
//!
//! It is game fiction ("ambient-noise imaging"), not real passive sonar: the
//! sub's hydrophones image the walls by the faint background noise they
//! scatter. It gives orientation without clarity, and pings stay the only way
//! to see clearly. It makes **no sound** (no [`Emission`]), so creatures never
//! hear it.
//!
//! # The beam
//! The beam turns once every `period_s` (10 s), **clockwise as seen north-up**,
//! starting at bearing 0 (north) when the sweep starts. Bearings are compass
//! radians like the vessel heading: `0` = north (`+y`), `π/2` = east (`+x`).
//! The turn is cut into `rays_per_turn` fixed rays (720: one every 0.5°); a
//! tick casts every ray whose bearing the beam swept during that tick, so the
//! rays are the same every turn whatever the tick length.
//!
//! # Own noise masks it
//! The **masking level** is the sub's own noise this tick: the power sum in
//! dB of its own emissions in force (the continuous sources of this tick,
//! plus impulses such as blows, floods, impacts, creaks and own pings while
//! within their `duration_s`; [`OwnNoise`]). From it, with
//! `m = clamp((level − quiet_db) / (deaf_db − quiet_db), 0, 1)`:
//!
//! ```text
//! range   = full_range_m + (min_range_m − full_range_m) · m     (linear in dB)
//! dropout = dropout_quiet + (dropout_deaf − dropout_quiet) · m
//! jitter  = jitter_quiet_m + (jitter_deaf_m − jitter_quiet_m) · m
//! ```
//!
//! With the default noise model (`pinger_vessel::noise`) an idle sub with
//! scrubber, heater and thrusters on is about 101.5 dB: the full 30 m. Half
//! throttle (≈ 112.5 dB) gives about 20 m, full throttle (≈ 125 dB) about
//! 9 m; cavitation or a running pump less, and an own ping deafens it for the
//! ping's duration (a few ticks). Silence (no emission at all) is the full
//! range.
//!
//! # Painting
//! Each ray marches through the cells of the active slice (a cell lookup
//! supplied by the caller: `None` for water, `Some(reflection)` for solid)
//! to the **first** solid cell (occlusion: nothing behind a wall is ever
//! painted), out to the range. A hit within range becomes a [`SweepDot`]
//! unless it drops out (probability `dropout`). The dot sits where the ray
//! enters the wall, moved by a random offset uniform in a disc of radius
//! `jitter`, and its strength (phosphor persistence units, like
//! `phosphor::PhosphorTexel::green`) is
//!
//! ```text
//! dot_brightness · reflection^reflectivity_exponent
//!                · (1 − range_falloff · (distance / range)²)
//!                · (1 + brightness_jitter · (2u − 1))
//! ```
//!
//! so silt (reflection 0.25) paints dimmer than rock (0.92) and metal (0.98)
//! a little brighter, and dots fade toward the edge of the range. The
//! material itself is never exposed. A dot fades linearly to zero over
//! `fade_s` after it is painted (`fade_s ≤ period_s`, so it is gone before
//! the beam comes round again) and is then dropped.
//!
//! # Determinism
//! All randomness comes from a ChaCha8 stream per tick, seeded from the run
//! seed's [`PASSIVE_STREAM`] sub-seed and the tick
//! (`seed.derive(PASSIVE_STREAM).derive_index(tick)`). Every ray draws the
//! same four numbers whether it hits or not, so one ray's outcome never
//! shifts another's. Given the same state, inputs and tunables, a step is
//! bit-identical; [`PassiveSweep::hash_into`] feeds everything (beam, range,
//! dots, impulses in force) into a checksum.

use std::collections::VecDeque;
use std::f32::consts::TAU;

use glam::{IVec2, Vec2};
use pinger_core::units::CELL_SIZE_M;
use pinger_core::{Emission, Seed, StableHasher};
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

/// The labelled sub-stream of the run seed the sweep's grain draws from.
pub const PASSIVE_STREAM: &str = "perception/passive";

/// Largest [`PassiveTuning::rays_per_turn`].
pub const MAX_RAYS_PER_TURN: u32 = 4096;

/// Largest [`PassiveTuning::full_range_m`] (the display raster grows with it).
pub const MAX_RANGE_M: f32 = 120.0;

/// All constants of the sweep (`assets/tuning/passive.ron`). See the
/// [module docs](self) for how each is used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PassiveTuning {
    /// Seconds per full turn of the beam (> 0).
    pub period_s: f32,
    /// Range at or below `quiet_db`, metres.
    pub full_range_m: f32,
    /// Own noise at or below which the range is full, dB.
    pub quiet_db: f32,
    /// Range at or above `deaf_db`, metres (`0..=full_range_m`).
    pub min_range_m: f32,
    /// Own noise at or above which the range is `min_range_m`, dB (> `quiet_db`).
    pub deaf_db: f32,
    /// Seconds a dot takes to fade linearly to dark (`(0, period_s]`).
    pub fade_s: f32,
    /// Strength of a fresh dot on rock at the sub, persistence units (the
    /// phosphor's green: ping returns near the sub are 0.5–3).
    pub dot_brightness: f32,
    /// How much dimmer a dot at the edge of the range is, `[0, 1]`
    /// (quadratic in distance / range).
    pub range_falloff: f32,
    /// Random strength variation per dot, `[0, 1]`: `× (1 ± brightness_jitter)`.
    pub brightness_jitter: f32,
    /// Exponent on the material's reflection coefficient (`>= 0`; 0: every
    /// material paints alike).
    pub reflectivity_exponent: f32,
    /// Share of hits that paint nothing when quiet, `[0, 1]` (the grain floor).
    pub dropout_quiet: f32,
    /// Share of hits that paint nothing when deaf, `[dropout_quiet, 1]`.
    pub dropout_deaf: f32,
    /// Radius of a dot's random offset when quiet, metres (the grain floor).
    pub jitter_quiet_m: f32,
    /// Radius of a dot's random offset when deaf, metres (`>= jitter_quiet_m`).
    pub jitter_deaf_m: f32,
    /// Rays per turn (`1..=MAX_RAYS_PER_TURN`): the beam's angular resolution.
    pub rays_per_turn: u32,
    /// Blur of a dot on the scope, metres (Gaussian sigma; 0: one texel).
    pub dot_blur_m: f32,
    /// Strength of the beam line from the centre out to the range,
    /// persistence units (0: no line).
    pub sweep_line_brightness: f32,
}

impl Default for PassiveTuning {
    fn default() -> Self {
        Self {
            period_s: 10.0,
            full_range_m: 30.0,
            quiet_db: 102.0,
            min_range_m: 4.0,
            deaf_db: 130.0,
            fade_s: 8.0,
            dot_brightness: 0.08,
            range_falloff: 0.5,
            brightness_jitter: 0.4,
            reflectivity_exponent: 0.5,
            dropout_quiet: 0.35,
            dropout_deaf: 0.85,
            jitter_quiet_m: 0.35,
            jitter_deaf_m: 1.5,
            rays_per_turn: 720,
            dot_blur_m: 0.5,
            sweep_line_brightness: 0.02,
        }
    }
}

impl PassiveTuning {
    /// Masking fraction of an own-noise level, `[0, 1]` (0 quiet, 1 deaf).
    /// Silence (`-inf`) is 0; NaN counts as deaf.
    pub fn masking(&self, level_db: f32) -> f32 {
        if level_db.is_nan() {
            return 1.0;
        }
        ((level_db - self.quiet_db) / (self.deaf_db - self.quiet_db)).clamp(0.0, 1.0)
    }

    /// Range at own-noise level `level_db`, metres.
    pub fn range_m(&self, level_db: f32) -> f32 {
        lerp(self.full_range_m, self.min_range_m, self.masking(level_db))
    }

    /// Dropout probability at `level_db`.
    pub fn dropout(&self, level_db: f32) -> f32 {
        lerp(
            self.dropout_quiet,
            self.dropout_deaf,
            self.masking(level_db),
        )
    }

    /// Jitter radius at `level_db`, metres.
    pub fn jitter_m(&self, level_db: f32) -> f32 {
        lerp(
            self.jitter_quiet_m,
            self.jitter_deaf_m,
            self.masking(level_db),
        )
    }

    /// Reject values the sweep cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let finite = [
            ("period_s", self.period_s),
            ("full_range_m", self.full_range_m),
            ("quiet_db", self.quiet_db),
            ("min_range_m", self.min_range_m),
            ("deaf_db", self.deaf_db),
            ("fade_s", self.fade_s),
            ("dot_brightness", self.dot_brightness),
            ("range_falloff", self.range_falloff),
            ("brightness_jitter", self.brightness_jitter),
            ("reflectivity_exponent", self.reflectivity_exponent),
            ("dropout_quiet", self.dropout_quiet),
            ("dropout_deaf", self.dropout_deaf),
            ("jitter_quiet_m", self.jitter_quiet_m),
            ("jitter_deaf_m", self.jitter_deaf_m),
            ("dot_blur_m", self.dot_blur_m),
            ("sweep_line_brightness", self.sweep_line_brightness),
        ];
        for (name, v) in finite {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
        }
        if self.period_s <= 0.0 {
            return Err(format!("period_s {} must be > 0", self.period_s));
        }
        if !(self.full_range_m > 0.0 && self.full_range_m <= MAX_RANGE_M) {
            return Err(format!(
                "full_range_m {} outside (0, {MAX_RANGE_M}]",
                self.full_range_m
            ));
        }
        if !(0.0..=self.full_range_m).contains(&self.min_range_m) {
            return Err(format!(
                "min_range_m {} outside [0, full_range_m {}]",
                self.min_range_m, self.full_range_m
            ));
        }
        if self.deaf_db <= self.quiet_db {
            return Err(format!(
                "deaf_db {} must be above quiet_db {}",
                self.deaf_db, self.quiet_db
            ));
        }
        if !(self.fade_s > 0.0 && self.fade_s <= self.period_s) {
            return Err(format!(
                "fade_s {} outside (0, period_s {}]: dots must be gone before the beam returns",
                self.fade_s, self.period_s
            ));
        }
        let unit = [
            ("range_falloff", self.range_falloff),
            ("brightness_jitter", self.brightness_jitter),
            ("dropout_quiet", self.dropout_quiet),
            ("dropout_deaf", self.dropout_deaf),
        ];
        for (name, v) in unit {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{name} {v} outside [0, 1]"));
            }
        }
        if self.dropout_deaf < self.dropout_quiet {
            return Err(format!(
                "dropout_deaf {} below dropout_quiet {}",
                self.dropout_deaf, self.dropout_quiet
            ));
        }
        let non_negative = [
            ("dot_brightness", self.dot_brightness),
            ("reflectivity_exponent", self.reflectivity_exponent),
            ("jitter_quiet_m", self.jitter_quiet_m),
            ("dot_blur_m", self.dot_blur_m),
            ("sweep_line_brightness", self.sweep_line_brightness),
        ];
        for (name, v) in non_negative {
            if v < 0.0 {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        if self.jitter_deaf_m < self.jitter_quiet_m {
            return Err(format!(
                "jitter_deaf_m {} below jitter_quiet_m {}",
                self.jitter_deaf_m, self.jitter_quiet_m
            ));
        }
        if self.jitter_deaf_m > self.full_range_m || self.dot_blur_m > self.full_range_m {
            return Err("jitter_deaf_m and dot_blur_m must not exceed full_range_m".into());
        }
        if !(1..=MAX_RAYS_PER_TURN).contains(&self.rays_per_turn) {
            return Err(format!(
                "rays_per_turn {} outside 1..={MAX_RAYS_PER_TURN}",
                self.rays_per_turn
            ));
        }
        Ok(())
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// An impulse in force: its level until `end_s`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Impulse {
    end_s: f64,
    level_db: f32,
}

/// The sub's own noise in force, for the masking level (see the
/// [module docs](self#own-noise-masks-it)). Remembers the impulses that are
/// still sounding.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OwnNoise {
    impulses: Vec<Impulse>,
}

impl OwnNoise {
    /// The level over the tick starting at `now_s`, dB (power sum; `-inf`
    /// when silent), given the own emissions that **started this tick**
    /// (`sounds`). Continuous sources count for this tick; impulses count
    /// while `now_s < t + duration_s`, this tick and later ones.
    pub fn level_db(&mut self, now_s: f64, sounds: &[Emission]) -> f32 {
        self.impulses.retain(|i| i.end_s > now_s);
        let power = |db: f32| 10f64.powf(f64::from(db) / 10.0);
        let mut sum = 0.0f64;
        for e in sounds.iter().filter(|e| e.source_level_db.is_finite()) {
            if e.kind.is_continuous() {
                sum += power(e.source_level_db);
            } else {
                let end_s = e.t + f64::from(e.duration_s.max(0.0));
                if end_s > now_s {
                    self.impulses.push(Impulse {
                        end_s,
                        level_db: e.source_level_db,
                    });
                }
            }
        }
        sum += self.impulses.iter().map(|i| power(i.level_db)).sum::<f64>();
        if sum > 0.0 {
            (10.0 * sum.log10()) as f32
        } else {
            f32::NEG_INFINITY
        }
    }

    /// Impulses still sounding.
    pub fn impulses(&self) -> usize {
        self.impulses.len()
    }

    /// Feed the impulses in force into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.impulses.len() as u64);
        for i in &self.impulses {
            h.write_u64(i.end_s.to_bits()).write_f32(i.level_db);
        }
    }
}

/// One painted dot, anchored to the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweepDot {
    /// Where it shows, metres (`x` east, `y` north), jitter included.
    pub pos: Vec2,
    /// The fixed tick it was painted on.
    pub tick: u64,
    /// Strength when fresh, persistence units.
    pub strength: f32,
}

impl SweepDot {
    /// Seconds since it was painted, at fixed tick `tick` of length `dt`.
    pub fn age_s(&self, tick: u64, dt: f32) -> f32 {
        tick.saturating_sub(self.tick) as f32 * dt
    }

    /// Its persistence at `tick`: `strength · (1 − age / fade_s)`, 0 once faded.
    pub fn persistence(&self, tick: u64, dt: f32, fade_s: f32) -> f32 {
        let left = 1.0 - self.age_s(tick, dt) / fade_s;
        if left > 0.0 {
            self.strength * left
        } else {
            0.0
        }
    }
}

/// Where a ray met the first solid cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// Distance from the ray's start to where it enters the cell, metres.
    pub distance_m: f32,
    /// The cell's reflectivity as the lookup gave it.
    pub reflection: f32,
}

/// The unit direction of compass bearing `bearing` (radians): `(sin, cos)`.
pub fn bearing_dir(bearing: f32) -> Vec2 {
    let (s, c) = bearing.sin_cos();
    Vec2::new(s, c)
}

/// March from `origin` (metres) along compass `bearing` through the cells
/// (`CELL_SIZE_M` each) to the first one `cell` calls solid (`Some`), at
/// most `max_m` away (exact grid traversal, Amanatides & Woo). A start inside
/// a solid cell hits at distance 0.
pub fn first_hit(
    origin: Vec2,
    bearing: f32,
    max_m: f32,
    cell: &impl Fn(IVec2) -> Option<f32>,
) -> Option<RayHit> {
    if !(origin.is_finite() && max_m.is_finite()) || max_m < 0.0 {
        return None;
    }
    let p = origin / CELL_SIZE_M;
    let max = max_m / CELL_SIZE_M;
    let dir = bearing_dir(bearing);
    let mut c = p.floor().as_ivec2();
    if let Some(reflection) = cell(c) {
        return Some(RayHit {
            distance_m: 0.0,
            reflection,
        });
    }
    let axis = |d: f32, p: f32, c: i32| -> (i32, f32, f32) {
        if d > 0.0 {
            (1, (c as f32 + 1.0 - p) / d, 1.0 / d)
        } else if d < 0.0 {
            (-1, (p - c as f32) / -d, -1.0 / d)
        } else {
            (0, f32::INFINITY, f32::INFINITY)
        }
    };
    let (sx, mut tx, dx) = axis(dir.x, p.x, c.x);
    let (sy, mut ty, dy) = axis(dir.y, p.y, c.y);
    loop {
        let t = if tx < ty {
            c.x += sx;
            let t = tx;
            tx += dx;
            t
        } else {
            c.y += sy;
            let t = ty;
            ty += dy;
            t
        };
        if t > max {
            return None;
        }
        if let Some(reflection) = cell(c) {
            return Some(RayHit {
                distance_m: t * CELL_SIZE_M,
                reflection,
            });
        }
    }
}

/// One tick's inputs.
#[derive(Debug, Clone, Copy)]
pub struct SweepInput<'a> {
    /// The fixed tick (1-based).
    pub tick: u64,
    /// Tick length, seconds (> 0).
    pub dt: f32,
    /// Simulation time at the start of the tick, seconds.
    pub now_s: f64,
    /// The sub's position, metres (`x` east, `y` north).
    pub origin: Vec2,
    /// The run seed.
    pub seed: Seed,
    /// The sub's own emissions that started this tick.
    pub own_sounds: &'a [Emission],
}

/// What one [`PassiveSweep::step`] did.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SweepTick {
    /// Rays cast.
    pub rays: u32,
    /// Dots painted.
    pub painted: u32,
}

/// The sweep's state: the beam, the range in force, the dots still fading
/// and the own impulses still sounding. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PassiveSweep {
    /// Beam bearing in turns, `[0, 1)` (0 north, clockwise).
    turn: f64,
    /// Own noise this tick, dB.
    masking_db: f32,
    /// Range this tick, metres.
    range_m: f32,
    /// Live dots, oldest first.
    dots: VecDeque<SweepDot>,
    noise: OwnNoise,
}

impl PassiveSweep {
    /// A sweep with its beam at north and nothing painted.
    pub fn new() -> Self {
        Self::default()
    }

    /// Beam bearing, compass radians `[0, 2π)`.
    pub fn bearing(&self) -> f32 {
        (self.turn * std::f64::consts::TAU) as f32
    }

    /// Range in force since the last step, metres (0 before the first).
    pub fn range_m(&self) -> f32 {
        self.range_m
    }

    /// Own noise at the last step, dB (`-inf` when silent).
    pub fn masking_db(&self) -> f32 {
        self.masking_db
    }

    /// Live dots, oldest first.
    pub fn dots(&self) -> impl ExactSizeIterator<Item = &SweepDot> + '_ {
        self.dots.iter()
    }

    /// Number of live dots.
    pub fn dot_count(&self) -> usize {
        self.dots.len()
    }

    /// One fixed tick: measure the own noise, drop faded dots, turn the beam
    /// and paint what its new rays hit. `cell` looks up the active slice
    /// (`None`: water; `Some(reflection)`: solid, `[0, 1]`).
    pub fn step(
        &mut self,
        input: &SweepInput<'_>,
        cell: &impl Fn(IVec2) -> Option<f32>,
        tuning: &PassiveTuning,
    ) -> SweepTick {
        let level = self.noise.level_db(input.now_s, input.own_sounds);
        self.masking_db = level;
        let range = tuning.range_m(level);
        self.range_m = range;
        let dropout = tuning.dropout(level);
        let jitter = tuning.jitter_m(level);

        let (tick, dt, fade) = (input.tick, input.dt, tuning.fade_s);
        while self.dots.front().is_some_and(|d| d.age_s(tick, dt) >= fade) {
            self.dots.pop_front();
        }

        let rays = u64::from(tuning.rays_per_turn);
        let start = self.turn;
        let end = start + f64::from(dt) / f64::from(tuning.period_s);
        let first = (start * rays as f64).ceil() as u64;
        let last = (end * rays as f64).ceil() as u64;
        self.turn = end.fract();

        let mut rng =
            ChaCha8Rng::seed_from_u64(input.seed.derive(PASSIVE_STREAM).derive_index(tick).0);
        let mut unit = || (rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32;
        let mut out = SweepTick::default();
        for i in first..last {
            out.rays += 1;
            let (u_drop, u_r, u_a, u_b) = (unit(), unit(), unit(), unit());
            let bearing = (i % rays) as f32 / rays as f32 * TAU;
            let Some(hit) = first_hit(input.origin, bearing, range, cell) else {
                continue;
            };
            if u_drop < dropout {
                continue;
            }
            let reflect = hit
                .reflection
                .clamp(0.0, 1.0)
                .powf(tuning.reflectivity_exponent);
            let edge = if range > 0.0 {
                1.0 - tuning.range_falloff * (hit.distance_m / range).powi(2)
            } else {
                1.0
            };
            let strength = tuning.dot_brightness
                * reflect
                * edge
                * (1.0 + tuning.brightness_jitter * (2.0 * u_b - 1.0));
            if strength <= 0.0 {
                continue;
            }
            let at = input.origin + bearing_dir(bearing) * hit.distance_m;
            let offset = bearing_dir(u_a * TAU) * (jitter * u_r.sqrt());
            self.dots.push_back(SweepDot {
                pos: at + offset,
                tick,
                strength,
            });
            out.painted += 1;
        }
        // Bounded: one turn's rays at most (fade_s <= period_s keeps it there).
        while self.dots.len() > tuning.rays_per_turn as usize {
            self.dots.pop_front();
        }
        out
    }

    /// Feed the whole state into a checksum (floats by bit pattern, dots
    /// oldest first).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.turn.to_bits())
            .write_f32(self.masking_db)
            .write_f32(self.range_m)
            .write_u64(self.dots.len() as u64);
        for d in &self.dots {
            h.write_f32s(&[d.pos.x, d.pos.y, d.strength])
                .write_u64(d.tick);
        }
        self.noise.hash_into(h);
    }
}

#[cfg(test)]
mod tests;
