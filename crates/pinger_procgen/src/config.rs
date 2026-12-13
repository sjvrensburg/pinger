//! Generator configuration (P4-01): [`GenConfig`], loaded from
//! `assets/tuning/procgen.ron`.
//!
//! Every number the generator uses lives here, in metres (depth positive
//! down). A field left out of the RON file takes the default of its struct.
//! The defaults are the vertical slice (GDD section 12): one 200 m band,
//! 6–8 chambers, loops, chimneys and one thermocline (open questions Q73–Q77).
//!
//! Later phase-4 stages add their own sections (carving noise in P4-03,
//! materials in P4-04, readability thresholds in P4-07).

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
}

impl Default for GenConfig {
    fn default() -> Self {
        Self {
            band: BandConfig::default(),
            chambers: ChamberConfig::default(),
            passages: PassageConfig::default(),
            thermoclines: vec![ThermoclineSlot::default()],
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
        Ok(())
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
