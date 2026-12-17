//! The passive sonar's bearing-time record (Q254): every sound the
//! hydrophone hears from outside the sub, drawn at its bearing, with time
//! running down. A "waterfall".
//!
//! It is a second view of the hydrophone's [`HeardCue`]s, like the
//! [`BearingRing`](super::BearingRing): never of true positions (ADR 0008
//! R3). It gives **bearing only, never range**. A pilot finds a source by
//! moving and watching its trace drift, and reads behaviour from the trace:
//! a steady bearing that grows brighter is closing, a trace that sweeps
//! across the record is circling or passing.
//!
//! # The record
//!
//! [`WATERFALL_BINS`] bearing bins (5° each; bin `b` is the compass bearing
//! `b · 5°`, 0 north, clockwise) by up to [`MAX_WATERFALL_ROWS`] rows, the
//! newest first. A row covers `row_s` seconds ([`WaterfallTuning`]); rows
//! older than `history_s` drop off the end. Each row has two channels:
//!
//! * `low`: sounds in the low band (the big things: the Listener's body and
//!   its calls), drawn in amber;
//! * `high`: sounds in the mid and high bands (clicks, scrapes, the
//!   recorders' and the buoy's beacons), drawn in green.
//!
//! # What writes it
//!
//! Only **non-self** cues with a bearing, while the hydrophone hears them
//! (so nothing inaudible or masked by the sub's own noise, and nothing
//! before its travel time: running dark shows more). On every tick an active
//! cue lights the bin of its (jittered, 5°-rounded) bearing with an
//! intensity from its received level (a floor `min_intensity` at
//! `level_dim_db`, rising linearly to 1 at `level_full_db`); a row keeps the
//! brightest value each bin saw during its `row_s`. The bearing jitter makes
//! a steady contact a slightly ragged line, as on a real record.
//!
//! The sub's own pings are loud enough to deafen the hydrophone for their
//! duration; that shows as a gap in every trace.
//!
//! # State
//! [`BearingWaterfall`] is stepped once per fixed tick ([`derive_waterfall`],
//! [`PerceptionSystems::Bearings`](super::PerceptionSystems::Bearings)), so it
//! is headless data like every other percept; `crate::waterfall` only draws
//! it. It is presentation derived from hashed state (the cues, the sub's
//! heading) and adds nothing to the checksum. Agents already get the same
//! cues, with their bearings, in `Observation.heard`.

use std::collections::VecDeque;

use bevy::prelude::*;
use pinger_core::Band;
use pinger_core::units::FIXED_TICK_HZ;
use serde::{Deserialize, Serialize};

use super::hearing::{HeardCue, HearingState};
use crate::sim::SimTick;
use crate::tuning::Tuned;
use crate::vessel::Vessel;

/// Bearing bins across the record: 5° each.
pub const WATERFALL_BINS: usize = 72;

/// Degrees per bin.
pub const WATERFALL_BIN_DEG: f32 = 360.0 / WATERFALL_BINS as f32;

/// Most rows the record keeps (and the display's texture holds).
pub const MAX_WATERFALL_ROWS: usize = 256;

/// The waterfall's numbers (`assets/tuning/waterfall.ron`). See the
/// [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaterfallTuning {
    /// Seconds of history on the record (> 0).
    pub history_s: f32,
    /// Seconds one row covers (> 0; `history_s / row_s` rows, at most
    /// [`MAX_WATERFALL_ROWS`]).
    pub row_s: f32,
    /// Received level that writes at `min_intensity`, dB.
    pub level_dim_db: f32,
    /// Received level that writes at full intensity, dB (> `level_dim_db`).
    pub level_full_db: f32,
    /// Intensity of the quietest heard cue, `[0, 1]`.
    pub min_intensity: f32,
    /// The instrument's width, fraction of the screen height (> 0); it is
    /// narrowed to the room beside the scope.
    pub width: f32,
    /// The instrument's height, fraction of the screen height, `(0, 1]`.
    pub height: f32,
    /// A full-intensity trace, phosphor persistence units (the display shows
    /// `1 − exp(−gain · x)` like the scope), >= 0.
    pub brightness: f32,
    /// How much of its brightness the oldest row keeps, `[0, 1]`.
    pub oldest_share: f32,
    /// The receiver's background hiss, persistence units (0: a clean record).
    pub noise: f32,
    /// The grid's and the frame's brightness, persistence units.
    pub grid_brightness: f32,
}

impl Default for WaterfallTuning {
    fn default() -> Self {
        Self {
            history_s: 60.0,
            row_s: 0.25,
            level_dim_db: 55.0,
            level_full_db: 100.0,
            min_intensity: 0.3,
            width: 0.26,
            height: 0.46,
            brightness: 1.6,
            oldest_share: 0.35,
            noise: 0.03,
            grid_brightness: 0.05,
        }
    }
}

impl WaterfallTuning {
    /// Reject values the record cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("history_s", self.history_s),
            ("row_s", self.row_s),
            ("width", self.width),
            ("height", self.height),
        ];
        for (name, v) in positive {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{name} {v} must be > 0"));
            }
        }
        if self.row_s > self.history_s {
            return Err(format!(
                "row_s {} must not exceed history_s {}",
                self.row_s, self.history_s
            ));
        }
        if self.history_s / self.row_s > MAX_WATERFALL_ROWS as f32 {
            return Err(format!(
                "history_s / row_s = {} rows, more than {MAX_WATERFALL_ROWS}",
                self.history_s / self.row_s
            ));
        }
        if self.level_full_db.partial_cmp(&self.level_dim_db) != Some(std::cmp::Ordering::Greater) {
            return Err(format!(
                "level_full_db {} must exceed level_dim_db {}",
                self.level_full_db, self.level_dim_db
            ));
        }
        if self.height > 1.0 {
            return Err(format!("height {} must be <= 1", self.height));
        }
        for (name, v) in [
            ("min_intensity", self.min_intensity),
            ("oldest_share", self.oldest_share),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{name} {v} outside 0..=1"));
            }
        }
        for (name, v) in [
            ("brightness", self.brightness),
            ("noise", self.noise),
            ("grid_brightness", self.grid_brightness),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        Ok(())
    }

    /// Fixed ticks per row (at least 1).
    pub fn row_ticks(&self) -> u64 {
        ((f64::from(self.row_s) * FIXED_TICK_HZ).round() as u64).max(1)
    }

    /// Rows the record keeps.
    pub fn rows(&self) -> usize {
        ((self.history_s / self.row_s).round() as usize).clamp(1, MAX_WATERFALL_ROWS)
    }

    /// The intensity a cue received at `level_db` writes, `min_intensity..=1`.
    pub fn intensity(&self, level_db: f32) -> f32 {
        let t = (level_db - self.level_dim_db) / (self.level_full_db - self.level_dim_db);
        self.min_intensity + (1.0 - self.min_intensity) * t.clamp(0.0, 1.0)
    }
}

/// The bin of a compass bearing in whole degrees.
pub fn bearing_bin(bearing_deg: u16) -> usize {
    ((f32::from(bearing_deg % 360) / WATERFALL_BIN_DEG).round() as usize) % WATERFALL_BINS
}

/// One row of the record: the brightest intensity each bearing bin saw
/// during the row's time, per channel (`0..=1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterfallRow {
    /// The fixed tick the row closed on.
    pub tick: u64,
    /// Low-band sounds (amber).
    pub low: [f32; WATERFALL_BINS],
    /// Mid- and high-band sounds (green).
    pub high: [f32; WATERFALL_BINS],
}

impl WaterfallRow {
    const EMPTY: Self = Self {
        tick: 0,
        low: [0.0; WATERFALL_BINS],
        high: [0.0; WATERFALL_BINS],
    };

    /// Nothing was heard during the row.
    pub fn is_silent(&self) -> bool {
        self.low.iter().chain(&self.high).all(|v| *v == 0.0)
    }

    /// The brightest bin of either channel and its intensity, if any is lit.
    pub fn loudest_bin(&self) -> Option<(usize, f32)> {
        (0..WATERFALL_BINS)
            .map(|b| (b, self.low[b].max(self.high[b])))
            .filter(|(_, v)| *v > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }
}

/// The bearing-time record. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct BearingWaterfall {
    /// Closed rows, newest first.
    rows: VecDeque<WaterfallRow>,
    /// The row being written.
    open: WaterfallRow,
    /// The sub's compass heading, degrees `0..360` (for the display's
    /// own-heading mark).
    heading_deg: f32,
}

impl Default for BearingWaterfall {
    fn default() -> Self {
        Self {
            rows: VecDeque::new(),
            open: WaterfallRow::EMPTY,
            heading_deg: 0.0,
        }
    }
}

impl BearingWaterfall {
    /// The closed rows, newest first.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &WaterfallRow> {
        self.rows.iter()
    }

    /// The newest closed row.
    pub fn newest(&self) -> Option<&WaterfallRow> {
        self.rows.front()
    }

    /// The sub's compass heading when the record was last stepped, degrees.
    pub fn heading_deg(&self) -> f32 {
        self.heading_deg
    }

    /// One fixed tick: write the active cues into the open row, and close it
    /// when `tick` ends a row.
    pub fn step(&mut self, active: &[HeardCue], heading_deg: f32, tick: u64, t: &WaterfallTuning) {
        self.heading_deg = heading_deg.rem_euclid(360.0);
        for cue in active {
            let Some(bearing) = cue.bearing_deg.filter(|_| !cue.is_self) else {
                continue;
            };
            let v = t.intensity(f32::from(cue.level_db));
            let channel = match cue.band {
                Band::Low => &mut self.open.low,
                Band::Mid | Band::High => &mut self.open.high,
            };
            let slot = &mut channel[bearing_bin(bearing)];
            *slot = slot.max(v);
        }
        if tick.is_multiple_of(t.row_ticks()) {
            self.open.tick = tick;
            self.rows.push_front(self.open);
            self.rows.truncate(t.rows());
            self.open = WaterfallRow::EMPTY;
        }
    }
}

/// `FixedUpdate` ([`PerceptionSystems::Bearings`](super::PerceptionSystems::Bearings),
/// in a dive): step the [`BearingWaterfall`] from the hydrophone's active cues.
pub(super) fn derive_waterfall(
    tick: Res<SimTick>,
    tuning: Res<Tuned<WaterfallTuning>>,
    hearing: Option<Res<HearingState>>,
    vessels: Query<&Vessel>,
    mut waterfall: ResMut<BearingWaterfall>,
) {
    let active: Vec<HeardCue> = hearing
        .as_deref()
        .map(|h| h.active().copied().collect())
        .unwrap_or_default();
    let heading = vessels
        .iter()
        .next()
        .map_or(0.0, |v| v.state.heading.to_degrees());
    waterfall.step(&active, heading, tick.0, &tuning);
}

/// `OnExit(Dive)`: a blank record.
pub(super) fn clear_waterfall(mut waterfall: ResMut<BearingWaterfall>) {
    *waterfall = BearingWaterfall::default();
}

#[cfg(test)]
mod tests {
    use super::super::hearing::Elevation;
    use super::*;

    fn cue(bearing: Option<u16>, band: Band, level_db: i16, is_self: bool) -> HeardCue {
        HeardCue {
            id: 1,
            signature_id: "impact",
            band,
            level_db,
            snr_db: 10,
            bearing_deg: bearing,
            elevation: Elevation::Level,
            muffle_db: 0,
            across_layer: false,
            onset_tick: 1,
            duration_ticks: 1,
            is_self,
        }
    }

    #[test]
    fn shipped_waterfall_ron_parses_as_default() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/tuning/waterfall.ron"
        );
        let text = std::fs::read_to_string(path).expect("shipped waterfall.ron");
        let shipped: WaterfallTuning = ron::from_str(&text).expect("parse waterfall.ron");
        assert_eq!(shipped, WaterfallTuning::default());
        assert_eq!(shipped.validate(), Ok(()));
        assert_eq!(shipped.row_ticks(), 15);
        assert_eq!(shipped.rows(), 240);
    }

    #[test]
    fn validation_rejects_bad_values() {
        let ok = WaterfallTuning::default();
        let bad = [
            WaterfallTuning { row_s: 0.0, ..ok },
            WaterfallTuning {
                history_s: 600.0,
                ..ok
            },
            WaterfallTuning {
                level_full_db: ok.level_dim_db,
                ..ok
            },
            WaterfallTuning {
                min_intensity: 1.5,
                ..ok
            },
            WaterfallTuning { height: 1.2, ..ok },
            WaterfallTuning {
                brightness: -1.0,
                ..ok
            },
        ];
        for t in bad {
            assert!(t.validate().is_err(), "{t:?}");
        }
    }

    #[test]
    fn bearings_fall_into_five_degree_bins() {
        assert_eq!(bearing_bin(0), 0);
        assert_eq!(bearing_bin(5), 1);
        assert_eq!(bearing_bin(90), 18);
        assert_eq!(bearing_bin(355), 71);
        assert_eq!(bearing_bin(358), 0, "rounds across north");
        assert_eq!(bearing_bin(360), 0);
    }

    #[test]
    fn louder_cues_write_brighter() {
        let t = WaterfallTuning::default();
        assert_eq!(t.intensity(40.0), t.min_intensity);
        assert_eq!(t.intensity(120.0), 1.0);
        assert!(t.intensity(70.0) < t.intensity(90.0));
    }

    #[test]
    fn rows_close_on_time_and_keep_the_brightest_per_bin_and_band() {
        let t = WaterfallTuning::default();
        let mut w = BearingWaterfall::default();
        let cues = [
            cue(Some(90), Band::Low, 100, false),
            cue(Some(90), Band::High, 60, false),
            cue(Some(270), Band::Mid, 80, false),
            // Own sounds and cues without a bearing never write.
            cue(None, Band::Mid, 120, true),
            cue(Some(180), Band::Mid, 120, true),
        ];
        for tick in 1..15 {
            w.step(&cues, 45.0, tick, &t);
            assert_eq!(w.rows().len(), 0, "the first row is still open");
        }
        // A louder moment in the same bin wins; a quieter one does not lower it.
        w.step(&[cue(Some(270), Band::Mid, 100, false)], 45.0, 15, &t);
        let row = *w.newest().expect("a row closed on tick 15");
        assert_eq!(row.tick, 15);
        assert_eq!(row.low[18], 1.0);
        assert_eq!(row.high[18], t.intensity(60.0));
        assert_eq!(row.high[54], 1.0);
        assert_eq!(row.low[54], 0.0);
        assert_eq!(row.high[36], 0.0, "own sounds leave no trace");
        assert_eq!(row.loudest_bin().map(|(_, v)| v), Some(1.0));
        assert_eq!(w.heading_deg(), 45.0);

        // Silence scrolls the trace down; the record keeps `rows()` rows.
        for tick in 16..=15 * 300 {
            w.step(&[], -90.0, tick, &t);
        }
        assert_eq!(w.rows().len(), t.rows());
        assert!(w.rows().all(WaterfallRow::is_silent));
        assert_eq!(w.newest().map(|r| r.tick), Some(4500));
        assert_eq!(w.heading_deg(), 270.0);
    }
}
