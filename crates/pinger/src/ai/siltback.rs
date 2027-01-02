//! The Siltback (Q356): a broad, flat ambusher that lies on a silt bed and
//! looks like more of it, until a sub runs its machinery close above.
//!
//! Its brain is the shared FSM (`pinger_fauna::CreatureBrain`) with the
//! `siltback` section of `fauna.ron`: no patrol, `ContactMode::Attach` like
//! the [Latcher](super::latcher), but it hears hull vibration only from close
//! by (25 m) and comes up much faster. The generic runtime ([`super`]) moves
//! it; this module holds what is Siltback-only, in [`SiltbackTuning`]
//! (`creatures.ron`):
//!
//! * **Lying** ([`lies_still`]): slower than `rush_min_mps`, with the floor
//!   right under it. It makes no sound, and on the scope it is **silt**: solid
//!   [`MaterialId::Silt`] cells ([`LYING_CELL`]), a wall to the wave that
//!   returns a quarter of what rock does, like any mound of the bed. That
//!   is the whole tell: a dim lump over silt may be the bed or may not.
//! * **Rising**: a low rush of pouring sediment
//!   ([`EmissionKind::SiltbackRush`], [`rush`]) for as long as it swims, heard
//!   as the cue `siltback.rush`, with a bearing. On the scope it is flesh,
//!   in the contact colour.
//! * **Holding on**: it scrapes like a Latcher ([`super::latcher::scrape`]) and
//!   takes `drain_hull_pct_s` of the hull ([`drain_hull`]). It is got rid of
//!   like a Latcher ([`super::latcher::detach_check`]: dark and still, or a hard
//!   scrape along rock), and it also lets go of a hull that stays loud, after
//!   `attack_hold_s` (`fauna.ron`).
//! * **After**: one grip and it goes home ([`mind_the_bed`]). It hears
//!   nothing on the way, and cannot take hold again before it lies on its bed
//!   and `regrip_after_s` are over, the time the sub has to get away. It also
//!   turns back from a chase that leads more than `leash_m` from its bed: it is
//!   an ambusher, and a sub that keeps going leaves it behind.
//!
//! Sector generation puts one on a silt bed beside a recorder from the second
//! dive on (`procgen.ron`, `placement.siltbacks`).

use bevy::prelude::*;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{
    Band, Cell, CellCoord, DensityField, Emission, EmissionKind, MaterialId, TrenchPos,
};
use pinger_trench::window::CellRect;
use serde::{Deserialize, Serialize};

use super::CreatureTuning;
use super::creature::{BodyTuning, Creature, Species};
use super::listener_body::{ABSORBER_CELL, EchoTuning, Footprint};
use crate::tuning::Tuned;
use crate::vessel::{DiveEnded, Vessel};

/// A cell of a Siltback lying still: silt, solid to the wave.
pub const LYING_CELL: Cell = Cell {
    material: MaterialId::Silt as u8,
    density: 255,
};

/// The Siltback's body and rules (`creatures.ron`, `siltback`). See the
/// [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SiltbackTuning {
    /// Its body.
    pub body: BodyTuning,
    /// Source level of the rush while it swims, dB at 1 m.
    pub rush_level_db: f32,
    /// The rush's band.
    pub rush_band: Band,
    /// It rushes, and shows as flesh, from this speed, m/s (> 0).
    pub rush_min_mps: f32,
    /// Hull it takes each second it holds on, percent of a full hull (>= 0).
    pub drain_hull_pct_s: f32,
    /// After letting go it cannot take hold again for this long, seconds
    /// (>= 0).
    pub regrip_after_s: f32,
    /// It follows a sub no further than this from its bed, metres (>= 0).
    pub leash_m: f32,
}

/// It is home within this of its bed, metres.
const HOME_M: f32 = 2.0;

impl Default for SiltbackTuning {
    fn default() -> Self {
        Self {
            body: BodyTuning {
                radius_m: 2.0,
                half_height_m: Some(1.0),
                accel_mps2: 2.0,
                contact_gap_m: 1.2,
            },
            rush_level_db: 120.0,
            rush_band: Band::Low,
            rush_min_mps: 0.5,
            drain_hull_pct_s: 0.4,
            regrip_after_s: 45.0,
            leash_m: 30.0,
        }
    }
}

impl SiltbackTuning {
    /// Reject values the Siltback cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        self.body.validate().map_err(|e| format!("body: {e}"))?;
        if !self.rush_level_db.is_finite() {
            return Err(format!(
                "rush_level_db {} must be finite",
                self.rush_level_db
            ));
        }
        for (name, v) in [
            ("rush_min_mps", self.rush_min_mps),
            ("drain_hull_pct_s", self.drain_hull_pct_s),
            ("regrip_after_s", self.regrip_after_s),
            ("leash_m", self.leash_m),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{name} {v} must be finite and >= 0"));
            }
        }
        if self.rush_min_mps <= 0.0 {
            return Err("rush_min_mps must be > 0".into());
        }
        Ok(())
    }
}

/// Send `c` home when it has strayed past its leash, and let it listen again
/// once it lies there and may take hold again.
pub fn mind_the_bed(c: &mut Creature, t: &SiltbackTuning) {
    if c.attached.is_some() {
        return;
    }
    let home = c.brain.memory().territory.home;
    let off = Vec3::new(
        c.body.pos.x - home.x,
        c.body.pos.y - home.y,
        c.body.pos.z - home.z,
    )
    .length();
    if off > t.leash_m {
        c.going_home = true;
    } else if c.going_home && off <= HOME_M && c.regrip_s <= 0.0 {
        c.going_home = false;
    }
}

/// The rush of a Siltback at `pos` swimming at `speed_mps` on tick `tick`
/// (1-based): one tick of a continuous source, or `None` below
/// `rush_min_mps`.
pub fn rush(pos: TrenchPos, speed_mps: f32, tick: u64, t: &SiltbackTuning) -> Option<Emission> {
    (speed_mps >= t.rush_min_mps).then(|| Emission {
        kind: EmissionKind::SiltbackRush,
        pos,
        t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
        source_level_db: t.rush_level_db,
        band: t.rush_band,
        duration_s: (1.0 / FIXED_TICK_HZ) as f32,
        directivity: None,
    })
}

/// Whether Siltback `c` lies on the floor of `field` like a piece of it: free,
/// slower than its rush, and rock or silt within `floor_gap_m` under its belly.
pub fn lies_still(
    c: &Creature,
    field: &dyn DensityField,
    floor_gap_m: f32,
    t: &SiltbackTuning,
) -> bool {
    let under = c.body.pos.z + t.body.extent().vertical_m + floor_gap_m;
    c.attached.is_none()
        && c.body.speed() < t.rush_min_mps
        && field.is_solid(TrenchPos::new(c.body.pos.x, c.body.pos.y, under))
}

/// The body cells of the Siltbacks within the echo band of the slice at
/// `depth` (`listener_body.ron`, `echoes`), in id order: [`LYING_CELL`]s or
/// flesh. None while it holds on to the hull, and none within
/// `siltback_hull_clear_m` of `sub`: the sub's pings start there, and solid cells
/// would stop them dead.
pub fn marks<'a>(
    depth: f32,
    sub: Option<Vec2>,
    field: &dyn DensityField,
    echoes: &EchoTuning,
    t: &SiltbackTuning,
    creatures: impl Iterator<Item = &'a Creature>,
) -> Vec<(CellCoord, Cell)> {
    if echoes.siltback_length_m <= 0.0 || echoes.siltback_width_m <= 0.0 {
        return Vec::new();
    }
    let mut all: Vec<&Creature> = creatures
        .filter(|c| {
            c.species == Species::Siltback
                && c.attached.is_none()
                && (c.body.pos.z - depth).abs() <= echoes.band_m
        })
        .collect();
    all.sort_by_key(|c| c.id);
    let clear =
        |at: &CellCoord| sub.is_none_or(|s| at.center().distance(s) > echoes.siltback_hull_clear_m);
    let mut out = Vec::new();
    for c in all {
        let cell = if lies_still(c, field, echoes.siltback_floor_gap_m, t) {
            LYING_CELL
        } else {
            ABSORBER_CELL
        };
        out.extend(
            outline(c, echoes)
                .into_iter()
                .filter(clear)
                .map(|at| (at, cell)),
        );
    }
    out
}

/// The cells of its outline, an ellipse along its heading (row-major).
fn outline(c: &Creature, echoes: &EchoTuning) -> Vec<CellCoord> {
    let (s, co) = c.body.heading.sin_cos();
    let fp = Footprint {
        centre: Vec2::new(c.body.pos.x, c.body.pos.y),
        axis: Vec2::new(s, co),
        semi_major: 0.5 * echoes.siltback_length_m,
        semi_minor: 0.5 * echoes.siltback_width_m,
    };
    let home = CellCoord::from_world(fp.centre);
    let r = fp.half_extents().max_element().ceil() as i32 + 1;
    let side = (2 * r + 1) as u32;
    fp.cells(CellRect::new(
        CellCoord::new(home.0.x - r, home.0.y - r),
        side,
        side,
    ))
}

/// `FixedUpdate` ([`AiSystems::Think`](super::AiSystems::Think), after the
/// brains): every Siltback holding on takes its share of the hull. A hull at
/// 0 % ends the dive on the vessel's next step, as a bite does. Nothing once
/// the dive has ended.
pub fn drain_hull(
    tuning: Res<Tuned<CreatureTuning>>,
    ended: Option<Res<DiveEnded>>,
    creatures: Query<&Creature>,
    mut subs: Query<&mut Vessel>,
) {
    if ended.is_some() {
        return;
    }
    let holding = creatures
        .iter()
        .filter(|c| c.species == Species::Siltback && c.attached.is_some())
        .count();
    if holding == 0 {
        return;
    }
    let lost = holding as f64 * f64::from(tuning.siltback.drain_hull_pct_s) / FIXED_TICK_HZ;
    for mut sub in &mut subs {
        sub.resources.hull_pct = (sub.resources.hull_pct - lost).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::creature::{Attachment, CreatureId};
    use pinger_fauna::{CreatureBrain, Territory};

    /// Silt from 3100 m down.
    struct Bed;

    impl DensityField for Bed {
        fn density(&self, p: TrenchPos) -> f32 {
            if p.z >= 3100.0 { 1.0 } else { 0.0 }
        }

        fn gradient(&self, _: TrenchPos) -> Vec3 {
            Vec3::Z
        }
    }

    fn siltback(z: f32, speed: f32) -> Creature {
        let at = TrenchPos::new(50.5, 50.5, z);
        let brain = CreatureBrain::new(Territory {
            home: at,
            patrol: Vec::new(),
        });
        let mut c = Creature::new(CreatureId(3), Species::Siltback, at, brain);
        c.body.vel = Vec3::new(speed, 0.0, 0.0);
        c
    }

    fn cells(c: &Creature, depth: f32, sub: Option<Vec2>) -> Vec<(CellCoord, Cell)> {
        marks(
            depth,
            sub,
            &Bed,
            &EchoTuning::default(),
            &SiltbackTuning::default(),
            std::iter::once(c),
        )
    }

    #[test]
    fn lying_it_is_silt_and_risen_it_is_flesh() {
        let lying = cells(&siltback(3098.9, 0.0), 3096.0, None);
        assert!((12..=24).contains(&lying.len()), "{} cells", lying.len());
        assert!(lying.iter().all(|(_, c)| *c == LYING_CELL));
        assert_eq!(LYING_CELL.material_id(), Some(MaterialId::Silt));
        // Moving, or off the bed: flesh, which the wave passes into.
        for c in [siltback(3098.9, 1.0), siltback(3090.0, 0.0)] {
            let risen = cells(&c, 3094.0, None);
            assert_eq!(risen.len(), lying.len());
            assert!(risen.iter().all(|(_, c)| *c == ABSORBER_CELL));
        }
    }

    #[test]
    fn it_shows_in_the_band_and_never_over_the_hull() {
        let c = siltback(3098.9, 0.0);
        assert!(cells(&c, 3093.0, None).is_empty(), "5.9 m above it");
        let sub = Vec2::new(52.5, 50.5);
        let near = cells(&c, 3096.0, Some(sub));
        assert!(!near.is_empty());
        assert!(near.iter().all(|(at, _)| at.center().distance(sub) > 3.0));
        // Holding on, it is on the sub.
        let mut held = siltback(3098.9, 0.0);
        held.attached = Some(Attachment {
            offset: Vec3::Z,
            still_dark_s: 0.0,
        });
        assert!(cells(&held, 3096.0, None).is_empty());
    }

    #[test]
    fn it_is_silent_until_it_swims() {
        let t = SiltbackTuning::default();
        let at = TrenchPos::new(1.0, 2.0, 3.0);
        assert!(rush(at, 0.4, 61, &t).is_none());
        let e = rush(at, 2.0, 61, &t).expect("it rushes");
        assert!(e.kind.is_continuous() && e.kind.is_creature());
        assert_eq!((e.source_level_db, e.band), (120.0, Band::Low));
        assert!((e.t - 1.0).abs() < 1e-12);
    }

    #[test]
    fn validate_rejects_bad_values() {
        let good = SiltbackTuning::default();
        assert!(good.validate().is_ok());
        for bad in [
            SiltbackTuning {
                rush_min_mps: 0.0,
                ..good
            },
            SiltbackTuning {
                drain_hull_pct_s: -1.0,
                ..good
            },
            SiltbackTuning {
                rush_level_db: f32::NAN,
                ..good
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }
}
