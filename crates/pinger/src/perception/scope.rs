//! The scope as perception data (P1-13): [`ScopeObservation`] and its
//! software raster.
//!
//! # What it reads
//! Only the **displayed** phosphor persistence of the wave window
//! ([`PhosphorField`]: each texel's `green` and `amber`, and its `body` flag,
//! which is the colour the green shows in, Q303), the pose of the
//! [`WaveFocus`] (the sub's own position and heading, which the player knows)
//! and the scope's layout ([`CrtTuning::view_cells`]). Never the material
//! window, never the rest of a texel (the strike brightness `peak`, a negative
//! `age` of an echo not shown yet under `echo_delayed_reveal`, the
//! first-arrival bookkeeping), never the wave field. Unlit geometry therefore
//! cannot show up in it.
//!
//! On the GPU backend the [`PhosphorField`] is empty and so is the
//! observation; GPU observations are screenshots (P1-14).
//!
//! # Geometry: the PPI, as on the human scope
//! The human scope (P1-07, [`crate::crt`]) shows a round PPI `view_cells`
//! cells across (440 with the shipped `crt.ron`), centred on the focus. The
//! observation shows the same disc and nothing more, so an agent never sees
//! further than a player: a square of [`ScopeTuning::size`]² pixels spanning
//! `view_cells` cells (`k = view_cells / size` cells per pixel side, 3.44 at
//! the default 128²), row 0 at the top. Pixels outside the disc are 0.
//!
//! * The **centre** is the focus position rounded to the nearest cell corner
//!   (at most ½ cell, 0.7 m, from where the composite centres the PPI; the
//!   window centre without a focus). A lattice point keeps rotations exact.
//! * **North-up** ([`ScopeOrientation::NorthUp`], the default, as the human
//!   scope in phase 1): north at the top, east at the right.
//! * **Heading-up** ([`ScopeOrientation::HeadingUp`]): the focus heading at
//!   the top, its right-hand side at the right, turned about the centre.
//!   Headings that are multiples of 90° give an exact permutation of the
//!   north-up image (see below).
//!
//! # Downsampling: max-pooling
//! Each pixel takes the maximum over `s × s` sample points (`s = ceil(k)`,
//! at least 1), at the centres of an `s × s` subdivision of the pixel, each
//! read from the cell under it; points outside the disc or the wave window
//! are dark. Samples are at most one cell apart everywhere (also across pixel
//! borders), so every cell row and column is sampled and a wall one cell
//! thick survives at any downsampling. When `k` is a whole number this is the
//! max over the pixel's `k × k` cells.
//!
//! Sample offsets from the centre are odd multiples of `k / (2s)` computed as
//! `integer × constant`, so negating or swapping them is exact and they never
//! land on a cell border; with the lattice centre that makes 90° turns exact.
//!
//! # Quantisation
//! A persistence `v` becomes the byte `q` = the number of thresholds
//! `t_k = saturation · ((k − ½) / 255)^gamma`, `k = 1..=255`, with `t_k ≤ v`
//! ([`Quantiser`]). With `gamma` 1 ([`ScopeQuantisation::Linear`]) that is
//! `round(255 · v / saturation)` (halves up), clamped to `0..=255`;
//! [`ScopeQuantisation::Gamma`] spends more codes on dim glow. Values at or
//! above `saturation` are 255; 0, negatives and NaN are 0. The inverse is
//! `v ≈ saturation · (q / 255)^gamma` (on the wire as `saturation`, `gamma`).
//! The shipped `Gamma(2.0)` at saturation 4 clips nothing the CRT tone curve
//! still distinguishes (`1 − exp(−1.5 · 4)` is 99.8 % white) and resolves a
//! faint 0.05 glow as code 28.
//!
//! # Raster
//! [`ScopeObservation::raster_rgb`] / [`ScopeObservation::to_png`] draw the
//! observation for vision agents on the CPU backend, as the composite does
//! with [`CrtTuning::effects_off`]: per channel the dequantised persistence
//! through the CRT tone curve ([`crate::crt::mapping::tone`] with the
//! [`CrtTuning`] gains), times the shipped [`Palette`]'s `screen` / `caution`
//! (and `contact` for a creature's outline, Q303) in
//! linear light, added to the unlit glass (`screen_face`), clamped, sRGB-encoded. No scanlines, curvature, glow,
//! noise or graticule. An observation with `size` = `view_cells` is the
//! full-resolution raster (one cell per pixel). In a dive the passive ambient
//! sweep (P2-18) is drawn into the green channel as the composite draws it
//! ([`ScopeObservation::with_passive`]: the brightest of the dot raster and
//! the beam line, by `max`); it is not one of the wire planes. So is the
//! heard-bearing smear on it (P5-06, [`ScopeObservation::with_smear`]).
//!
//! # When it is built
//! [`capture_scope`] runs in `FixedUpdate`
//! ([`PerceptionSystems::Scope`](super::PerceptionSystems::Scope), after the
//! wave backend) when [`ScopeCapture`] asks for it, and writes [`LatestScope`].
//! Building one costs a pass over the disc, so it is off by default: an
//! agent session asks for the ticks it observes. [`ScopeObservation::from_field`]
//! builds the same observation on demand between ticks (nothing it reads
//! changes outside `FixedUpdate`).

use bevy::prelude::*;
use image::ImageEncoder;
use pinger_acoustics::passive::PassiveTuning;
use pinger_acoustics::phosphor::PhosphorTexel;
use pinger_agent_protocol::{PilotAction, ScopeFrame, ScopeOrientation};
use pinger_core::CellCoord;
use pinger_core::units::CELL_SIZE_M;
use serde::{Deserialize, Serialize};

use super::bearing::{BearingRingTuning, SweepSmear};
use super::passive::{AmbientSweep, PassiveRaster, SweepLine};
use crate::command::CurrentCommands;
use crate::crt::CrtTuning;
use crate::crt::mapping::tone;
use crate::determinism::StateHash;
use crate::palette::Palette;
use crate::tuning::Tuned;
use crate::wave::{PhosphorField, WaveFocus};

/// Largest [`ScopeTuning::size`] accepted.
pub const MAX_SCOPE_SIZE: u32 = 2048;

/// How persistence maps to bytes (see the [module docs](self#quantisation)).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ScopeQuantisation {
    /// `q = round(255 · v / saturation)`.
    Linear,
    /// `q = round(255 · (v / saturation)^(1 / gamma))` (to threshold
    /// precision); the value is `gamma`, above 0.
    Gamma(f32),
}

impl ScopeQuantisation {
    /// The curve's exponent (1 for linear).
    pub fn gamma(self) -> f32 {
        match self {
            Self::Linear => 1.0,
            Self::Gamma(g) => g,
        }
    }
}

/// Scope observation settings (`assets/tuning/scope.ron`). The disc it shows
/// is the human scope's ([`CrtTuning::view_cells`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScopeTuning {
    /// Side of the observation in pixels (`1..=MAX_SCOPE_SIZE`).
    pub size: u32,
    /// North-up or heading-up.
    pub orientation: ScopeOrientation,
    /// The byte curve.
    pub quantisation: ScopeQuantisation,
    /// Persistence that maps to 255 (above 0).
    pub saturation: f32,
}

impl Default for ScopeTuning {
    fn default() -> Self {
        Self {
            size: 128,
            orientation: ScopeOrientation::NorthUp,
            quantisation: ScopeQuantisation::Gamma(2.0),
            saturation: 4.0,
        }
    }
}

impl ScopeTuning {
    /// Reject settings the observation cannot be built with.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_SCOPE_SIZE).contains(&self.size) {
            return Err(format!("size {} outside 1..={MAX_SCOPE_SIZE}", self.size));
        }
        if !(self.saturation.is_finite() && self.saturation > 0.0) {
            return Err(format!("saturation {} must be > 0", self.saturation));
        }
        let g = self.quantisation.gamma();
        if !(g.is_finite() && g > 0.0 && g <= 8.0) {
            return Err(format!("gamma {g} outside (0, 8]"));
        }
        Ok(())
    }
}

/// Persistence → byte, by threshold count (see the [module docs](self#quantisation)).
#[derive(Debug, Clone)]
pub struct Quantiser {
    thresholds: [f32; 255],
}

impl Quantiser {
    /// The quantiser for `saturation` and `gamma`.
    pub fn new(saturation: f32, gamma: f32) -> Self {
        let mut thresholds = [0.0f32; 255];
        for (i, t) in thresholds.iter_mut().enumerate() {
            let x = i as f32 + 0.5;
            *t = if gamma == 1.0 {
                saturation * x / 255.0
            } else {
                saturation * (x / 255.0).powf(gamma)
            };
        }
        Self { thresholds }
    }

    /// The byte for persistence `v`.
    pub fn quantise(&self, v: f32) -> u8 {
        // At most 255 thresholds can be below `v`, so this always fits.
        self.thresholds.partition_point(|&t| t <= v) as u8
    }
}

/// Where the scope looks: the disc's centre, span and up direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopeGeometry {
    /// World lattice point (a cell corner, in cells) at the image centre.
    pub centre: IVec2,
    /// Cells across the disc (the image side).
    pub span_cells: f32,
    /// Unit world direction of the image's up (`+y` is north).
    pub up: Vec2,
}

impl ScopeGeometry {
    /// The geometry for a focus pose (or the window centre without one),
    /// `view_cells` across, in `orientation`.
    pub fn new(
        focus: Option<&WaveFocus>,
        window_origin: CellCoord,
        n: u32,
        view_cells: f32,
        orientation: ScopeOrientation,
    ) -> Self {
        let centre = match focus {
            Some(f) if f.pos.is_finite() => (f.pos / CELL_SIZE_M).round().as_ivec2(),
            _ => window_origin.0 + IVec2::splat((n / 2) as i32),
        };
        let up = match orientation {
            ScopeOrientation::NorthUp => Vec2::Y,
            ScopeOrientation::HeadingUp => unit_up(focus.map(|f| f.heading)),
        };
        Self {
            centre,
            span_cells: view_cells,
            up,
        }
    }

    /// The right-hand direction of the image.
    pub fn right(&self) -> Vec2 {
        Vec2::new(self.up.y, -self.up.x)
    }
}

/// `heading` normalised, with near-zero components snapped to 0 so that the
/// four compass directions are exact; north for a missing or degenerate one.
fn unit_up(heading: Option<Vec2>) -> Vec2 {
    let Some(h) = heading.filter(|h| h.is_finite() && *h != Vec2::ZERO) else {
        return Vec2::Y;
    };
    let h = h.normalize_or(Vec2::Y);
    let snap = |c: f32| if c.abs() <= f32::EPSILON { 0.0 } else { c };
    let h = Vec2::new(snap(h.x), snap(h.y));
    if h.x == 0.0 {
        Vec2::new(0.0, h.y.signum())
    } else if h.y == 0.0 {
        Vec2::new(h.x.signum(), 0.0)
    } else {
        h
    }
}

/// The scope, as an agent perceives it. See the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct ScopeObservation {
    /// The fixed tick of the phosphor it was built from.
    pub tick: u64,
    /// Side in pixels.
    pub size: u32,
    /// Orientation it was built in.
    pub orientation: ScopeOrientation,
    /// Where it looks. The centre is world geometry for
    /// [`ScopeObservation::pixel_of`]; it is not sent to agents.
    pub geometry: ScopeGeometry,
    /// Persistence that maps to 255.
    pub saturation: f32,
    /// Exponent of the quantisation curve (1 = linear).
    pub gamma: f32,
    /// Green persistence, `size²` bytes, row-major from the top-left.
    pub green: Vec<u8>,
    /// Amber persistence, same layout.
    pub amber: Vec<u8>,
    /// The green persistence of creatures' outlines (the contact colour on
    /// the scope, Q303), same layout; empty while none glows. `green` holds
    /// these pixels too.
    pub contact: Vec<u8>,
    /// The passive ambient sweep (P2-18) as displayed, same layout: the
    /// brightness after the tone curve `[0, 1]` as a byte (max over the
    /// pixel's samples), with the beam line. Empty when not drawn
    /// ([`Self::with_passive`]). Only the raster shows it; it is not a wire
    /// plane (agents read the sweep as `Observation.passive`).
    pub passive: Vec<u8>,
}

impl ScopeObservation {
    /// Build from a window of phosphor texels in toroidal storage order
    /// (`n * n`, at `origin`), looking as `geometry` says. Reads only `green`,
    /// `amber` and `body` of each texel.
    pub fn from_texels(
        tick: u64,
        n: u32,
        origin: CellCoord,
        texels: &[PhosphorTexel],
        geometry: ScopeGeometry,
        tuning: &ScopeTuning,
    ) -> Self {
        assert_eq!(texels.len(), (n as usize).pow(2), "texels must be n * n");
        let size = tuning.size.max(1);
        let gamma = tuning.quantisation.gamma();
        let q = Quantiser::new(tuning.saturation, gamma);
        let (up, right) = (geometry.up, geometry.right());

        let k = geometry.span_cells / size as f32;
        let s = (k.ceil() as i64).max(1);
        // Sample `(x, a)` sits at offset `m · step` from the centre, with
        // `m = 2(x·s + a) + 1 − size·s` (odd) and `step = span / (2·size·s)`.
        let step = geometry.span_cells / (2 * i64::from(size) * s) as f32;
        let offset =
            |x: u32, a: i64| (2 * (i64::from(x) * s + a) + 1 - i64::from(size) * s) as f32 * step;
        let r2 = (geometry.span_cells * 0.5).powi(2);
        let ni = n as i32;

        let len = (size as usize).pow(2);
        let mut green = Vec::with_capacity(len);
        let mut amber = Vec::with_capacity(len);
        let mut contact = Vec::with_capacity(len);
        for y in 0..size {
            for x in 0..size {
                let (mut g, mut a, mut k) = (0.0f32, 0.0f32, 0.0f32);
                for b in 0..s {
                    // Rows grow downwards: negate.
                    let yv = -offset(y, b);
                    for c in 0..s {
                        let xv = offset(x, c);
                        if xv * xv + yv * yv > r2 {
                            continue;
                        }
                        let p = xv * right + yv * up;
                        let cell = geometry.centre + p.floor().as_ivec2();
                        let d = cell - origin.0;
                        if d.x < 0 || d.y < 0 || d.x >= ni || d.y >= ni {
                            continue;
                        }
                        let t = &texels[CellCoord(cell).toroidal_index(n)];
                        g = g.max(t.green);
                        a = a.max(t.amber);
                        k = k.max(t.contact());
                    }
                }
                green.push(q.quantise(g));
                amber.push(q.quantise(a));
                contact.push(q.quantise(k));
            }
        }
        if contact.iter().all(|&b| b == 0) {
            contact.clear();
        }
        Self {
            tick,
            size,
            orientation: tuning.orientation,
            geometry,
            saturation: tuning.saturation,
            gamma,
            green,
            amber,
            contact,
            passive: Vec::new(),
        }
    }

    /// Draw the passive ambient sweep into [`Self::passive`], as the CRT
    /// composite does: per pixel the brightest of `raster` at the same
    /// sample points as the phosphor (world cells → metres), and the beam
    /// `line` one pixel wide.
    pub fn with_passive(mut self, raster: &PassiveRaster, line: Option<&SweepLine>) -> Self {
        let g = self.geometry;
        let size = self.size;
        let (up, right) = (g.up, g.right());
        let k = g.span_cells / size as f32;
        let s = (k.ceil() as i64).max(1);
        let step = g.span_cells / (2 * i64::from(size) * s) as f32;
        let offset =
            |x: u32, a: i64| (2 * (i64::from(x) * s + a) + 1 - i64::from(size) * s) as f32 * step;
        let r2 = (g.span_cells * 0.5).powi(2);
        let centre = g.centre.as_vec2();
        let half_px_m = 0.5 * k * CELL_SIZE_M;
        let mut out = Vec::with_capacity((size as usize).pow(2));
        for y in 0..size {
            for x in 0..size {
                let mut b = 0.0f32;
                for bb in 0..s {
                    let yv = -offset(y, bb);
                    for c in 0..s {
                        let xv = offset(x, c);
                        if xv * xv + yv * yv > r2 {
                            continue;
                        }
                        let at = (centre + xv * right + yv * up) * CELL_SIZE_M;
                        b = b.max(raster.brightness(at));
                    }
                }
                if let Some(line) = line {
                    // The pixel centre, relative to the sub.
                    let px = (x as f32 + 0.5 - size as f32 * 0.5) * k;
                    let py = (size as f32 * 0.5 - y as f32 - 0.5) * k;
                    if px * px + py * py <= r2 {
                        let world = (centre + px * right + py * up) * CELL_SIZE_M;
                        b = b.max(line.at(world - raster.centre, half_px_m));
                    }
                }
                out.push((b * 255.0).round().clamp(0.0, 255.0) as u8);
            }
        }
        self.passive = out;
        self
    }

    /// [`Self::with_passive`] for the sweep `sweep` of a sub at `sub`
    /// (metres) at this observation's tick.
    pub fn with_sweep(
        self,
        sweep: &AmbientSweep,
        sub: Vec2,
        tuning: &PassiveTuning,
        green_gain: f32,
    ) -> Self {
        let raster = PassiveRaster::paint(sweep, sub, self.tick, tuning, green_gain);
        let line = SweepLine::new(sweep, tuning, green_gain);
        self.with_passive(&raster, Some(&line))
    }

    /// Draw the heard-bearing smear (P5-06) into [`Self::passive`] by `max`,
    /// as the composite does: each streak from the sub at `sub` (metres)
    /// `smear_width_px` pixels wide, tapering to dark at its length.
    pub fn with_smear(
        mut self,
        smear: &SweepSmear,
        sub: Vec2,
        tuning: &BearingRingTuning,
        green_gain: f32,
    ) -> Self {
        if smear.streaks.is_empty() {
            return self;
        }
        let g = self.geometry;
        let size = self.size;
        let (up, right) = (g.up, g.right());
        let k = g.span_cells / size as f32;
        let r2 = (g.span_cells * 0.5).powi(2);
        let centre = g.centre.as_vec2();
        let half_width_m = 0.5 * tuning.smear_width_px * k * CELL_SIZE_M;
        let n = (size as usize).pow(2);
        if self.passive.len() != n {
            self.passive = vec![0; n];
        }
        for y in 0..size {
            for x in 0..size {
                let px = (x as f32 + 0.5 - size as f32 * 0.5) * k;
                let py = (size as f32 * 0.5 - y as f32 - 0.5) * k;
                if px * px + py * py > r2 {
                    continue;
                }
                let world = (centre + px * right + py * up) * CELL_SIZE_M;
                let b = smear.brightness(world - sub, half_width_m, tuning, green_gain);
                if b > 0.0 {
                    let i = (y * size + x) as usize;
                    let v = (b * 255.0).round().clamp(0.0, 255.0) as u8;
                    self.passive[i] = self.passive[i].max(v);
                }
            }
        }
        self
    }

    /// Build from the backend's [`PhosphorField`] for a focus pose and the
    /// scope's `view_cells`; `None` while the field has no data (before the
    /// first CPU tick, and always on the GPU backend).
    pub fn from_field(
        field: &PhosphorField,
        focus: Option<&WaveFocus>,
        view_cells: f32,
        tuning: &ScopeTuning,
    ) -> Option<Self> {
        field.is_available().then(|| {
            let geometry = ScopeGeometry::new(
                focus,
                field.origin(),
                field.n(),
                view_cells,
                tuning.orientation,
            );
            Self::from_texels(
                field.tick(),
                field.n(),
                field.origin(),
                field.texels(),
                geometry,
                tuning,
            )
        })
    }

    /// Green byte at column `x`, row `y` (row 0 at the top).
    pub fn green_at(&self, x: u32, y: u32) -> Option<u8> {
        self.index(x, y).map(|i| self.green[i])
    }

    /// Amber byte at column `x`, row `y` (row 0 at the top).
    pub fn amber_at(&self, x: u32, y: u32) -> Option<u8> {
        self.index(x, y).map(|i| self.amber[i])
    }

    /// Creature-outline byte at column `x`, row `y` (0 while none glows).
    pub fn contact_at(&self, x: u32, y: u32) -> Option<u8> {
        self.index(x, y)
            .map(|i| self.contact.get(i).copied().unwrap_or(0))
    }

    fn index(&self, x: u32, y: u32) -> Option<usize> {
        (x < self.size && y < self.size).then(|| (y * self.size + x) as usize)
    }

    /// Cells per pixel side.
    pub fn cells_per_px(&self) -> f32 {
        self.geometry.span_cells / self.size as f32
    }

    /// World metres per pixel side.
    pub fn metres_per_px(&self) -> f32 {
        self.cells_per_px() * CELL_SIZE_M
    }

    /// Unit world direction of the image's up.
    pub fn up(&self) -> Vec2 {
        self.geometry.up
    }

    /// Compass bearing of the image's up, degrees clockwise from north, `[0, 360)`.
    pub fn up_deg(&self) -> f32 {
        let up = self.geometry.up;
        let d = up.x.atan2(up.y).to_degrees();
        if d < 0.0 { d + 360.0 } else { d }
    }

    /// The pixel `(x, y)` whose area holds the centre of world cell `at`,
    /// if it is on the image (inside the square; the disc is not checked).
    /// A test and overlay helper, the inverse of the sampling.
    pub fn pixel_of(&self, at: CellCoord) -> Option<UVec2> {
        let g = &self.geometry;
        let p = (at.0 - g.centre).as_vec2() + Vec2::splat(0.5);
        let half = g.span_cells * 0.5;
        let k = self.cells_per_px();
        let px = ((p.dot(g.right()) + half) / k).floor();
        let py = ((half - p.dot(g.up)) / k).floor();
        let s = self.size as f32;
        (px >= 0.0 && py >= 0.0 && px < s && py < s).then(|| UVec2::new(px as u32, py as u32))
    }

    /// sRGB pixels (`size² × 3` bytes, row-major from the top-left): the CRT
    /// composite's clean image with `crt`'s tone gains (see the
    /// [module docs](self#raster)).
    pub fn raster_rgb(&self, crt: &CrtTuning) -> Vec<u8> {
        let value = |q: u8| self.saturation * (f32::from(q) / 255.0).powf(self.gamma);
        let lut = |gain: f32| -> Vec<f32> { (0..=255u8).map(|q| tone(value(q), gain)).collect() };
        let (tone_g, tone_a) = (lut(crt.green_gain), lut(crt.amber_gain));
        // The shipped screen colours, never the player's retint: the
        // observation does not depend on presentation settings.
        let shipped = Palette::default();
        let green = shipped.screen.color().to_linear();
        let amber = shipped.caution.color().to_linear();
        let contact = shipped.contact.color().to_linear();
        let tone_c = lut(crt.contact_gain);
        // The unlit glass under the phosphor, as the composite draws it
        // inside the PPI (Q270).
        let face = shipped.screen_face.color().to_linear();
        let mut out = Vec::with_capacity(self.green.len() * 3);
        for (i, (&g, &a)) in self.green.iter().zip(&self.amber).enumerate() {
            let p = self.passive.get(i).map_or(0.0, |&p| f32::from(p) / 255.0);
            // A pixel whose brightest green is a creature's outline shows
            // in the contact colour only (the composite keeps the two
            // apart per cell).
            let c = self.contact.get(i).copied().unwrap_or(0);
            let wall = if c >= g { 0 } else { g };
            let (g, a, c) = (
                tone_g[usize::from(wall)].max(p),
                tone_a[usize::from(a)],
                tone_c[usize::from(c)],
            );
            let lin = LinearRgba::rgb(
                (g * green.red + a * amber.red + c * contact.red + face.red).min(1.0),
                (g * green.green + a * amber.green + c * contact.green + face.green).min(1.0),
                (g * green.blue + a * amber.blue + c * contact.blue + face.blue).min(1.0),
            );
            out.extend_from_slice(&Srgba::from(lin).to_u8_array_no_alpha());
        }
        out
    }

    /// The raster as PNG bytes (8-bit RGB).
    pub fn to_png(&self, crt: &CrtTuning) -> Result<Vec<u8>, image::ImageError> {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(
            &self.raster_rgb(crt),
            self.size,
            self.size,
            image::ExtendedColorType::Rgb8,
        )?;
        Ok(png)
    }

    /// The wire form for a fair [`Observation`](pinger_agent_protocol::Observation),
    /// with the PNG raster when `png` gives the CRT tone to draw it with.
    pub fn to_frame(&self, png: Option<&CrtTuning>) -> Result<ScopeFrame, image::ImageError> {
        Ok(ScopeFrame {
            size: self.size,
            orientation: self.orientation,
            up_deg: self.up_deg(),
            metres_per_px: self.metres_per_px(),
            saturation: self.saturation,
            gamma: self.gamma,
            green: self.green.clone(),
            amber: self.amber.clone(),
            contact: self.contact.clone(),
            png: png.map(|crt| self.to_png(crt)).transpose()?,
        })
    }
}

/// When [`capture_scope`] builds a [`ScopeObservation`].
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScopeCapture {
    /// Never (the default: observations cost a pass over the disc).
    #[default]
    Off,
    /// In the next fixed tick, then back to [`ScopeCapture::Off`].
    Once,
    /// Every fixed tick.
    EveryTick,
}

/// The last [`ScopeObservation`] built by [`capture_scope`] (`None` before
/// any, or when the backend has no phosphor field).
#[derive(Resource, Debug, Clone, Default, PartialEq, Deref)]
pub struct LatestScope(pub Option<ScopeObservation>);

/// The scope's range switch (Q256): the long range (`view_cells`) or the
/// close view (`close_view_cells`, [`CrtTuning::for_range`]).
///
/// A cockpit switch: `PilotAction::ScopeRange` flips it, every dive starts
/// on the range `crt.ron` `start_close` names (the shipped file: the close
/// view, Q288), and it is hashed (what the pilot sees and what
/// the `scope` observation covers follow from it). It changes nothing in
/// the water.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScopeRange {
    /// The close view is on.
    pub close: bool,
}

impl ScopeRange {
    /// The scope's tunables on this range.
    pub fn of(self, crt: &CrtTuning) -> CrtTuning {
        crt.for_range(self.close)
    }
}

/// `FixedUpdate` ([`PerceptionSystems::Range`](super::PerceptionSystems::Range)):
/// each `ScopeRange` action of this tick flips the switch.
pub(super) fn switch_range(cmds: Res<CurrentCommands>, mut range: ResMut<ScopeRange>) {
    let flips = cmds
        .pilot
        .actions
        .iter()
        .filter(|a| matches!(a, PilotAction::ScopeRange))
        .count();
    if flips % 2 == 1 {
        range.close = !range.close;
    }
}

/// `OnEnter(Dive)`: the starting range (`start_close`, Q288).
pub(super) fn reset_range(crt: Res<Tuned<CrtTuning>>, mut range: ResMut<ScopeRange>) {
    *range = ScopeRange {
        close: crt.start_close,
    };
}

/// `FixedLast`: the switch, when it is off the dive's starting range (so
/// runs that never touch it keep their checksums).
pub(super) fn hash_range(
    crt: Res<Tuned<CrtTuning>>,
    range: Res<ScopeRange>,
    mut hash: ResMut<StateHash>,
) {
    if range.close != crt.start_close {
        hash.add("scope_range", |h| {
            h.write_u64(1);
        });
    }
}

/// Run condition: [`ScopeCapture`] is not off.
pub(super) fn capture_requested(capture: Res<ScopeCapture>) -> bool {
    *capture != ScopeCapture::Off
}

/// `FixedUpdate` ([`PerceptionSystems::Scope`](super::PerceptionSystems::Scope)):
/// build this tick's [`ScopeObservation`] into [`LatestScope`].
pub(super) fn capture_scope(
    tuning: Res<Tuned<ScopeTuning>>,
    crt: Res<Tuned<CrtTuning>>,
    range: Res<ScopeRange>,
    field: Res<PhosphorField>,
    focus: Query<&WaveFocus>,
    sweep: Option<Res<AmbientSweep>>,
    passive: Res<Tuned<PassiveTuning>>,
    smear: Option<Res<SweepSmear>>,
    bearing: Res<Tuned<BearingRingTuning>>,
    mut capture: ResMut<ScopeCapture>,
    mut latest: ResMut<LatestScope>,
) {
    if *capture == ScopeCapture::Once {
        *capture = ScopeCapture::Off;
    }
    // On the CPU backend the field is this tick's (`PhosphorField::tick`).
    let focus = focus.single().ok();
    let crt = range.of(&crt);
    latest.0 =
        ScopeObservation::from_field(&field, focus, crt.view_cells, &tuning).map(|obs| {
            match (sweep.as_deref(), focus) {
                (Some(sweep), Some(f)) => {
                    let obs = obs.with_sweep(sweep, f.pos, &passive, crt.green_gain);
                    match smear.as_deref() {
                        Some(smear) => obs.with_smear(smear, f.pos, &bearing, crt.green_gain),
                        None => obs,
                    }
                }
                _ => obs,
            }
        });
}

#[cfg(test)]
mod tests;
