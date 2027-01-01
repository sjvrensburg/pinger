//! Voices that fade instead of stopping dead (Q351): a cut in the middle of
//! a sound is a click. What is done with a voice takes it off its own
//! bookkeeping and hands it over with [`fade_out`]; it is gone when silent.

use bevy::prelude::*;
use bevy_seedling::prelude::{SampleEffects, Volume, VolumeNode};

use super::buses::effect_mut;
use super::settings::MUTE_DB;

/// A line of Moss's that is cut short, seconds.
pub const CUT_S: f32 = 0.15;
/// What was still to be heard when the dive ended, seconds.
pub const DIVE_END_S: f32 = 0.6;

/// On a voice that is going: over how long, how much of it is done, and the
/// level it goes from (`None`: not read yet).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct FadingOut {
    seconds: f32,
    done_s: f32,
    from_db: Option<f32>,
}

impl FadingOut {
    /// Over `seconds`.
    pub fn over(seconds: f32) -> Self {
        Self {
            seconds,
            done_s: 0.0,
            from_db: None,
        }
    }

    /// The level now, dB; `None` once it is silent.
    fn level_db(&self, from_db: f32) -> Option<f32> {
        let left = 1.0 - self.done_s / self.seconds.max(1e-3);
        (left > 1e-3).then(|| (from_db + 40.0 * left.log10()).max(MUTE_DB))
    }
}

/// Let `entity` fade over `seconds` and go. `B`: what marks it as a voice of
/// its module, which then leaves it alone.
pub fn fade_out<B: Bundle>(commands: &mut Commands, entity: Entity, seconds: f32) {
    if let Ok(mut e) = commands.get_entity(entity) {
        e.remove::<B>().insert(FadingOut::over(seconds));
    }
}

/// `FixedPostUpdate`: every going voice a little quieter.
pub(crate) fn fade_voices(
    time: Res<Time>,
    mut voices: Query<(Entity, &mut FadingOut, Option<&SampleEffects>)>,
    mut volumes: Query<&mut VolumeNode>,
    mut commands: Commands,
) {
    for (entity, mut fade, effects) in &mut voices {
        let node = effects.and_then(|e| effect_mut(&mut volumes, e));
        let from = fade.from_db.or(node.as_ref().map(|n| n.volume.decibels()));
        fade.from_db = from;
        fade.done_s += time.delta_secs();
        match (node, from.and_then(|db| fade.level_db(db))) {
            (Some(mut node), Some(db)) => node.volume = Volume::Decibels(db),
            _ => commands.entity(entity).despawn(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_goes_from_its_own_level_to_nothing() {
        let mut f = FadingOut::over(0.5);
        assert_eq!(f.level_db(-9.0), Some(-9.0));
        let mut last = -9.0;
        for _ in 0..29 {
            f.done_s += 1.0 / 60.0;
            let db = f.level_db(-9.0).expect("still heard");
            assert!(db < last, "{db} after {last}");
            last = db;
        }
        assert!(last < -50.0, "{last}");
        f.done_s = 0.5;
        assert_eq!(f.level_db(-9.0), None);
    }
}
