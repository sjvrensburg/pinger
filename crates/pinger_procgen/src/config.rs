//! Generator configuration (P4-01): [`GenConfig`], loaded from
//! `assets/tuning/procgen.ron`.
//!
//! Every number the generator uses lives here, in metres (depth positive
//! down). A field left out of the RON file takes the default of its struct.
//! The defaults are the vertical slice (GDD section 12): one 200 m band,
//! 6–8 chambers, loops, chimneys and one thermocline (open questions Q73–Q77).
//!
//! Each stage reads its own section: `carve` (P4-03, open questions Q78–Q80),
//! `thermal` (P4-05, Q81–Q82), `materials` (P4-04) and `placement` (P4-06,
//! Q83–Q87) and `readability` (P4-07, Q97–Q99).

use std::path::Path;

use pinger_core::Seed;
use pinger_core::units::{CELL_SIZE_M, SLICE_SPACING_M};
use serde::{Deserialize, Serialize};

use crate::GenError;
use crate::graph::Draw;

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
    /// Blind side passages: the wrong turns (Q315).
    pub spurs: SpurConfig,
    /// Cracks the sub fits into and the Listener does not (Q353).
    pub clefts: CleftConfig,
    /// Thermocline depths, SOFAR channels and the Listener constraint (P4-05).
    pub thermal: ThermalConfig,
    /// Silt, vents and wreckage on the carved walls (P4-04).
    pub materials: MaterialConfig,
    /// Spawn, recorders, extraction, creatures and the nav graph (P4-06).
    pub placement: PlacementConfig,
    /// The headless readability check and its rejection thresholds (P4-07).
    pub readability: ReadabilityConfig,
    /// The threat dial (Q245): placements steered by the map score.
    #[serde(default)]
    pub threat: crate::threat::ThreatConfig,
    /// The kinds of cave a sector can be (Q315); see
    /// [`GenConfig::for_sector`]. Empty: every sector uses the sections above
    /// as they stand.
    pub characters: Vec<CharacterConfig>,
}

impl Default for GenConfig {
    fn default() -> Self {
        Self {
            band: BandConfig::default(),
            chambers: ChamberConfig::default(),
            passages: PassageConfig::default(),
            thermoclines: vec![ThermoclineSlot::default()],
            carve: CarveConfig::default(),
            spurs: SpurConfig::default(),
            clefts: CleftConfig::default(),
            thermal: ThermalConfig::default(),
            materials: MaterialConfig::default(),
            placement: PlacementConfig::default(),
            readability: ReadabilityConfig::default(),
            threat: crate::threat::ThreatConfig::default(),
            characters: CharacterConfig::shipped(),
        }
    }
}

/// How often each kind of room is drawn (weights, not percentages; Q315).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomMix {
    /// Rounded caverns with alcoves.
    pub cavern: f32,
    /// Long, narrow, tall clefts.
    pub rift: f32,
    /// Wide caverns under a low roof.
    pub low: f32,
    /// Big rooms with rock pillars standing in them.
    pub hall: f32,
}

impl Default for RoomMix {
    fn default() -> Self {
        Self {
            cavern: 2.0,
            rift: 1.0,
            low: 1.0,
            hall: 1.0,
        }
    }
}

/// How often each width of tunnel is drawn (weights; Q315).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WidthMix {
    /// Squeezes: the sub fits, the Listener does not.
    pub squeeze: f32,
    /// Ordinary tunnels.
    pub tunnel: f32,
    /// Wide galleries.
    pub gallery: f32,
}

impl Default for WidthMix {
    fn default() -> Self {
        Self {
            squeeze: 1.0,
            tunnel: 3.0,
            gallery: 1.0,
        }
    }
}

fn check_weights(what: &str, weights: &[f32]) -> Result<(), String> {
    if weights.iter().any(|w| !w.is_finite() || *w < 0.0) || weights.iter().sum::<f32>() <= 0.0 {
        return Err(format!(
            "{what}: weights must be finite and >= 0, and not all 0, got {weights:?}"
        ));
    }
    Ok(())
}

/// One kind of cave (Q315): the settings that give a sector its character.
/// They replace the ones of the same name in the other sections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharacterConfig {
    /// Its name, for reports.
    pub name: String,
    /// [`ChamberConfig::count`].
    pub count: Span<u32>,
    /// [`ChamberConfig::radius_m`].
    pub radius_m: Span<f32>,
    /// [`ChamberConfig::rooms`].
    pub rooms: RoomMix,
    /// [`PassageConfig::widths`].
    pub widths: WidthMix,
    /// [`PassageConfig::extra_loops`].
    pub extra_loops: Span<u32>,
    /// [`SpurConfig::count`].
    pub spurs: Span<u32>,
    /// [`CarveConfig::wander_m`].
    pub wander_m: f32,
}

impl CharacterConfig {
    fn shipped() -> Vec<Self> {
        vec![
            // Many small rooms, tight crooked tunnels, most wrong turns.
            Self {
                name: "warren".into(),
                count: Span::new(7, 9),
                radius_m: Span::new(22.0, 38.0),
                rooms: RoomMix {
                    cavern: 3.0,
                    rift: 2.0,
                    low: 1.0,
                    hall: 0.0,
                },
                widths: WidthMix {
                    squeeze: 3.0,
                    tunnel: 5.0,
                    gallery: 0.0,
                },
                extra_loops: Span::new(1, 2),
                spurs: Span::new(5, 8),
                wander_m: 26.0,
            },
            // A few huge pillared rooms joined by wide galleries.
            Self {
                name: "halls".into(),
                count: Span::new(6, 7),
                radius_m: Span::new(42.0, 62.0),
                rooms: RoomMix {
                    cavern: 1.0,
                    rift: 0.0,
                    low: 1.0,
                    hall: 4.0,
                },
                widths: WidthMix {
                    squeeze: 0.5,
                    tunnel: 3.0,
                    gallery: 4.0,
                },
                extra_loops: Span::new(0, 1),
                spurs: Span::new(2, 4),
                wander_m: 18.0,
            },
            // Long clefts and the tunnels that join them.
            Self {
                name: "rifts".into(),
                count: Span::new(6, 8),
                radius_m: Span::new(34.0, 58.0),
                rooms: RoomMix {
                    cavern: 1.0,
                    rift: 5.0,
                    low: 0.5,
                    hall: 0.0,
                },
                widths: WidthMix {
                    squeeze: 2.0,
                    tunnel: 4.0,
                    gallery: 1.0,
                },
                extra_loops: Span::new(0, 2),
                spurs: Span::new(3, 6),
                wander_m: 22.0,
            },
            // Wide rooms under a low roof.
            Self {
                name: "shelves".into(),
                count: Span::new(6, 7),
                radius_m: Span::new(32.0, 60.0),
                rooms: RoomMix {
                    cavern: 2.0,
                    rift: 0.5,
                    low: 5.0,
                    hall: 0.5,
                },
                widths: WidthMix {
                    squeeze: 1.0,
                    tunnel: 3.0,
                    gallery: 2.0,
                },
                extra_loops: Span::new(0, 1),
                spurs: Span::new(3, 5),
                wander_m: 24.0,
            },
        ]
    }
}

impl GenConfig {
    /// This config as one kind of cave: `character`'s settings written over
    /// the sections, and no other character left to choose.
    pub fn with_character(&self, character: &CharacterConfig) -> Self {
        let mut cfg = self.clone();
        cfg.chambers.count = character.count;
        cfg.chambers.radius_m = character.radius_m;
        cfg.chambers.rooms = character.rooms;
        cfg.passages.widths = character.widths;
        cfg.passages.extra_loops = character.extra_loops;
        cfg.spurs.count = character.spurs;
        cfg.carve.wander_m = character.wander_m;
        cfg.characters = vec![character.clone()];
        cfg
    }

    /// The config sector `sector` of campaign `campaign` is made with: one of
    /// [`characters`](Self::characters). They come in an order
    /// shuffled per campaign, so neighbouring sectors differ. Callers that
    /// retry a rejected seed resolve this once, with the campaign's own seed,
    /// so a retry does not change the character; resolving it again changes
    /// nothing.
    pub fn for_sector(&self, campaign: Seed, sector: u32) -> Self {
        if self.characters.is_empty() {
            return self.clone();
        }
        let mut order: Vec<usize> = (0..self.characters.len()).collect();
        let mut draw = Draw::new(campaign.derive("characters"));
        for i in (1..order.len()).rev() {
            order.swap(i, draw.index(i + 1));
        }
        self.with_character(&self.characters[order[sector as usize % order.len()]])
    }

    /// The name of the character this config was resolved to.
    pub fn character_name(&self) -> &str {
        match self.characters.as_slice() {
            [one] => &one.name,
            _ => "plain",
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
    /// Half the open height of a cavern, metres (a chamber spans centre ± this).
    pub half_height_m: Span<f32>,
    /// How often each kind of room is drawn (Q315).
    pub rooms: RoomMix,
    /// Half the open height of a rift, metres.
    pub rift_half_height_m: Span<f32>,
    /// A rift's half width, as a fraction of its radius (its half length).
    pub rift_aspect: Span<f32>,
    /// Half the open height of a low room, metres.
    pub low_half_height_m: Span<f32>,
    /// Half the open height of a pillared hall, metres.
    pub hall_half_height_m: Span<f32>,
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
            radius_m: Span::new(26.0, 58.0),
            half_height_m: Span::new(12.0, 26.0),
            rooms: RoomMix::default(),
            rift_half_height_m: Span::new(20.0, 32.0),
            rift_aspect: Span::new(0.3, 0.45),
            low_half_height_m: Span::new(8.0, 11.0),
            hall_half_height_m: Span::new(18.0, 28.0),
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
    /// How often each width of tunnel is drawn (Q315).
    pub widths: WidthMix,
    /// Radius of a wide gallery, metres.
    pub gallery_radius_m: Span<f32>,
    /// Radius of a squeeze, metres. The Listener does not fit
    /// ([`SectorNav::listener_excluded`](crate::SectorNav::listener_excluded)).
    pub squeeze_radius_m: Span<f32>,
    /// Smallest open width of a squeeze, metres (`min_clearance_m` holds for
    /// every other passage).
    pub squeeze_clearance_m: f32,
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
            widths: WidthMix::default(),
            gallery_radius_m: Span::new(13.0, 18.0),
            squeeze_radius_m: Span::new(4.5, 5.25),
            squeeze_clearance_m: 7.5,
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

/// Spurs (Q315): blind side passages that leave a tunnel or a chamber and end
/// in rock, some in a small pocket. They are carved like passages but are not
/// in the macro graph: no contract leads into one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpurConfig {
    /// How many a sector should have (fewer when no room is left).
    pub count: Span<u32>,
    /// Length, metres.
    pub length_m: Span<f32>,
    /// Radius at the mouth, metres: like a tunnel's, so it does not look blind.
    pub mouth_radius_m: Span<f32>,
    /// Radius at the end, metres.
    pub end_radius_m: Span<f32>,
    /// Smallest open width, metres.
    pub min_clearance_m: f32,
    /// Share of the spurs that fork off a passage; the rest leave a chamber.
    pub from_passage: f32,
    /// Share of the spurs that end in a pocket.
    pub pocket: f32,
    /// Horizontal radius of a pocket, metres (it is 0.6 as high).
    pub pocket_radius_m: Span<f32>,
    /// Joints are this far apart, metres.
    pub segment_m: f32,
    /// Most a spur turns at a joint, as sideways metres per metre forward.
    pub turn: f32,
    /// Most a spur climbs or sinks, metres per metre.
    pub slope: f32,
    /// Rock kept between a spur and every other opening before the noise, metres.
    pub min_rock_m: f32,
    /// Places tried per spur.
    pub attempts: u32,
}

impl Default for SpurConfig {
    fn default() -> Self {
        Self {
            count: Span::new(3, 6),
            length_m: Span::new(55.0, 130.0),
            mouth_radius_m: Span::new(7.5, 9.5),
            end_radius_m: Span::new(5.0, 6.5),
            min_clearance_m: 9.0,
            from_passage: 0.65,
            pocket: 0.5,
            pocket_radius_m: Span::new(12.0, 20.0),
            segment_m: 24.0,
            turn: 0.6,
            slope: 0.2,
            min_rock_m: 16.0,
            attempts: 60,
        }
    }
}

impl SpurConfig {
    fn check(&self) -> Result<(), String> {
        self.count.check("spurs.count")?;
        if self.count.max > 32 {
            return Err("spurs.count: at most 32".into());
        }
        self.length_m.check_positive("spurs.length_m")?;
        self.mouth_radius_m.check_positive("spurs.mouth_radius_m")?;
        self.end_radius_m.check_positive("spurs.end_radius_m")?;
        self.pocket_radius_m
            .check_positive("spurs.pocket_radius_m")?;
        for (what, v) in [
            ("spurs.min_clearance_m", self.min_clearance_m),
            ("spurs.segment_m", self.segment_m),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{what} must be > 0, got {v}"));
            }
        }
        for (what, v) in [
            ("spurs.turn", self.turn),
            ("spurs.slope", self.slope),
            ("spurs.min_rock_m", self.min_rock_m),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{what} must be finite and >= 0, got {v}"));
            }
        }
        for (what, v) in [
            ("spurs.from_passage", self.from_passage),
            ("spurs.pocket", self.pocket),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{what} must lie in [0, 1], got {v}"));
            }
        }
        if 2.0 * self.end_radius_m.min.min(self.mouth_radius_m.min) < self.min_clearance_m {
            return Err("spurs: a radius gives less than min_clearance_m".into());
        }
        Ok(())
    }
}

/// Clefts (Q353): blind cracks cut into the finished walls, wide enough for the
/// sub and too narrow for the Listener, so that most of the way has one within
/// `reach_m`. See [`clefts`](crate::clefts).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CleftConfig {
    /// Most a sector has (0: none).
    pub max: u32,
    /// A point of the route further than this from every cleft and squeeze
    /// gets one, where the rock allows it, metres.
    pub reach_m: f32,
    /// Spacing of the points of the route looked at, metres.
    pub sample_m: f32,
    /// Half the width, metres. The Listener fits into nothing narrower than
    /// about 8.5 m.
    pub radius_m: Span<f32>,
    /// Half the height before the rounded roof and floor, metres.
    pub half_height_m: f32,
    /// From the mouth to the blind end, metres: deeper than the Listener's jaw
    /// reaches.
    pub depth_m: Span<f32>,
    /// From the mouth to the bend, metres.
    pub elbow_m: Span<f32>,
    /// How sharply it bends, degrees.
    pub bend_deg: Span<f32>,
    /// Solid rock all round one, metres.
    pub rock_m: f32,
    /// Directions tried per place.
    pub attempts: u32,
}

impl Default for CleftConfig {
    fn default() -> Self {
        Self {
            max: 48,
            reach_m: 40.0,
            sample_m: 10.0,
            radius_m: Span::new(3.5, 4.0),
            half_height_m: 5.0,
            depth_m: Span::new(26.0, 32.0),
            elbow_m: Span::new(10.0, 13.0),
            bend_deg: Span::new(35.0, 60.0),
            rock_m: 5.0,
            attempts: 24,
        }
    }
}

impl CleftConfig {
    fn check(&self) -> Result<(), String> {
        if self.max > 64 {
            return Err("clefts.max: at most 64".into());
        }
        self.radius_m.check_positive("clefts.radius_m")?;
        self.depth_m.check_positive("clefts.depth_m")?;
        self.elbow_m.check_positive("clefts.elbow_m")?;
        self.bend_deg.check_positive("clefts.bend_deg")?;
        for (what, v) in [
            ("clefts.reach_m", self.reach_m),
            ("clefts.sample_m", self.sample_m),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{what} must be > 0, got {v}"));
            }
        }
        for (what, v) in [
            ("clefts.half_height_m", self.half_height_m),
            ("clefts.rock_m", self.rock_m),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{what} must be finite and >= 0, got {v}"));
            }
        }
        if self.bend_deg.max > 90.0 {
            return Err("clefts.bend_deg: at most 90".into());
        }
        if self.elbow_m.max >= self.depth_m.min {
            return Err("clefts: the bend must come before the end".into());
        }
        Ok(())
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
    /// Rock pillars in a hall.
    pub pillars: Span<u32>,
    /// Radius of a pillar at the middle depth, metres.
    pub pillar_radius_m: Span<f32>,
    /// A pillar is up to this fraction wider at the roof and the floor.
    pub pillar_flare: f32,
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
                    amplitude_m: 16.0,
                },
                NoiseOctave {
                    wavelength_m: 24.0,
                    amplitude_m: 7.0,
                },
                NoiseOctave {
                    wavelength_m: 6.0,
                    amplitude_m: 1.2,
                },
            ],
            noise_vertical_stretch: 1.5,
            warp_m: 24.0,
            warp_wavelength_m: 100.0,
            blend_m: 10.0,
            mouth_flare: 0.4,
            lobes: Span::new(1, 5),
            lobe_radius: Span::new(0.35, 0.6),
            lobe_half_height: Span::new(0.4, 0.8),
            lobe_reach: 1.5,
            bulge: 0.7,
            wander_segment_m: 30.0,
            wander_m: 24.0,
            wander_vertical_m: 3.0,
            chimney_wander_m: 3.0,
            lean_m: 10.0,
            bend_m: 8.0,
            core_margin_m: 1.0,
            chamber_core: 0.35,
            pillars: Span::new(4, 8),
            pillar_radius_m: Span::new(5.0, 12.0),
            pillar_flare: 0.8,
            min_horizontal_clearance_m: 6.5,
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
        self.pillars.check("carve.pillars")?;
        self.pillar_radius_m
            .check_positive("carve.pillar_radius_m")?;
        if self.pillars.max > 16 {
            return Err("carve.pillars: at most 16".into());
        }
        if !(self.pillar_flare.is_finite() && self.pillar_flare >= 0.0) {
            return Err("carve.pillar_flare must be finite and >= 0".into());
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

/// The acoustic material pass (P4-04, open question Q83).
///
/// Only **surface cells** are painted: stored cells with some density whose
/// 6-neighbourhood holds a cell that is not fully solid (the wall ramp and the
/// first fully solid layer behind it). Their surface normal is the density
/// gradient (central differences; cells 1 m across, slices 5 m apart).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialConfig {
    /// Silt: floor cells (rock below) whose surface tilts at most this far
    /// from horizontal, degrees.
    pub silt_max_slope_deg: f32,
    /// Vents: only on walls, surfaces tilted at least this far from
    /// horizontal, degrees (must exceed `silt_max_slope_deg`).
    pub vent_min_slope_deg: f32,
    /// How many fault lines carry vents.
    pub fault_lines: Span<u32>,
    /// Wall cells within this horizontal distance of a fault line become
    /// vents, metres.
    pub fault_half_width_m: f32,
    /// Largest sideways wander of a fault line from its straight course, metres.
    pub fault_wander_m: f32,
    /// Feature size of that wander, metres.
    pub fault_wavelength_m: f32,
    /// A fault passes this close to its anchor chamber's centre, as a
    /// fraction of the chamber's radius (so it cuts that chamber's walls).
    pub fault_anchor_offset: f32,
    /// Extra rock around the spawn chamber's reach kept free of vents, metres.
    pub spawn_vent_margin_m: f32,
    /// Wreckage: debris pieces per recorder.
    pub wreck_pieces: Span<u32>,
    /// Pieces lie at most this far (horizontally) from their recorder, metres.
    pub wreck_spread_m: f32,
    /// Surface cells within this horizontal radius of a piece (and one slice
    /// spacing vertically) become metal, metres.
    pub wreck_piece_radius_m: Span<f32>,
    /// Accepted fraction of surface cells that are silt (outside: the seed is rejected).
    pub silt_fraction: Span<f32>,
    /// Accepted fraction of surface cells that are vents.
    pub vent_fraction: Span<f32>,
    /// Accepted fraction of surface cells that are metal.
    pub metal_fraction: Span<f32>,
    /// Accepted fraction of surface cells that stay rock.
    pub rock_fraction: Span<f32>,
}

impl Default for MaterialConfig {
    fn default() -> Self {
        Self {
            silt_max_slope_deg: 25.0,
            vent_min_slope_deg: 60.0,
            fault_lines: Span::new(1, 2),
            fault_half_width_m: 3.0,
            fault_wander_m: 30.0,
            fault_wavelength_m: 120.0,
            fault_anchor_offset: 0.5,
            spawn_vent_margin_m: 0.0,
            wreck_pieces: Span::new(2, 4),
            wreck_spread_m: 8.0,
            wreck_piece_radius_m: Span::new(3.0, 4.5),
            silt_fraction: Span::new(0.1, 0.4),
            vent_fraction: Span::new(0.0003, 0.05),
            metal_fraction: Span::new(0.0001, 0.005),
            rock_fraction: Span::new(0.5, 0.9),
        }
    }
}

impl MaterialConfig {
    fn check(&self) -> Result<(), String> {
        for (what, v) in [
            ("materials.fault_half_width_m", self.fault_half_width_m),
            ("materials.fault_wavelength_m", self.fault_wavelength_m),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{what} must be > 0, got {v}"));
            }
        }
        for (what, v) in [
            ("materials.fault_wander_m", self.fault_wander_m),
            ("materials.fault_anchor_offset", self.fault_anchor_offset),
            ("materials.spawn_vent_margin_m", self.spawn_vent_margin_m),
            ("materials.wreck_spread_m", self.wreck_spread_m),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{what} must be finite and >= 0, got {v}"));
            }
        }
        if !(0.0..90.0).contains(&self.silt_max_slope_deg)
            || !(self.silt_max_slope_deg..=90.0).contains(&self.vent_min_slope_deg)
            || self.silt_max_slope_deg >= self.vent_min_slope_deg
        {
            return Err(
                "materials: need 0 <= silt_max_slope_deg < vent_min_slope_deg <= 90".into(),
            );
        }
        self.fault_lines.check("materials.fault_lines")?;
        if self.fault_lines.max > 8 {
            return Err("materials.fault_lines: at most 8".into());
        }
        self.wreck_pieces.check("materials.wreck_pieces")?;
        if self.wreck_pieces.max > 16 {
            return Err("materials.wreck_pieces: at most 16".into());
        }
        self.wreck_piece_radius_m
            .check_positive("materials.wreck_piece_radius_m")?;
        for (what, s) in [
            ("materials.silt_fraction", self.silt_fraction),
            ("materials.vent_fraction", self.vent_fraction),
            ("materials.metal_fraction", self.metal_fraction),
            ("materials.rock_fraction", self.rock_fraction),
        ] {
            s.check(what)?;
            if s.min < 0.0 || s.max > 1.0 {
                return Err(format!("{what} must lie in [0, 1]"));
            }
        }
        Ok(())
    }
}

/// Placement and the navigation graph (P4-06, open questions Q84–Q87).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlacementConfig {
    /// Recorders to recover, each in its own chamber (never the entry).
    pub recorders: u32,
    /// Shortest nav-graph path between any two recorders' chambers, metres.
    pub recorder_min_path_m: f32,
    /// At least this many recorders lie below the deepest thermocline.
    pub recorders_below_thermocline: u32,
    /// A recorder sits at most this far from its chamber's centre
    /// (horizontally), as a fraction of the chamber's radius.
    pub recorder_offset: f32,
    /// ... and this far above the floor beneath it, metres.
    pub recorder_above_floor_m: f32,
    /// A recorder lies at least this far above (shallower than) the
    /// vessel's depth rating (`resources.ron` `depth_rating_m`), metres, so
    /// a recovery does not take the hull over its rating (Q160). A chamber
    /// with no such site within `recorder_shallow_offset` radii holds no
    /// recorder.
    pub recorder_rating_margin_m: f32,
    /// When the drawn site is deeper than that (or down a shaft, below), the
    /// usable site nearest to it within this fraction of the chamber's
    /// radius (at least `recorder_offset`) is used instead (Q160).
    pub recorder_shallow_offset: f32,
    /// A recorder lies at most this many half heights below its chamber's
    /// centre: deeper, the column fell down a shaft under the chamber (a
    /// chimney), too narrow to work the arm in; the nearest site within
    /// `recorder_shallow_offset` radii that is not is used instead (Q160).
    pub recorder_max_drop: f32,
    /// The extraction buoy floats this far above the shallowest thermocline, metres.
    pub buoy_above_thermocline_m: Span<f32>,
    /// ... and at least this far from a chamber's floor and ceiling, metres.
    pub buoy_clearance_m: f32,
    /// A chamber is a silt basin (Latcher territory) when at least this
    /// fraction of the floor under its middle is silt.
    pub latcher_min_silt: f32,
    /// The floor sampled for that: within this fraction of the chamber's radius.
    pub latcher_basin_radius: f32,
    /// The Latcher rests this far above the silt, metres.
    pub latcher_above_silt_m: f32,
    /// Chambers on the Listener's patrol (review B8: each must pass
    /// `listener_ok`; the route uses at least one chimney).
    pub patrol_chambers: Span<u32>,
    /// Keep the Listener's patrol out of the entry chamber.
    pub patrol_avoid_entry: bool,
    /// Prefer patrols whose chambers all lie at least this far (nav path,
    /// centre to centre) from the entry chamber, metres.
    pub patrol_spawn_distance_m: f32,
    /// When no patrol over `patrol_chambers` exists, patrol two qualifying
    /// chambers joined by a chimney instead (else the seed is rejected).
    pub patrol_pair_fallback: bool,
    /// When no patrol through a chimney keeps clear of the objectives
    /// (below), patrol 2 or more qualifying chambers joined without one: a
    /// level patrol on one side of the thermocline (Q161; else the seed is
    /// rejected).
    pub patrol_level_fallback: bool,
    /// Keep the Listener's patrol (chambers and passages) out of the
    /// extraction buoy's chamber or shaft (Q161).
    pub patrol_avoid_buoy: bool,
    /// At least this many recorder chambers lie off the Listener's patrol
    /// ("quiet objectives", Q161).
    pub patrol_quiet_recorders: u32,
    /// Prefer patrols whose every node (chambers and passage joints) lies at
    /// least this far (nav path) from the extraction buoy, metres (Q161).
    pub patrol_buoy_distance_m: f32,
    /// The longest way (nav path) to the buoy from the spawn and from any
    /// recorder, metres (Q315). Moss turns the legs home when the air left
    /// only just covers this way at a crawl (`guidance.ron` `turn_back_*`):
    /// from 950 m he would do so with full tanks.
    pub buoy_max_path_m: f32,
    /// The longest contract, metres of nav path: spawn, each recorder
    /// (nearest first, as Moss calls them), buoy (Q315). The air lasts 20
    /// minutes; a pilot covers about 1.9 m/s over a dive.
    pub contract_max_path_m: f32,
    /// Chatterer swarms placed on the Listener's patrol, at most one per
    /// patrol chamber (P6-12, Q215; the game spawns at most
    /// `creatures.ron` `chatterer.swarms` of them).
    pub prey_swarms: u32,
    /// Siltbacks per sector (Q356), each lying in the silt of a basin of
    /// its own that is neither the entry nor the Latcher's. Fewer where
    /// there is no such silt: no seed is rejected for it.
    pub siltbacks: u32,
    /// The first sector (from 0) that has any.
    pub siltbacks_from_sector: u32,
    /// It lies this far from a recorder of its chamber, metres (horizontal);
    /// where none has such a bed, anywhere in a silt basin.
    pub siltback_recorder_m: Span<f32>,
    /// Its middle lies this far above the silt, metres (`creatures.ron`
    /// `siltback.body.half_height_m` and a little).
    pub siltback_above_silt_m: f32,
    /// Its bed is silt, and clear of rock, this far round its middle, metres.
    pub siltback_bed_m: f32,
}

impl Default for PlacementConfig {
    fn default() -> Self {
        Self {
            recorders: 3,
            recorder_min_path_m: 150.0,
            recorders_below_thermocline: 1,
            recorder_offset: 0.4,
            recorder_above_floor_m: 3.0,
            recorder_rating_margin_m: 6.0,
            recorder_shallow_offset: 0.7,
            recorder_max_drop: 1.25,
            buoy_above_thermocline_m: Span::new(4.0, 30.0),
            buoy_clearance_m: 3.0,
            latcher_min_silt: 0.3,
            latcher_basin_radius: 0.8,
            latcher_above_silt_m: 2.0,
            patrol_chambers: Span::new(3, 4),
            patrol_avoid_entry: true,
            patrol_spawn_distance_m: 120.0,
            patrol_pair_fallback: true,
            patrol_level_fallback: true,
            patrol_avoid_buoy: true,
            patrol_quiet_recorders: 1,
            patrol_buoy_distance_m: 100.0,
            buoy_max_path_m: 700.0,
            contract_max_path_m: 1800.0,
            prey_swarms: 3,
            siltbacks: 1,
            siltbacks_from_sector: 1,
            siltback_recorder_m: Span::new(12.0, 22.0),
            siltback_above_silt_m: 1.1,
            siltback_bed_m: 2.0,
        }
    }
}

impl PlacementConfig {
    fn check(&self) -> Result<(), String> {
        for (what, v) in [
            ("placement.buoy_max_path_m", self.buoy_max_path_m),
            ("placement.contract_max_path_m", self.contract_max_path_m),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{what} must be > 0, got {v}"));
            }
        }
        if self.recorders == 0 || self.recorders > 8 {
            return Err("placement.recorders must lie in 1..=8".into());
        }
        if self.recorders_below_thermocline > self.recorders {
            return Err("placement.recorders_below_thermocline must be <= recorders".into());
        }
        if self.patrol_quiet_recorders > self.recorders {
            return Err("placement.patrol_quiet_recorders must be <= recorders".into());
        }
        for (what, v) in [
            ("placement.recorder_min_path_m", self.recorder_min_path_m),
            (
                "placement.recorder_above_floor_m",
                self.recorder_above_floor_m,
            ),
            ("placement.buoy_clearance_m", self.buoy_clearance_m),
            ("placement.latcher_above_silt_m", self.latcher_above_silt_m),
            (
                "placement.patrol_spawn_distance_m",
                self.patrol_spawn_distance_m,
            ),
            (
                "placement.recorder_rating_margin_m",
                self.recorder_rating_margin_m,
            ),
            (
                "placement.patrol_buoy_distance_m",
                self.patrol_buoy_distance_m,
            ),
            ("placement.recorder_max_drop", self.recorder_max_drop),
            (
                "placement.siltback_above_silt_m",
                self.siltback_above_silt_m,
            ),
            ("placement.siltback_bed_m", self.siltback_bed_m),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{what} must be finite and >= 0, got {v}"));
            }
        }
        for (what, v) in [
            ("placement.recorder_offset", self.recorder_offset),
            (
                "placement.recorder_shallow_offset",
                self.recorder_shallow_offset,
            ),
            ("placement.latcher_min_silt", self.latcher_min_silt),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{what} must lie in [0, 1], got {v}"));
            }
        }
        if !(self.latcher_basin_radius > 0.0 && self.latcher_basin_radius <= 1.0) {
            return Err("placement.latcher_basin_radius must lie in (0, 1]".into());
        }
        self.buoy_above_thermocline_m
            .check("placement.buoy_above_thermocline_m")?;
        if self.buoy_above_thermocline_m.min < 0.0 {
            return Err("placement.buoy_above_thermocline_m must be >= 0".into());
        }
        self.siltback_recorder_m
            .check("placement.siltback_recorder_m")?;
        self.patrol_chambers.check("placement.patrol_chambers")?;
        if self.patrol_chambers.min < 2 || self.patrol_chambers.max > 8 {
            return Err("placement.patrol_chambers must lie in 2..=8".into());
        }
        Ok(())
    }
}

/// The headless readability check (P4-07, open questions Q97–Q99): CPU FDTD
/// pings from each chamber's centre, measured on the chamber's walls. See
/// [`crate::readability`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadabilityConfig {
    /// Run the check at all. Off: `metrics.readability` stays empty and no
    /// seed is rejected for readability.
    pub enabled: bool,
    /// Reject a seed when a chamber falls outside the thresholds below. Off:
    /// measure only, and report the numbers in `metrics.readability`.
    pub reject: bool,
    /// A chamber's walls are the near-wall water cells joined to its centre
    /// within this many chamber radii (plan view, at the centre's depth).
    pub boundary_reach: f32,
    /// Open space kept around that disc inside the cropped window, before
    /// the absorbing sponge, metres.
    pub window_margin_m: f32,
    /// Sweeps fired from the centre, on headings evenly spread from north.
    pub sweep_headings: u32,
    /// Each ping runs until its front has passed the chamber's farthest
    /// cell by this much (reflections that light hidden walls), metres.
    pub listen_m: f32,
    /// Clutter: a cell's direct arrival lasts the wavelet's support plus this
    /// much travel either side of its straight-line arrival, metres.
    pub direct_slack_m: f32,
    /// Clutter: late energy is what arrives in this much travel after a
    /// cell's direct arrival, metres.
    pub late_window_m: f32,
    /// A wall cell is lit when its scope return (envelope × the phosphor's
    /// `edge_gain` × the wall's reflection, as `phosphor_cell` computes it)
    /// reaches this, from any of the pings.
    pub lit_return: f32,
    /// A dead zone is a run of never-lit wall cells at least this long, metres.
    pub dead_zone_arc_m: f32,
    /// Reject a chamber whose lit share of the wall cells is below this.
    pub min_coverage: f32,
    /// Reject a chamber whose late (reverberant) energy exceeds this many
    /// times its direct energy (the survey ping, over the chamber's water).
    pub max_clutter: f32,
    /// Reject a chamber with more dead zones than this.
    pub max_dead_zones: u32,
}

impl Default for ReadabilityConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            reject: true,
            boundary_reach: 1.3,
            window_margin_m: 16.0,
            sweep_headings: 4,
            listen_m: 40.0,
            direct_slack_m: 4.0,
            late_window_m: 100.0,
            lit_return: 0.08,
            dead_zone_arc_m: 20.0,
            min_coverage: 0.8,
            max_clutter: 1.0,
            max_dead_zones: 1,
        }
    }
}

impl ReadabilityConfig {
    fn check(&self) -> Result<(), String> {
        for (what, v) in [
            ("readability.boundary_reach", self.boundary_reach),
            ("readability.lit_return", self.lit_return),
            ("readability.dead_zone_arc_m", self.dead_zone_arc_m),
            ("readability.max_clutter", self.max_clutter),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{what} must be > 0, got {v}"));
            }
        }
        for (what, v) in [
            ("readability.window_margin_m", self.window_margin_m),
            ("readability.listen_m", self.listen_m),
            ("readability.direct_slack_m", self.direct_slack_m),
            ("readability.late_window_m", self.late_window_m),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{what} must be finite and >= 0, got {v}"));
            }
        }
        if self.boundary_reach > 4.0 {
            return Err("readability.boundary_reach must be <= 4 chamber radii".into());
        }
        if self.sweep_headings > 16 {
            return Err("readability.sweep_headings must be <= 16".into());
        }
        if !(0.0..=1.0).contains(&self.min_coverage) {
            return Err("readability.min_coverage must lie in [0, 1]".into());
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
        self.check_one()?;
        for c in &self.characters {
            self.with_character(c)
                .check_one()
                .map_err(|e| format!("character {:?}: {e}", c.name))?;
        }
        Ok(())
    }

    /// Check the sections as they stand, whatever the characters.
    fn check_one(&self) -> Result<(), String> {
        self.threat.check()?;
        self.spurs.check()?;
        self.clefts.check()?;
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
        for (what, h) in [
            ("chambers.half_height_m", c.half_height_m),
            ("chambers.rift_half_height_m", c.rift_half_height_m),
            ("chambers.low_half_height_m", c.low_half_height_m),
            ("chambers.hall_half_height_m", c.hall_half_height_m),
            ("chambers.rift_aspect", c.rift_aspect),
        ] {
            h.check_positive(what)?;
        }
        if c.rift_aspect.max > 1.0 {
            return Err("chambers.rift_aspect must lie in (0, 1]".into());
        }
        let m = &c.rooms;
        check_weights("chambers.rooms", &[m.cavern, m.rift, m.low, m.hall])?;
        let w = &p.widths;
        check_weights("passages.widths", &[w.squeeze, w.tunnel, w.gallery])?;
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
            ("gallery", p.gallery_radius_m.min),
        ] {
            if 2.0 * r < p.min_clearance_m {
                return Err(format!(
                    "passages.{what}_radius_m.min {r} gives less than min_clearance_m {}",
                    p.min_clearance_m
                ));
            }
        }
        p.gallery_radius_m
            .check_positive("passages.gallery_radius_m")?;
        p.squeeze_radius_m
            .check_positive("passages.squeeze_radius_m")?;
        if !(p.squeeze_clearance_m > 0.0 && 2.0 * p.squeeze_radius_m.min >= p.squeeze_clearance_m) {
            return Err(format!(
                "passages.squeeze_radius_m.min {} gives less than squeeze_clearance_m {}",
                p.squeeze_radius_m.min, p.squeeze_clearance_m
            ));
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
        let tallest = c
            .half_height_m
            .max
            .max(c.rift_half_height_m.max)
            .max(c.low_half_height_m.max)
            .max(c.hall_half_height_m.max);
        if z_hi - z_lo <= 2.0 * tallest {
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
        if self.thermoclines.is_empty() {
            return Err(
                "at least one thermocline slot: the extraction buoy and the Listener need one"
                    .into(),
            );
        }
        if c.count.min <= self.placement.recorders {
            return Err(
                "chambers.count.min must exceed placement.recorders (the entry holds none)".into(),
            );
        }
        self.carve.check()?;
        self.thermal.check()?;
        self.materials.check()?;
        self.placement.check()?;
        self.readability.check()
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

    /// Q315: a campaign's first sectors are all different kinds of cave, the
    /// order depends on the campaign, and resolving twice changes nothing.
    #[test]
    fn a_campaign_deals_out_every_character_in_turn() {
        let cfg = GenConfig::default();
        let n = cfg.characters.len() as u32;
        let names = |campaign: u64| -> Vec<String> {
            (0..n)
                .map(|s| {
                    let one = cfg.for_sector(Seed(campaign), s);
                    assert_eq!(one.for_sector(Seed(campaign + 99), s + 5), one);
                    one.character_name().to_owned()
                })
                .collect()
        };
        // Any character is as likely to come first as any other.
        let mut first = std::collections::BTreeMap::new();
        for campaign in 0..2000 {
            let one = cfg.for_sector(Seed(campaign), 0);
            *first.entry(one.character_name().to_owned()).or_insert(0u32) += 1;
        }
        assert!(first.values().all(|n| (420..580).contains(n)), "{first:?}");
        for campaign in 0..32 {
            let mut dealt = names(campaign);
            assert_eq!(
                cfg.for_sector(Seed(campaign), n).character_name(),
                dealt[0],
                "the order repeats"
            );
            dealt.sort();
            dealt.dedup();
            assert_eq!(dealt.len(), n as usize, "campaign {campaign}");
        }
        let mut plain = cfg;
        plain.characters.clear();
        assert_eq!(plain.for_sector(Seed(1), 0), plain);
        assert_eq!(plain.character_name(), "plain");
    }

    #[test]
    fn a_bad_character_is_named_in_the_error() {
        let mut cfg = GenConfig::default();
        cfg.characters[1].count = Span::new(2, 2);
        let err = cfg.validate().expect_err("too few chambers").to_string();
        assert!(err.contains(&cfg.characters[1].name), "{err}");
    }

    #[test]
    fn rejects_bad_ron() {
        assert!(matches!(
            GenConfig::from_ron("(band: 3)"),
            Err(GenError::Config(_))
        ));
    }
}
