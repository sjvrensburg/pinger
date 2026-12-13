//! How a [`HeardCue`] sounds (P5-03, P5-08): the pure mapping from a cue to
//! a voice (which sound, which bus, gain, low-pass cutoff, direction, when
//! it starts, whether it loops). No Bevy systems and no audio device here,
//! so P5-08's scheduling tests run anywhere; [`super::hydrophone`] plays
//! the voices.
//!
//! # The mapping (`assets/tuning/cue_audio.ron`, open questions Q113–Q117)
//!
//! | Voice | From the cue |
//! |---|---|
//! | **start** | its `onset_tick`: the arrival tick (the ledger already delayed it by `r / c`, ADR 0004), so it sounds on the tick it is heard |
//! | **gain** | `clamp((level_db − reference) · level_slope, min_gain_db, max_gain_db)`; `reference` is `reference_level_db` (world) or `self_reference_level_db` (self). The received level already carries the ledger's TL, so distance is never recomputed: with `level_slope` 1 a cue 6 dB further down the ledger plays 6 dB quieter |
//! | **cutoff** | `open_cutoff_hz · 2^(−muffle_db / muffle_db_per_octave)`, at least `min_cutoff_hz`: rock and thermoclines on the way (the cue's `muffle_db`) make it duller |
//! | **direction** | world cues: the bearing relative to the sub's heading (the listener faces the bow), `above` / `below` tilted by `elevation_deg`, as a unit offset for the HRTF (x right, y up, −z ahead). Self cues have none: they play dry |
//! | **bus** | world cues on the hydrophone bus (HRTF), self cues dry on the hull bus (Q88) |
//! | **loops** | the cue's kind goes on ([`EmissionKind::is_continuous`]): it loops until the cue ends; otherwise it plays once |
//! | **sound** | [`Sound::for_signature`], else a placeholder per band ([`fallback_sound`]) so that every world cue is heard (P5-10's 1:1 parity) |
//!
//! Self cues of the sub's machinery ([`is_hull_foley`]: scrubber, heater,
//! thrusters, cavitation, pumps, vents, flooding, manipulator, creaks) get
//! **no voice here**: P5-02's hull foley plays them from the vessel state.
//! The sub's own pings, the decoy launch thunk and hull impacts are self
//! cues this module voices.

use bevy::math::Vec3;
use pinger_core::{Band, EmissionKind};
use serde::{Deserialize, Serialize};

use super::synth::{BusKind, Sound};
use crate::perception::hearing::signature_kind;
use crate::perception::{Elevation, HeardCue};

/// Firewheel's widest low-pass cutoff (no filtering), Hz.
pub const MAX_CUTOFF_HZ: f32 = 20_480.0;
/// Firewheel's narrowest low-pass cutoff, Hz.
pub const MIN_CUTOFF_HZ: f32 = 20.0;

/// How cues sound (`assets/tuning/cue_audio.ron`). Presentation only: the
/// rules never read it. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CueAudioTuning {
    /// A world cue received at this level plays at 0 dB gain, dB.
    pub reference_level_db: f32,
    /// A self cue at this level (at the hydrophone) plays at 0 dB gain, dB.
    pub self_reference_level_db: f32,
    /// dB of gain per dB of received level (`(0, 2]`; 1 follows the ledger
    /// dB for dB, less compresses the range so faint cues stay audible).
    pub level_slope: f32,
    /// Quietest voice, dB.
    pub min_gain_db: f32,
    /// Loudest voice, dB (`<= 0`, under `min_gain_db` never).
    pub max_gain_db: f32,
    /// Cutoff of an unmuffled cue, Hz (`20480` = no filter).
    pub open_cutoff_hz: f32,
    /// The cutoff falls an octave per this many dB of muffling (`> 0`).
    pub muffle_db_per_octave: f32,
    /// The lowest cutoff, Hz.
    pub min_cutoff_hz: f32,
    /// How far above or below the horizontal `above` / `below` cues are
    /// placed, degrees (`[0, 90]`).
    pub elevation_deg: f32,
}

impl Default for CueAudioTuning {
    fn default() -> Self {
        Self {
            reference_level_db: 120.0,
            self_reference_level_db: 150.0,
            level_slope: 0.75,
            min_gain_db: -48.0,
            max_gain_db: -6.0,
            open_cutoff_hz: MAX_CUTOFF_HZ,
            muffle_db_per_octave: 5.0,
            min_cutoff_hz: 150.0,
            elevation_deg: 35.0,
        }
    }
}

impl CueAudioTuning {
    /// Reject values the mapping cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("reference_level_db", self.reference_level_db),
            ("self_reference_level_db", self.self_reference_level_db),
            ("level_slope", self.level_slope),
            ("min_gain_db", self.min_gain_db),
            ("max_gain_db", self.max_gain_db),
            ("open_cutoff_hz", self.open_cutoff_hz),
            ("muffle_db_per_octave", self.muffle_db_per_octave),
            ("min_cutoff_hz", self.min_cutoff_hz),
            ("elevation_deg", self.elevation_deg),
        ] {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
        }
        if !(self.level_slope > 0.0 && self.level_slope <= 2.0) {
            return Err(format!("level_slope {} outside (0, 2]", self.level_slope));
        }
        if self.max_gain_db > 0.0 || self.min_gain_db > self.max_gain_db {
            return Err(format!(
                "gains must satisfy min_gain_db {} <= max_gain_db {} <= 0",
                self.min_gain_db, self.max_gain_db
            ));
        }
        let hz = MIN_CUTOFF_HZ..=MAX_CUTOFF_HZ;
        if !hz.contains(&self.open_cutoff_hz)
            || !hz.contains(&self.min_cutoff_hz)
            || self.min_cutoff_hz > self.open_cutoff_hz
        {
            return Err(format!(
                "cutoffs must satisfy {MIN_CUTOFF_HZ} <= min_cutoff_hz {} <= open_cutoff_hz {} <= {MAX_CUTOFF_HZ}",
                self.min_cutoff_hz, self.open_cutoff_hz
            ));
        }
        if self.muffle_db_per_octave <= 0.0 {
            return Err(format!(
                "muffle_db_per_octave {} must be > 0",
                self.muffle_db_per_octave
            ));
        }
        if !(0.0..=90.0).contains(&self.elevation_deg) {
            return Err(format!(
                "elevation_deg {} outside [0, 90]",
                self.elevation_deg
            ));
        }
        Ok(())
    }

    /// The voice gain of a cue received at `level_db`, dB.
    pub fn gain_db(&self, level_db: i16, is_self: bool) -> f32 {
        let reference = if is_self {
            self.self_reference_level_db
        } else {
            self.reference_level_db
        };
        ((f32::from(level_db) - reference) * self.level_slope)
            .clamp(self.min_gain_db, self.max_gain_db)
    }

    /// The low-pass cutoff of a cue muffled by `muffle_db`, Hz.
    pub fn cutoff_hz(&self, muffle_db: i16) -> f32 {
        let octaves = f32::from(muffle_db.max(0)) / self.muffle_db_per_octave;
        (self.open_cutoff_hz * (-octaves).exp2()).clamp(self.min_cutoff_hz, self.open_cutoff_hz)
    }
}

/// Where a sound at compass bearing `bearing_deg` seems to come from for a
/// listener facing `heading_deg` (compass), as a unit offset in the HRTF's
/// frame: x right, y up, −z ahead. `above` / `below` tilt it by
/// `elevation_deg`.
pub fn hrtf_direction(
    bearing_deg: f32,
    heading_deg: f32,
    elevation: Elevation,
    elevation_deg: f32,
) -> Vec3 {
    let rel = (bearing_deg - heading_deg).to_radians();
    let tilt = match elevation {
        Elevation::Above => elevation_deg,
        Elevation::Level => 0.0,
        Elevation::Below => -elevation_deg,
    }
    .to_radians();
    let (h, y) = (tilt.cos(), tilt.sin());
    Vec3::new(rel.sin() * h, y, -rel.cos() * h)
}

/// The sub's machinery, heard as self cues: P5-02's hull foley plays these
/// from the vessel state, so a cue gets no voice of its own (no double play).
pub fn is_hull_foley(signature_id: &str) -> bool {
    matches!(
        signature_kind(signature_id),
        Some(
            EmissionKind::Scrubber
                | EmissionKind::HeaterTick
                | EmissionKind::Thrusters
                | EmissionKind::Cavitation
                | EmissionKind::Pump
                | EmissionKind::VentHiss
                | EmissionKind::Flood
                | EmissionKind::Manipulator
                | EmissionKind::HullCreak
        )
    )
}

/// A placeholder for a signature with none of its own yet (until P5-05's
/// signature sheet): a thunk, a scrape or a click by band.
pub fn fallback_sound(band: Band) -> Sound {
    match band {
        Band::Low => Sound::ClatterLaunch,
        Band::Mid => Sound::LatcherScrape,
        Band::High => Sound::ClatterClick,
    }
}

/// The sound of a cue: its placeholder, or the band's fallback.
pub fn cue_sound(cue: &HeardCue) -> Sound {
    Sound::for_signature(cue.signature_id).unwrap_or_else(|| fallback_sound(cue.band))
}

/// Whether a cue's sound goes on (loops until the cue ends) rather than
/// playing once. Unknown signatures play once.
pub fn cue_loops(cue: &HeardCue) -> bool {
    signature_kind(cue.signature_id).is_some_and(EmissionKind::is_continuous)
}

/// One cue as a voice. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CueVoice {
    /// The cue it voices.
    pub cue_id: u64,
    /// What plays.
    pub sound: Sound,
    /// Hull (self, dry) or hydrophone (world, HRTF).
    pub bus: BusKind,
    /// Its level, dB.
    pub gain_db: f32,
    /// Its low-pass cutoff, Hz (hydrophone voices).
    pub cutoff_hz: f32,
    /// Unit offset for the HRTF (hydrophone voices); `None` plays dry.
    pub direction: Option<Vec3>,
    /// The fixed tick it starts on (the cue's arrival).
    pub start_tick: u64,
    /// Loops until the cue ends (else plays once).
    pub looping: bool,
}

impl CueVoice {
    /// The voice of `cue` for a listener facing `heading_deg`, or `None`
    /// for hull foley ([`is_hull_foley`]).
    pub fn of(cue: &HeardCue, heading_deg: f32, tuning: &CueAudioTuning) -> Option<Self> {
        if cue.is_self && is_hull_foley(cue.signature_id) {
            return None;
        }
        let (bus, direction) = match (cue.is_self, cue.bearing_deg) {
            (false, Some(b)) => (
                BusKind::Hydrophone,
                Some(hrtf_direction(
                    f32::from(b),
                    heading_deg,
                    cue.elevation,
                    tuning.elevation_deg,
                )),
            ),
            // A world cue always has a bearing; without one, straight ahead.
            (false, None) => (BusKind::Hydrophone, Some(Vec3::NEG_Z)),
            (true, _) => (BusKind::Hull, None),
        };
        Some(Self {
            cue_id: cue.id,
            sound: cue_sound(cue),
            bus,
            gain_db: tuning.gain_db(cue.level_db, cue.is_self),
            cutoff_hz: tuning.cutoff_hz(cue.muffle_db),
            direction,
            start_tick: cue.onset_tick,
            looping: cue_loops(cue),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_cue_audio_ron_parses_as_default() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/tuning/cue_audio.ron"
        );
        let text = std::fs::read_to_string(path).expect("cue_audio.ron");
        let t: CueAudioTuning = ron::from_str(&text).expect("parses");
        assert_eq!(t, CueAudioTuning::default());
        assert_eq!(t.validate(), Ok(()));
    }

    #[test]
    fn validate_rejects_bad_values() {
        let ok = CueAudioTuning::default();
        for bad in [
            CueAudioTuning {
                level_slope: 0.0,
                ..ok.clone()
            },
            CueAudioTuning {
                max_gain_db: 3.0,
                ..ok.clone()
            },
            CueAudioTuning {
                min_gain_db: -3.0,
                max_gain_db: -6.0,
                ..ok.clone()
            },
            CueAudioTuning {
                min_cutoff_hz: 10.0,
                ..ok.clone()
            },
            CueAudioTuning {
                min_cutoff_hz: 5000.0,
                open_cutoff_hz: 4000.0,
                ..ok.clone()
            },
            CueAudioTuning {
                muffle_db_per_octave: 0.0,
                ..ok.clone()
            },
            CueAudioTuning {
                elevation_deg: 91.0,
                ..ok.clone()
            },
            CueAudioTuning {
                reference_level_db: f32::NAN,
                ..ok.clone()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn every_placeholder_signature_keeps_its_sound_and_unknown_ones_fall_back() {
        for band in [Band::Low, Band::Mid, Band::High] {
            assert_eq!(fallback_sound(band).bus(), BusKind::Hydrophone);
        }
        assert_ne!(fallback_sound(Band::Low), fallback_sound(Band::High));
    }
}
