//! Generator configuration (P4-01): [`GenConfig`], loaded from
//! `assets/tuning/procgen.ron`.
//!
//! Every number the generator uses lives here, in metres (depth positive
//! down). A field left out of the RON file takes the default of its struct.
//! The defaults are the vertical slice (GDD section 12): one 200 m band,
//! 6–8 chambers, loops, chimneys and one thermocline (open questions Q73–Q77).
//!
//! Each stage reads its own section: `carve` (P4-03, open questions Q78–Q80)
//! and `thermal` (P4-05, Q81–Q82). Later phase-4 stages add theirs
//! (materials in P4-04, readability thresholds in P4-07).

use std::path::Path;

use pinger_core::units::{CELL_SIZE_M, SLICE_SPACING_M};
use serde::{Deserialize, Serialize};

use crate::GenError;

/// An inclusive range `[min, max]` the generator draws from.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Span<T> {
    /// Smallest value.
    pub min: T,
    /// Largest value.
    pub max: T,
}

impl<T> Span<T> {
    /// The range `[min, max]`.
    pub const fn new(min: T, max: T) -> Self {
        Self { min, max }
    }
}

impl Span<f32> {
    /// Whether `v` lies in the range (ends included).
    pub fn contains(&self, v: f32) -> bool {
        (self.min..=self.max).contains(&v)
    }

    /// The middle of the range.
    pub fn mid(&self) -> f32 {
        0.5 * (self.min + self.max)
    }

    fn check(&self, what: &str) -> Result<(), String> {
        if self.min.is_finite() && self.max.is_finite() && self.min <= self.max {
            Ok(())
        } else {
            Err(format!("{what}: need finite min <= max, got {self:?}"))
        }
    }

    fn check_positive(&self, what: &str) -> Result<(), String> {
        self.check(what)?;
        if self.min > 0.0 {
            Ok(())
        } else {
            Err(format!("{what}: must be positive, got {self:?}"))
        }
    }
}

impl Span<u32> {
    fn check(&self, what: &str) -> Result<(), String> {
        if self.min <= self.max {
            Ok(())
        } else {
            Err(format!("{what}: need min <= max, got {self:?}"))
        }
    }
}

/// Everything the generator reads. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GenConfig {
    /// The box the sector fills.
    pub band: BandConfig,
    /// Chamber count, sizes and spacing (P4-02).
    pub chambers: ChamberConfig,
    /// Tunnels, chimneys and loops (P4-02).
    pub passages: PassageConfig,
    /// The thermoclines the sector must have, shallowest first. The graph
    /// (P4-02) guarantees a chimney through each; P4-05 picks the exact depth
    /// inside each slot.
    pub thermoclines: Vec<ThermoclineSlot>,
    /// Turning the graph into rock and water (P4-03).
    pub carve: CarveConfig,
    /// Thermocline depths, SOFAR channels and the Listener constraint (P4-05).
    pub thermal: ThermalConfig,
}

impl Default for GenConfig {
    fn default() -> Self {
        Self {
            band: BandConfig::default(),
            chambers: ChamberConfig::default(),
            passages: PassageConfig::default(),
            thermoclines: vec![ThermoclineSlot::default()],
            carve: CarveConfig::default(),
            thermal: ThermalConfig::default(),
        }
    }
}

/// The sector box: horizontal footprint and vertical band.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandConfig {
    /// Depth of slice 0, metres.
    pub top_m: f32,
    /// Number of slices, [`SLICE_SPACING_M`] apart.
    pub slice_count: u32,
    /// Width (x, east) in cells.
    pub width_cells: u32,
    /// Height (y, north) in cells.
    pub height_cells: u32,
    /// Rock kept between any chamber and the sector's sides, metres.
    pub side_margin_m: f32,
    /// Rock kept between any chamber and the band's top or bottom slice, metres.
    pub roof_margin_m: f32,
}

impl Default for BandConfig {
    fn default() -> Self {
        // Q73: the test sector's band (3000–3195 m, 40 slices) on a wider
        // 640 m footprint, so 6–8 chambers and their loops fit.
        Self {
            top_m: 3000.0,
            slice_count: 40,
            width_cells: 640,
            height_cells: 640,
            side_margin_m: 24.0,
            roof_margin_m: 6.0,
        }
    }
}

impl BandConfig {
    /// Depth of the deepest slice, metres.
    pub fn bottom_m(&self) -> f32 {
        self.top_m + self.slice_count.saturating_sub(1) as f32 * SLICE_SPACING_M
    }

    /// Width, metres.
    pub fn width_m(&self) -> f32 {
        self.width_cells as f32 * CELL_SIZE_M
    }

    /// Height, metres.
    pub fn height_m(&self) -> f32 {
        self.height_cells as f32 * CELL_SIZE_M
    }
}

/// Chambers: the rooms of the macro graph (P4-02).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChamberConfig {
    /// How many chambers a sector has.
    pub count: Span<u32>,
    /// Horizontal radius, metres.
    pub radius_m: Span<f32>,
    /// Half the open height, metres (a chamber spans centre ± this).
    pub half_height_m: Span<f32>,
    /// Rock between two chambers side by side, metres.
    pub min_rock_horizontal_m: f32,
    /// Rock between two chambers one above the other, metres.
    pub min_rock_vertical_m: f32,
    /// Depth of the entry chamber's centre below the band top, metres.
    pub entry_centre_below_top_m: Span<f32>,
    /// Darts thrown (Poisson-disc rejection sampling) before giving up on
    /// reaching the drawn count. Fewer than `count.min` chambers is an error.
    pub placement_attempts: u32,
}

impl Default for ChamberConfig {
    fn default() -> Self {
        // Sizes match the test sector's chambers (r 45–55, 32–50 m tall).
        Self {
            count: Span::new(6, 8),
            radius_m: Span::new(30.0, 55.0),
            half_height_m: Span::new(14.0, 24.0),
            min_rock_horizontal_m: 30.0,
            min_rock_vertical_m: 15.0,
            entry_centre_below_top_m: Span::new(24.0, 40.0),
            placement_attempts: 4000,
        }
    }
}

/// Passages: the edges of the macro graph (P4-02).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PassageConfig {
    /// Radius of a tunnel (a mostly horizontal capsule), metres.
    pub tunnel_radius_m: Span<f32>,
    /// Radius of a chimney (a mostly vertical shaft), metres.
    pub chimney_radius_m: Span<f32>,
    /// Smallest open width any passage may have (twice its radius), metres.
    /// GDD section 9: 15 m along main shafts.
    pub min_clearance_m: f32,
    /// Rock kept between a chimney shaft and the rim of the chambers it joins, metres.
    pub chimney_wall_m: f32,
    /// Rock between the upper chamber's floor and the lower chamber's ceiling
    /// of a thermocline chimney: the length of bare shaft, metres.
    pub chimney_rock_m: Span<f32>,
    /// How far the middle of a thermocline chimney's rock may sit from the
    /// middle of its thermocline slot, metres.
    pub chimney_jitter_m: f32,
    /// Most horizontal offset between the two chambers of a thermocline chimney, metres.
    pub chimney_max_offset_m: f32,
    /// Extra passages added after the graph has no bridges: more loops.
    pub extra_loops: Span<u32>,
    /// Extra loops pick uniformly among this many cheapest candidates.
    pub extra_loop_choices: u32,
    /// Extra loops never raise a chamber's passage count above this.
    pub max_degree: u32,
    /// Passages longer than this are only used when nothing shorter closes a loop, metres.
    pub max_length_m: f32,
    /// Added to a candidate's cost per chamber its centreline would cut through
    /// or when it is longer than `max_length_m`, metres.
    pub avoid_penalty_m: f32,
}

impl Default for PassageConfig {
    fn default() -> Self {
        // Q74: capsules 16–21 m across (test sector: 18–20 m).
        Self {
            tunnel_radius_m: Span::new(8.0, 10.5),
            chimney_radius_m: Span::new(9.0, 11.0),
            min_clearance_m: 15.0,
            chimney_wall_m: 6.0,
            chimney_rock_m: Span::new(15.0, 35.0),
            chimney_jitter_m: 6.0,
            chimney_max_offset_m: 40.0,
            extra_loops: Span::new(0, 1),
            extra_loop_choices: 3,
            max_degree: 4,
            max_length_m: 300.0,
            avoid_penalty_m: 1000.0,
        }
    }
}

/// Where a thermocline may go (Q75). The graph puts a chimney across the whole
/// slot and keeps every chamber's middle third out of it; P4-05 picks the depth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThermoclineSlot {
    /// Depths the boundary may take, metres.
    pub depth_m: Span<f32>,
    /// Fraction of acoustic energy lost crossing it (GDD 0.95–0.98).
    pub energy_loss: Span<f32>,
}

impl Default for ThermoclineSlot {
    fn default() -> Self {
        Self {
            depth_m: Span::new(3095.0, 3110.0),
            energy_loss: Span::new(0.95, 0.98),
        }
    }
}

/// One octave of the gradient noise added to the carved signed distance.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseOctave {
    /// Horizontal feature size, metres (vertical: times
    /// [`CarveConfig::noise_vertical_stretch`]).
    pub wavelength_m: f32,
    /// Largest amount it moves a wall, metres (positive noise adds rock).
    pub amplitude_m: f32,
}

impl Default for NoiseOctave {
    fn default() -> Self {
        Self {
            wavelength_m: 32.0,
            amplitude_m: 0.0,
        }
    }
}

/// Carving (P4-03): how the macro graph becomes rock and water (Q78–Q80).
///
/// The water is a smooth union of the chamber ellipsoids and the passages
/// (tapered capsules along a wandering centreline), plus gradient noise.
/// Every passage and chamber also has a protected **core** that noise and
/// smoothing never close.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CarveConfig {
    /// Noise octaves, summed (fractal noise).
    pub noise: Vec<NoiseOctave>,
    /// Vertical wavelengths are this many times the horizontal ones (flatter,
    /// strata-like features that 5 m slices can resolve).
    pub noise_vertical_stretch: f32,
    /// Domain warp: the shapes (not their protected cores) are sampled at a
    /// point moved sideways by up to this much, metres, so outlines meander.
    pub warp_m: f32,
    /// Feature size of the warp, metres.
    pub warp_wavelength_m: f32,
    /// Smooth-union radius where passages meet chambers and each other, metres.
    pub blend_m: f32,
    /// Each end of a passage flares up to this fraction wider than its radius.
    pub mouth_flare: f32,
    /// Passage centrelines are split into segments about this long, metres;
    /// the joints between them wander.
    pub wander_segment_m: f32,
    /// Largest sideways wander of a tunnel joint, metres.
    pub wander_m: f32,
    /// Largest vertical wander of a tunnel joint, metres.
    pub wander_vertical_m: f32,
    /// Largest sideways wander of a chimney joint, metres.
    pub chimney_wander_m: f32,
    /// Extra lobes per chamber: smaller ellipsoids inside its depth range,
    /// off-centre, so footprints are irregular and walls have alcoves.
    pub lobes: Span<u32>,
    /// A lobe's horizontal radius, as a fraction of its chamber's.
    pub lobe_radius: Span<f32>,
    /// A lobe's half height, as a fraction of its chamber's.
    pub lobe_half_height: Span<f32>,
    /// A lobe reaches at most this many chamber radii from the centre.
    pub lobe_reach: f32,
    /// Inner joints of a passage are up to this fraction wider than its radius.
    pub bulge: f32,
    /// Overhangs: a chamber's centre shifts sideways by up to this much
    /// between its middle and its ceiling or floor (shear), metres.
    pub lean_m: f32,
    /// Overhangs: and by up to this much more at both ceiling and floor
    /// (bend), metres.
    pub bend_m: f32,
    /// The protected core of a passage has radius
    /// `passages.min_clearance_m / 2 + core_margin_m`, metres.
    pub core_margin_m: f32,
    /// The protected core of a chamber: its ellipsoid scaled by this.
    pub chamber_core: f32,
    /// Smallest open width across a passage the clearance check accepts
    /// (perpendicular to it, horizontally), metres. The vertical minimum is
    /// `passages.min_clearance_m`.
    pub min_horizontal_clearance_m: f32,
    /// Cellular-automata smoothing passes per slice.
    pub ca_passes: u32,
    /// A water cell turns to rock with at least this many rock neighbours (of 8).
    pub ca_fill_at: u32,
    /// A rock cell turns to water with at most this many rock neighbours (of 8).
    pub ca_clear_at: u32,
    /// Cells this close to a protected core (metres outside it) never turn to rock.
    pub ca_protect_m: f32,
    /// Fill water the entry cannot reach (sealed pockets) with rock.
    pub seal_pockets: bool,
}

impl Default for CarveConfig {
    fn default() -> Self {
        // Q79: a 40 m swell, 14 m lumps and 5 m roughness; 2 CA passes.
        Self {
            noise: vec![
                NoiseOctave {
                    wavelength_m: 64.0,
                    amplitude_m: 12.0,
                },
                NoiseOctave {
                    wavelength_m: 20.0,
                    amplitude_m: 4.5,
                },
                NoiseOctave {
                    wavelength_m: 6.0,
                    amplitude_m: 1.2,
                },
            ],
            noise_vertical_stretch: 1.5,
            warp_m: 14.0,
            warp_wavelength_m: 100.0,
            blend_m: 10.0,
            mouth_flare: 0.4,
            lobes: Span::new(1, 3),
            lobe_radius: Span::new(0.35, 0.6),
            lobe_half_height: Span::new(0.4, 0.8),
            lobe_reach: 1.25,
            bulge: 0.8,
            wander_segment_m: 30.0,
            wander_m: 10.0,
            wander_vertical_m: 3.0,
            chimney_wander_m: 3.0,
            lean_m: 10.0,
            bend_m: 8.0,
            core_margin_m: 1.0,
            chamber_core: 0.5,
            min_horizontal_clearance_m: 8.0,
            ca_passes: 2,
            ca_fill_at: 5,
            ca_clear_at: 3,
            ca_protect_m: 2.0,
            seal_pockets: true,
        }
    }
}

impl CarveConfig {
    /// Largest amount the noise can move a wall, metres (gradient noise stays
    /// within ±1 per octave; 10 % headroom).
    pub fn noise_bound_m(&self) -> f32 {
        1.1 * self.noise.iter().map(|o| o.amplitude_m).sum::<f32>()
    }

    fn check(&self) -> Result<(), String> {
        if self.noise.len() > 8 {
            return Err("carve.noise: at most 8 octaves".into());
        }
        for (i, o) in self.noise.iter().enumerate() {
            if !(o.wavelength_m.is_finite() && o.wavelength_m > 0.0) {
                return Err(format!("carve.noise[{i}].wavelength_m must be > 0"));
            }
            if !(o.amplitude_m.is_finite() && o.amplitude_m >= 0.0) {
                return Err(format!("carve.noise[{i}].amplitude_m must be >= 0"));
            }
        }
        for (what, v) in [
            ("carve.blend_m", self.blend_m),
            ("carve.mouth_flare", self.mouth_flare),
            ("carve.bulge", self.bulge),
            ("carve.warp_m", self.warp_m),
            ("carve.wander_m", self.wander_m),
            ("carve.wander_vertical_m", self.wander_vertical_m),
            ("carve.chimney_wander_m", self.chimney_wander_m),
            ("carve.lean_m", self.lean_m),
            ("carve.bend_m", self.bend_m),
            ("carve.core_margin_m", self.core_margin_m),
            ("carve.ca_protect_m", self.ca_protect_m),
            (
                "carve.min_horizontal_clearance_m",
                self.min_horizontal_clearance_m,
            ),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{what} must be finite and >= 0, got {v}"));
            }
        }
        for (what, v) in [
            ("carve.noise_vertical_stretch", self.noise_vertical_stretch),
            ("carve.wander_segment_m", self.wander_segment_m),
            ("carve.warp_wavelength_m", self.warp_wavelength_m),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{what} must be > 0, got {v}"));
            }
        }
        self.lobes.check("carve.lobes")?;
        if self.lobes.max > 8 {
            return Err("carve.lobes: at most 8".into());
        }
        for (what, s) in [
            ("carve.lobe_radius", self.lobe_radius),
            ("carve.lobe_half_height", self.lobe_half_height),
        ] {
            s.check_positive(what)?;
            if s.max > 1.0 {
                return Err(format!("{what} must lie in (0, 1]"));
            }
        }
        if !(self.lobe_reach.is_finite() && self.lobe_reach >= self.lobe_radius.max) {
            return Err("carve.lobe_reach must be >= lobe_radius.max".into());
        }
        if !(self.chamber_core > 0.0 && self.chamber_core <= 1.0) {
            return Err("carve.chamber_core must lie in (0, 1]".into());
        }
        if self.ca_passes > 8 || self.ca_fill_at > 8 || self.ca_clear_at > 8 {
            return Err("carve: ca_passes and the CA thresholds must be <= 8".into());
        }
        if self.ca_clear_at >= self.ca_fill_at {
            return Err("carve.ca_clear_at must be < ca_fill_at".into());
        }
        Ok(())
    }
}

/// Thermoclines and SOFAR channels (P4-05, Q81–Q82).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThermalConfig {
    /// Candidate depths drawn per slot; the one giving the most chambers that
    /// pass the Listener constraint wins (ties: the first drawn).
    pub depth_candidates: u32,
    /// Review B8: a Listener patrol chamber needs a thermocline at most this
    /// far below its floor, metres (or a chimney through one).
    pub listener_reach_m: f32,
    /// SOFAR channels (GDD 6). Off for the vertical slice.
    pub sofar: SofarConfig,
}

impl Default for ThermalConfig {
    fn default() -> Self {
        Self {
            depth_candidates: 8,
            listener_reach_m: 40.0,
            sofar: SofarConfig::default(),
        }
    }
}

/// SOFAR channels: thin bands trapped between two thermoclines.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SofarConfig {
    /// Whether the generator makes SOFAR channels at all.
    pub enabled: bool,
    /// Two neighbouring thermoclines at most this far apart bound a channel, metres.
    pub max_thickness_m: f32,
}

impl Default for SofarConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_thickness_m: 40.0,
        }
    }
}

impl ThermalConfig {
    fn check(&self) -> Result<(), String> {
        if self.depth_candidates == 0 {
            return Err("thermal.depth_candidates must be >= 1".into());
        }
        for (what, v) in [
            ("thermal.listener_reach_m", self.listener_reach_m),
            ("thermal.sofar.max_thickness_m", self.sofar.max_thickness_m),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{what} must be finite and >= 0, got {v}"));
            }
        }
        Ok(())
    }
}

impl GenConfig {
    /// Parse a config from RON text and [`validate`](Self::validate) it.
    pub fn from_ron(text: &str) -> Result<Self, GenError> {
        let cfg: Self = ron::from_str(text).map_err(|e| GenError::Config(e.to_string()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Read and parse a RON file (normally `assets/tuning/procgen.ron`).
    pub fn load(path: &Path) -> Result<Self, GenError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| GenError::Config(format!("{}: {e}", path.display())))?;
        Self::from_ron(&text)
    }

    /// Reject values the generator cannot work with.
    pub fn validate(&self) -> Result<(), GenError> {
        self.check().map_err(GenError::Config)
    }

    fn check(&self) -> Result<(), String> {
        let b = &self.band;
        let c = &self.chambers;
        let p = &self.passages;
        if !b.top_m.is_finite() || b.top_m < 0.0 {
            return Err(format!("band.top_m must be a depth >= 0, got {}", b.top_m));
        }
        if b.slice_count < 2 || b.width_cells == 0 || b.height_cells == 0 {
            return Err("band needs >= 2 slices and a non-empty footprint".into());
        }
        if [b.width_cells, b.height_cells, b.slice_count]
            .iter()
            .any(|&d| d > i32::MAX as u32)
        {
            return Err("band dimensions must fit in i32".into());
        }
        c.radius_m.check_positive("chambers.radius_m")?;
        c.half_height_m.check_positive("chambers.half_height_m")?;
        c.entry_centre_below_top_m
            .check("chambers.entry_centre_below_top_m")?;
        c.count.check("chambers.count")?;
        let needed = 1 + 2 * self.thermoclines.len() as u32;
        if c.count.min < needed.max(3) {
            return Err(format!(
                "chambers.count.min must be >= {} (3 for a loop; the entry plus two per thermocline)",
                needed.max(3)
            ));
        }
        for (what, v) in [
            ("chambers.min_rock_horizontal_m", c.min_rock_horizontal_m),
            ("chambers.min_rock_vertical_m", c.min_rock_vertical_m),
            ("band.side_margin_m", b.side_margin_m),
            ("band.roof_margin_m", b.roof_margin_m),
            ("passages.chimney_wall_m", p.chimney_wall_m),
            ("passages.chimney_jitter_m", p.chimney_jitter_m),
            ("passages.chimney_max_offset_m", p.chimney_max_offset_m),
            ("passages.avoid_penalty_m", p.avoid_penalty_m),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{what} must be finite and >= 0, got {v}"));
            }
        }
        if !(p.max_length_m.is_finite() && p.max_length_m > 0.0) {
            return Err(format!(
                "passages.max_length_m must be > 0, got {}",
                p.max_length_m
            ));
        }
        p.tunnel_radius_m
            .check_positive("passages.tunnel_radius_m")?;
        p.chimney_radius_m
            .check_positive("passages.chimney_radius_m")?;
        p.chimney_rock_m.check_positive("passages.chimney_rock_m")?;
        p.extra_loops.check("passages.extra_loops")?;
        for (what, r) in [
            ("tunnel", p.tunnel_radius_m.min),
            ("chimney", p.chimney_radius_m.min),
        ] {
            if 2.0 * r < p.min_clearance_m {
                return Err(format!(
                    "passages.{what}_radius_m.min {r} gives less than min_clearance_m {}",
                    p.min_clearance_m
                ));
            }
        }
        // A chimney shaft must fit inside the footprint of the smallest chamber.
        if p.chimney_radius_m.max + p.chimney_wall_m >= c.radius_m.min {
            return Err(
                "chimney_radius_m.max + chimney_wall_m must be < chambers.radius_m.min".into(),
            );
        }
        if 2.0 * (c.radius_m.max + b.side_margin_m) >= b.width_m().min(b.height_m()) {
            return Err("the footprint is too small for the largest chamber".into());
        }
        let z_lo = b.top_m + b.roof_margin_m;
        let z_hi = b.bottom_m() - b.roof_margin_m;
        if z_hi - z_lo <= 2.0 * c.half_height_m.max {
            return Err("the band is too shallow for the tallest chamber".into());
        }
        let mut previous = f32::NEG_INFINITY;
        for (i, t) in self.thermoclines.iter().enumerate() {
            t.depth_m.check(&format!("thermoclines[{i}].depth_m"))?;
            t.energy_loss
                .check(&format!("thermoclines[{i}].energy_loss"))?;
            if t.energy_loss.min < 0.0 || t.energy_loss.max > 1.0 {
                return Err(format!("thermoclines[{i}].energy_loss must lie in [0, 1]"));
            }
            if t.depth_m.min <= z_lo || t.depth_m.max >= z_hi {
                return Err(format!(
                    "thermoclines[{i}].depth_m must lie inside the band"
                ));
            }
            if t.depth_m.min <= previous {
                return Err("thermocline slots must be sorted and must not overlap".into());
            }
            previous = t.depth_m.max;
        }
        self.carve.check()?;
        self.thermal.check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_valid() {
        GenConfig::default().validate().expect("default config");
    }

    #[test]
    fn shipped_procgen_ron_matches_default() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning/procgen.ron");
        assert_eq!(
            GenConfig::load(&path).expect("shipped procgen.ron"),
            GenConfig::default()
        );
    }

    #[test]
    fn missing_fields_take_defaults() {
        let cfg = GenConfig::from_ron("(chambers: (count: (min: 7, max: 7)))").expect("parse");
        assert_eq!(cfg.chambers.count, Span::new(7, 7));
        assert_eq!(cfg.chambers.radius_m, ChamberConfig::default().radius_m);
        assert_eq!(cfg.band, BandConfig::default());
    }

    #[test]
    fn rejects_narrow_passages() {
        let mut cfg = GenConfig::default();
        cfg.passages.tunnel_radius_m.min = 6.0;
        assert!(matches!(cfg.validate(), Err(GenError::Config(_))));
    }

    #[test]
    fn rejects_too_few_chambers_for_the_thermoclines() {
        let mut cfg = GenConfig::default();
        cfg.thermoclines.push(ThermoclineSlot {
            depth_m: Span::new(3140.0, 3150.0),
            ..ThermoclineSlot::default()
        });
        cfg.chambers.count = Span::new(4, 8);
        assert!(cfg.validate().is_err());
        cfg.chambers.count = Span::new(5, 8);
        cfg.validate().expect("entry + two pairs");
    }

    #[test]
    fn rejects_slots_outside_the_band() {
        let mut cfg = GenConfig::default();
        cfg.thermoclines[0].depth_m = Span::new(3300.0, 3310.0);
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn rejects_bad_ron() {
        assert!(matches!(
            GenConfig::from_ron("(band: 3)"),
            Err(GenError::Config(_))
        ));
    }
}
