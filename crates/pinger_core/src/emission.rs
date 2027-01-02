//! Sound events: every sound in the world is an [`Emission`] (ADR 0006).
//!
//! One stream of emissions feeds three consumers: the wave simulation (the
//! in-slice ones), the audio engine (hydrophone bus) and the acoustic ledger
//! (`pinger_acoustics::ledger`, P3-01) that decides which creatures hear what,
//! and when. An emission records the **true origin**; whoever hears it gets
//! an estimate (P3-03).
//!
//! # Units and conventions
//! * `pos` is a [`TrenchPos`]: `x` east, `y` north, `z` **depth, positive
//!   down**, metres.
//! * `t` is simulation time in seconds (fixed-tick time, never the wall
//!   clock) at which the sound starts.
//! * `source_level_db` is a nominal source level in dB at 1 m (game scale,
//!   "dB re 1 µPa at 1 m" in spirit). Ranges and audibility are worked out by
//!   the ledger from this level in dB and distances in metres, never in
//!   seconds (ADR 0004: the sound speed is a playtest dial).
//! * `duration_s` is how long the sound lasts at its source. It is a property
//!   of the emitter, independent of the sound speed.
//! * [`Cone`] headings are **compass radians**: `0` = north (`+y`),
//!   clockwise positive (`π/2` = east, `+x`), the same convention as the
//!   vessel heading. The axis is `(sin h, cos h)` in `(x, y)`.
//!
//! # Continuous and impulsive sources
//! Continuous sources (scrubber hum, thrusters, pumps, ...) are reported as
//! one emission per running source per fixed tick, with `duration_s` equal
//! to the tick length. Impulses (pings, blows, impacts, creaks, ...) are one
//! emission on the tick they happen, with their own duration. See
//! [`EmissionKind::is_continuous`].

use std::f32::consts::PI;

use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::coords::TrenchPos;
use crate::hash::StableHasher;

/// The two ping types (GDD section 4 had a third, the long-range omni Pulse;
/// dropped by Q258), shared by the acoustics crate (which
/// re-exports it as `pinger_acoustics::waveform::PingKind`), the vessel noise
/// model and the game crate. The agent protocol has a wire twin with the same
/// variants; the game crate maps one onto the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PingKind {
    /// Short-range, quiet, omnidirectional.
    Tick,
    /// Forward cone (end-fire array along the heading).
    Sweep,
}

impl PingKind {
    /// Every kind, in declaration order.
    pub const ALL: [PingKind; 2] = [PingKind::Tick, PingKind::Sweep];
}

/// Coarse frequency band of a sound.
///
/// The ledger can charge band-dependent absorption and masking, and the audio
/// engine picks a bus/filter from it. Rough meaning: `Low` hums, thuds and
/// groans; `Mid` whines and rushing water; `High` clicks, hisses and
/// crackle. The pings follow their wavelengths: Tick (shortest) `High`,
/// Sweep `Mid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Band {
    /// Hums, thuds, groans; carries furthest.
    Low,
    /// Whines, rushing water.
    Mid,
    /// Clicks, hisses, crackle; absorbed fastest.
    High,
}

/// What made a sound.
///
/// The variants are ordered (`Ord`) so a list of emissions can be sorted into
/// a stable order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EmissionKind {
    /// CO2 scrubber hum (continuous).
    Scrubber,
    /// Main propulsion and yaw thrusters (continuous, scales with throttle).
    Thrusters,
    /// Propeller cavitation crackle on top of the thrusters (continuous).
    Cavitation,
    /// Ballast pumps thrumming while they move water (continuous).
    Pump,
    /// Air venting into the tanks during a ballast blow (impulse).
    VentHiss,
    /// Water rushing in through the flood valves (impulse).
    Flood,
    /// The manipulator arm deploying (impulse). Not made by the game since
    /// P6-02: the working arm's sound is [`EmissionKind::ManipulatorWhine`].
    /// Kept so codes and recordings stay stable.
    Manipulator,
    /// Hull groan under pressure below the rated depth (impulse).
    HullCreak,
    /// Hull striking rock (impulse).
    Impact,
    /// An active sonar ping (impulse).
    Ping(PingKind),
    /// An attached Latcher's claws rasping on the hull (continuous; a
    /// creature's sound, P3-05). Its origin is on the sub's hull, but it is
    /// **not** one of the sub's own sounds ([`EmissionKind::is_creature`]).
    LatcherScrape,
    /// The Listener's presence: the low wash of its body moving through the
    /// water (continuous, Low band, louder the faster it goes; silent at
    /// rest). A creature's sound (P3-12, open question Q60).
    ListenerPresence,
    /// A clatter charge's click (P3-07, open question Q68): a sharp,
    /// ping-like impulse from a decoy the sub released, wherever it lies.
    /// **Never** one of the sub's own sounds ([`EmissionKind::is_foreign`]),
    /// even within a hull length, and never a ping: it does not light the
    /// scope.
    ClatterClick,
    /// The thunk of a clatter charge leaving its launcher (P3-07, open
    /// question Q69): a small impulse at the sub, one of its own sounds.
    ClatterLaunch,
    /// An acoustic recorder's locator beacon (P6-02, open question Q122): a
    /// faint click repeated every few seconds from a recorder still waiting
    /// on the trench floor. A periodic impulse
    /// ([`EmissionKind::is_periodic`]), never one of the sub's own sounds.
    RecorderBeacon,
    /// The extraction buoy's homing beacon (P6-02, Q122): louder and slower
    /// than a recorder's, periodic, never one of the sub's own sounds.
    BuoyBeacon,
    /// The manipulator arm whining while it works (P6-02, open question
    /// Q123): continuous, one of the sub's own sounds.
    ManipulatorWhine,
    /// A Chatterer swarm's clicking (P6-12, open question Q210): a burst of
    /// small crustacean clicks repeated every second or so while the swarm
    /// grazes, from wherever it is. A creature's sound and a periodic
    /// impulse ([`EmissionKind::is_periodic`]): the hydrophone hears one
    /// ongoing cue while it keeps clicking. The Listener's prey.
    ChattererClick,
    /// The Listener catching prey (P6-12, Q213): a crunch and a burst of
    /// panicked clicks where it struck a swarm. A creature's sound (an
    /// impulse): it tells the pilot where the Listener is feeding.
    ListenerKill,
    /// The Listener's warning call (open question Q240): a run of slow,
    /// hollow knocks it repeats every few seconds while it is wary of the
    /// sub after a strike. A creature's sound and a periodic impulse: the
    /// hydrophone hears one ongoing cue for as long as the warning lasts.
    ListenerWarning,
    /// The drone that brings the spare bottle of air (Q326): its motor on the
    /// way, loud, and its idle while it waits. A continuous source, never one
    /// of the sub's own sounds.
    AirDrone,
    /// A Siltback rising out of the silt (Q356): sediment pouring off its
    /// back (continuous, Low band; silent while it lies or holds on). A
    /// creature's sound.
    SiltbackRush,
}

impl EmissionKind {
    /// Whether this kind is a continuous source, reported once per fixed tick
    /// while it runs (with `duration_s` = the tick length). Everything else is
    /// an impulse, reported once.
    pub fn is_continuous(self) -> bool {
        matches!(
            self,
            Self::Scrubber
                | Self::Thrusters
                | Self::Cavitation
                | Self::Pump
                | Self::LatcherScrape
                | Self::ListenerPresence
                | Self::ManipulatorWhine
                | Self::AirDrone
                | Self::SiltbackRush
        )
    }

    /// Whether this kind is a **periodic** impulse train: one impulse every
    /// few seconds (the beacons, P6-02, from a fixed place; a Chatterer
    /// swarm's clicking, P6-12, from wherever it grazes). Each pulse is an
    /// ordinary impulse for the ledger and for creatures; the sub's
    /// hydrophone coalesces the pulses into one ongoing cue.
    pub fn is_periodic(self) -> bool {
        matches!(
            self,
            Self::RecorderBeacon | Self::BuoyBeacon | Self::ChattererClick | Self::ListenerWarning
        )
    }

    /// Whether a creature makes this sound (everything else is the sub's).
    /// Emissions carry no source id: a sound that starts at the sub's hull
    /// is the sub's own unless its kind is a creature's (the hydrophone's
    /// `self` test, P3-10, and an attached Latcher's scrape, P3-05).
    pub fn is_creature(self) -> bool {
        matches!(
            self,
            Self::LatcherScrape
                | Self::ListenerPresence
                | Self::ChattererClick
                | Self::ListenerKill
                | Self::ListenerWarning
                | Self::SiltbackRush
        )
    }

    /// Whether this kind is never one of the sub's own sounds, wherever it
    /// starts: a creature's ([`is_creature`](Self::is_creature)), a
    /// released device's (a clatter charge's click, P3-07) or a beacon's
    /// (P6-02). The hydrophone's `self` test leaves these out even within a
    /// hull length.
    pub fn is_foreign(self) -> bool {
        self.is_creature()
            || matches!(
                self,
                Self::ClatterClick | Self::RecorderBeacon | Self::BuoyBeacon | Self::AirDrone
            )
    }

    /// The ping kind, if this is a ping.
    pub fn ping(self) -> Option<PingKind> {
        match self {
            Self::Ping(kind) => Some(kind),
            _ => None,
        }
    }

    /// A stable small integer per kind (for checksums).
    fn code(self) -> u8 {
        match self {
            // 1 was the heater (dropped by Q333); the ids after it keep theirs.
            Self::Scrubber => 0,
            Self::Thrusters => 2,
            Self::Cavitation => 3,
            Self::Pump => 4,
            Self::VentHiss => 5,
            Self::Flood => 6,
            Self::Manipulator => 7,
            Self::HullCreak => 8,
            Self::Impact => 9,
            Self::Ping(PingKind::Tick) => 10,
            Self::Ping(PingKind::Sweep) => 11,
            // 12 was the Pulse (dropped by Q258); the ids after it keep theirs.
            Self::LatcherScrape => 13,
            Self::ListenerPresence => 14,
            Self::ClatterClick => 15,
            Self::ClatterLaunch => 16,
            Self::RecorderBeacon => 17,
            Self::BuoyBeacon => 18,
            Self::ManipulatorWhine => 19,
            Self::ChattererClick => 20,
            Self::ListenerKill => 21,
            Self::ListenerWarning => 22,
            Self::AirDrone => 23,
            Self::SiltbackRush => 24,
        }
    }
}

/// A horizontal directivity cone: full level within `half_angle` of the
/// axis, and the ledger applies its cone gain outside it (P3-01).
///
/// Horizontal only (the game is 2.5D): the bearing from the source to a
/// listener is taken in the `(x, y)` plane and depth is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cone {
    /// Axis as a compass heading, radians, `[0, 2π)`: `0` = north (`+y`),
    /// clockwise positive (`π/2` = east).
    pub heading: f32,
    /// Half-angle of the main lobe, radians, `(0, π]`.
    pub half_angle: f32,
}

impl Cone {
    /// A cone along compass `heading` (radians, wrapped into `[0, 2π)`).
    pub fn new(heading: f32, half_angle: f32) -> Self {
        Self {
            heading: heading.rem_euclid(std::f32::consts::TAU),
            half_angle,
        }
    }

    /// Unit axis `(x east, y north)`.
    pub fn axis(&self) -> Vec2 {
        let (s, c) = self.heading.sin_cos();
        Vec2::new(s, c)
    }

    /// Angle in radians, `[0, π]`, between the axis and the horizontal
    /// direction `dir` (`(x, y)`, any length). A zero `dir` counts as on-axis.
    pub fn off_axis(&self, dir: Vec2) -> f32 {
        if dir.length_squared() == 0.0 {
            return 0.0;
        }
        self.axis().angle_to(dir).abs().min(PI)
    }

    /// Whether `dir` (`(x, y)`) lies inside the cone (edge included).
    pub fn contains(&self, dir: Vec2) -> bool {
        self.off_axis(dir) <= self.half_angle
    }
}

/// One sound (ADR 0006). See the [module docs](self) for units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Emission {
    /// What made it.
    pub kind: EmissionKind,
    /// True origin, metres (`z` depth, positive down).
    pub pos: TrenchPos,
    /// Simulation time the sound starts, seconds.
    pub t: f64,
    /// Source level, dB at 1 m.
    pub source_level_db: f32,
    /// Coarse frequency band.
    pub band: Band,
    /// How long it lasts at the source, seconds.
    pub duration_s: f32,
    /// Directional emitters (the Sweep) carry their cone; `None` = omni.
    pub directivity: Option<Cone>,
}

impl Emission {
    /// Feed every field into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write(&[self.kind.code(), self.band as u8])
            .write_f32s(&[self.pos.x, self.pos.y, self.pos.z])
            .write_u64(self.t.to_bits())
            .write_f32(self.source_level_db)
            .write_f32(self.duration_s);
        match self.directivity {
            Some(cone) => h
                .write_bool(true)
                .write_f32s(&[cone.heading, cone.half_angle]),
            None => h.write_bool(false),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_abs_diff_eq;
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

    fn sample() -> Emission {
        Emission {
            kind: EmissionKind::Ping(PingKind::Sweep),
            pos: TrenchPos::new(12.5, -3.0, 3120.25),
            t: 17.25,
            source_level_db: 170.0,
            band: Band::Mid,
            duration_s: 0.1,
            directivity: Some(Cone::new(FRAC_PI_2, FRAC_PI_4)),
        }
    }

    #[test]
    fn ron_round_trip() {
        for e in [
            sample(),
            Emission {
                kind: EmissionKind::Scrubber,
                directivity: None,
                band: Band::Low,
                ..sample()
            },
        ] {
            let text = ron::to_string(&e).expect("serialise");
            let back: Emission = ron::from_str(&text).expect("parse");
            assert_eq!(back, e);
        }
    }

    #[test]
    fn every_kind_and_band_round_trips() {
        let mut kinds = vec![
            EmissionKind::Scrubber,
            EmissionKind::Thrusters,
            EmissionKind::Cavitation,
            EmissionKind::Pump,
            EmissionKind::VentHiss,
            EmissionKind::Flood,
            EmissionKind::Manipulator,
            EmissionKind::HullCreak,
            EmissionKind::Impact,
            EmissionKind::LatcherScrape,
            EmissionKind::ListenerPresence,
            EmissionKind::ClatterClick,
            EmissionKind::ClatterLaunch,
            EmissionKind::RecorderBeacon,
            EmissionKind::BuoyBeacon,
            EmissionKind::ManipulatorWhine,
            EmissionKind::ChattererClick,
            EmissionKind::ListenerKill,
            EmissionKind::ListenerWarning,
            EmissionKind::AirDrone,
            EmissionKind::SiltbackRush,
        ];
        kinds.extend(PingKind::ALL.map(EmissionKind::Ping));
        let mut codes: Vec<u8> = kinds.iter().map(|k| k.code()).collect();
        codes.dedup();
        assert_eq!(codes.len(), kinds.len(), "codes are unique");
        for k in kinds {
            let back: EmissionKind = ron::from_str(&ron::to_string(&k).expect("ser")).expect("de");
            assert_eq!(back, k);
            assert_eq!(k.ping().is_some(), matches!(k, EmissionKind::Ping(_)));
        }
        for b in [Band::Low, Band::Mid, Band::High] {
            let back: Band = ron::from_str(&ron::to_string(&b).expect("ser")).expect("de");
            assert_eq!(back, b);
        }
    }

    #[test]
    fn continuous_kinds() {
        assert!(EmissionKind::Scrubber.is_continuous());
        assert!(EmissionKind::Cavitation.is_continuous());
        assert!(EmissionKind::Pump.is_continuous());
        assert!(!EmissionKind::VentHiss.is_continuous());
        assert!(!EmissionKind::Impact.is_continuous());
        assert!(!EmissionKind::Ping(PingKind::Tick).is_continuous());
        assert!(EmissionKind::LatcherScrape.is_continuous());
        assert!(EmissionKind::LatcherScrape.is_creature());
        assert!(EmissionKind::ListenerPresence.is_continuous());
        assert!(EmissionKind::ListenerPresence.is_creature());
        assert!(EmissionKind::SiltbackRush.is_continuous());
        assert!(EmissionKind::SiltbackRush.is_creature());
        assert!(!EmissionKind::Thrusters.is_creature());
        assert!(!EmissionKind::Impact.is_creature());
        assert!(!EmissionKind::ClatterClick.is_continuous());
        assert!(!EmissionKind::ClatterClick.is_creature());
        assert!(EmissionKind::ClatterClick.is_foreign());
        assert!(EmissionKind::LatcherScrape.is_foreign());
        assert!(!EmissionKind::ClatterLaunch.is_foreign());
        assert!(!EmissionKind::ClatterLaunch.is_continuous());
        assert_eq!(EmissionKind::ClatterClick.ping(), None);
        for beacon in [EmissionKind::RecorderBeacon, EmissionKind::BuoyBeacon] {
            assert!(beacon.is_periodic() && beacon.is_foreign());
            assert!(!beacon.is_continuous() && !beacon.is_creature());
        }
        assert!(EmissionKind::ManipulatorWhine.is_continuous());
        assert!(!EmissionKind::ManipulatorWhine.is_foreign());
        assert!(!EmissionKind::ManipulatorWhine.is_periodic());
        let drone = EmissionKind::AirDrone;
        assert!(drone.is_continuous() && drone.is_foreign());
        assert!(!drone.is_periodic() && !drone.is_creature());
        let click = EmissionKind::ChattererClick;
        assert!(click.is_periodic() && click.is_creature() && click.is_foreign());
        assert!(!click.is_continuous());
        let kill = EmissionKind::ListenerKill;
        assert!(kill.is_creature() && !kill.is_continuous() && !kill.is_periodic());
        let warning = EmissionKind::ListenerWarning;
        assert!(warning.is_creature() && warning.is_periodic() && !warning.is_continuous());
    }

    #[test]
    fn cone_uses_compass_convention() {
        let east = Cone::new(FRAC_PI_2, FRAC_PI_4);
        assert_abs_diff_eq!(east.axis().x, 1.0, epsilon = 1e-6);
        assert_abs_diff_eq!(east.axis().y, 0.0, epsilon = 1e-6);
        assert!(east.contains(Vec2::new(1.0, 0.0)));
        assert!(east.contains(Vec2::new(1.0, 0.9)));
        assert!(!east.contains(Vec2::new(1.0, 1.1)));
        assert!(!east.contains(Vec2::new(-1.0, 0.0)));
        assert_abs_diff_eq!(east.off_axis(Vec2::new(-1.0, 0.0)), PI, epsilon = 1e-6);
        assert_eq!(east.off_axis(Vec2::ZERO), 0.0);
        let north = Cone::new(-std::f32::consts::TAU, 0.1);
        assert_eq!(north.heading, 0.0);
        assert!(north.contains(Vec2::new(0.0, 5.0)));
    }

    #[test]
    fn hash_sees_every_field() {
        let base = sample();
        let hash = |e: &Emission| {
            let mut h = StableHasher::new();
            e.hash_into(&mut h);
            h.finish()
        };
        let variants = [
            Emission {
                kind: EmissionKind::Ping(PingKind::Tick),
                ..base
            },
            Emission {
                pos: TrenchPos::new(12.5, -3.0, 3120.5),
                ..base
            },
            Emission { t: 17.5, ..base },
            Emission {
                source_level_db: 171.0,
                ..base
            },
            Emission {
                band: Band::High,
                ..base
            },
            Emission {
                duration_s: 0.2,
                ..base
            },
            Emission {
                directivity: None,
                ..base
            },
            Emission {
                directivity: Some(Cone::new(FRAC_PI_2, 0.5)),
                ..base
            },
        ];
        let h0 = hash(&base);
        assert_eq!(h0, hash(&sample()));
        for v in variants {
            assert_ne!(hash(&v), h0, "{v:?}");
        }
    }
}
