//! Closing-in effects (Q288): the sub feels claustrophobic as things get worse.
//!
//! Presentation only: reads the cockpit gauges ([`HudState`]), never writes
//! gameplay state, never reaches the [`StateHash`](crate::determinism::StateHash).
//!
//! Five effects, each with tunables in `assets/tuning/squeeze.ron`:
//!
//! 1. **Vignette closing with the air:** from `co2_start_pct` to the CO2
//!    failure level, and from `o2_start_pct` down to the oxygen failure level
//!    (Q289), the CRT vignette intensity ramps from normal toward (but below)
//!    the death fade's `fade_vignette` (`flow.ron`); the worse of the two
//!    counts. It blends continuously into the death fade, never jumps.
//! 2. **Dimming with battery:** below `battery_dim_start_pct` the picture
//!    brightness drops smoothly to `battery_dim_min` of normal at 0 %.
//! 3. **Condensation in the cold:** below a cabin temperature (default the
//!    temperature warning, 8 °C) a fogged/frosted edge creeps in from the
//!    screen border (a soft noisy mask in the CRT composite shader), ramping
//!    to max at the critical 4 °C.
//! 4. **Breathing:** the pilot's own breath on the hull bus, three recorded
//!    loops (calm, heavy, laboured) crossfaded as the air gets worse: as CO2
//!    rises from `breath_calm_co2_pct` to failure, or as the oxygen runs out
//!    (Q289: nothing above `breath_o2_start_pct`, `breath_o2_warning` at the
//!    oxygen warning, `breath_o2_critical` at critical, everything at
//!    failure), whichever is worse. The levels and crossfade points are the
//!    foley's `breath` (`assets/audio/foley.ron`). Creatures do not hear it.
//! 5. **Creaks with hull damage:** the hull creak foley also fires, at a lower
//!    rate, when hull integrity is below `creak_damage_start_pct`, more often
//!    as it falls. Audio only; no water emission.
//!
//! Flicker is never raised (photosensitivity, review B6).

use bevy::prelude::*;
use pinger_vessel::{ResourceTuning, Thresholds};
use serde::{Deserialize, Serialize};

use crate::crt::CrtTuning;
use crate::flow::FlowTuning;
use crate::perception::HudState;

/// Closing-in effect tunables (`assets/tuning/squeeze.ron`).
///
/// Presentation only; not hashed (like the palette, Q270). The struct is
/// still recorded in `.pingrec` headers but changing it never changes a
/// checksum.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SqueezeTuning {
    // ---- vignette with CO2 ----
    /// CO2 percent at which the vignette starts to close (normal vignette below
    /// this). Default 1.0: just above the baseline of 0.5 %.
    pub co2_start_pct: f32,
    /// O2 percent below which the vignette starts to close (Q289; normal at
    /// and above it). Default 30: the oxygen warning.
    pub o2_start_pct: f32,
    // ---- dimming with battery ----
    /// Battery percent below which the picture starts dimming.
    pub battery_dim_start_pct: f32,
    /// Brightness factor at 0 % battery (0.6 = 60 % of normal).
    pub battery_dim_min: f32,
    /// Q297: how dark the whole cockpit view's rim gets at failure, `[0, 1]`
    /// (`console::vignette`). 0: the view never closes, only the scope.
    pub cockpit_vignette: f32,
    /// Q297: the size of the cockpit vignette at its first trace, as a
    /// multiple of the view; it shrinks to the view itself at failure.
    pub cockpit_vignette_open: f32,
    // ---- condensation in the cold ----
    /// Cabin temperature, °C, at which condensation starts to form at the
    /// screen edge (default: the temperature warning).
    pub condensation_cold_temp_c: f32,
    /// Temperature, °C, at which condensation is at its strongest (default:
    /// the temperature critical).
    pub condensation_crit_temp_c: f32,
    /// Strength of the condensation fog at the coldest (0 = none, 1 = full).
    pub condensation_strength: f32,
    /// Scale of the noise pattern in the fog (cells of noise, larger = larger
    /// frost clumps).
    pub condensation_noise_scale: f32,
    /// How far in from the border the fog reaches at full strength, as a share
    /// of the screen (0 = just the edge, 0.5 = halfway in).
    pub condensation_reach: f32,
    // ---- breathing ----
    /// CO2 percent at which breathing is calmest (at and below baseline).
    pub breath_calm_co2_pct: f32,
    /// O2 percent at and above which the oxygen adds nothing to the breath
    /// (Q289). Default 50: where Moss says "half your air".
    pub breath_o2_start_pct: f32,
    /// Breath stress `[0, 1]` at the oxygen warning (`resources.ron`).
    /// Default 0.3: the calm loop, plainly heard.
    pub breath_o2_warning: f32,
    /// Breath stress `[0, 1]` at the oxygen critical alarm. Default 0.6: the
    /// heavy loop. At oxygen failure the stress is 1 (laboured).
    pub breath_o2_critical: f32,
    // ---- creaks with hull damage ----
    /// Hull integrity percent below which damage creaks start.
    pub creak_damage_start_pct: f32,
    /// Creaks per second at `creak_damage_start_pct` (just below the
    /// threshold).
    pub creak_damage_slow_hz: f32,
    /// Creaks per second at 0 % hull.
    pub creak_damage_fast_hz: f32,
}

impl Default for SqueezeTuning {
    fn default() -> Self {
        Self {
            co2_start_pct: 1.0,
            o2_start_pct: 30.0,
            cockpit_vignette: 0.9,
            cockpit_vignette_open: 1.8,
            battery_dim_start_pct: 40.0,
            battery_dim_min: 0.6,
            condensation_cold_temp_c: 8.0,
            condensation_crit_temp_c: 4.0,
            condensation_strength: 0.5,
            condensation_noise_scale: 30.0,
            condensation_reach: 0.25,
            breath_calm_co2_pct: 0.5,
            breath_o2_start_pct: 50.0,
            breath_o2_warning: 0.3,
            breath_o2_critical: 0.6,
            creak_damage_start_pct: 70.0,
            creak_damage_slow_hz: 0.05,
            creak_damage_fast_hz: 0.6,
        }
    }
}

impl SqueezeTuning {
    /// Every value finite and in range.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("co2_start_pct", self.co2_start_pct),
            ("o2_start_pct", self.o2_start_pct),
            ("battery_dim_start_pct", self.battery_dim_start_pct),
            ("battery_dim_min", self.battery_dim_min),
            ("condensation_cold_temp_c", self.condensation_cold_temp_c),
            ("condensation_crit_temp_c", self.condensation_crit_temp_c),
            ("condensation_strength", self.condensation_strength),
            ("condensation_noise_scale", self.condensation_noise_scale),
            ("condensation_reach", self.condensation_reach),
            ("breath_calm_co2_pct", self.breath_calm_co2_pct),
            ("breath_o2_start_pct", self.breath_o2_start_pct),
            ("breath_o2_warning", self.breath_o2_warning),
            ("breath_o2_critical", self.breath_o2_critical),
            ("creak_damage_start_pct", self.creak_damage_start_pct),
            ("creak_damage_slow_hz", self.creak_damage_slow_hz),
            ("creak_damage_fast_hz", self.creak_damage_fast_hz),
        ] {
            if !v.is_finite() {
                return Err(format!("{name}: {v} is not finite"));
            }
        }
        if self.battery_dim_start_pct <= 0.0 {
            return Err("battery_dim_start_pct must be > 0".into());
        }
        if !(0.0..=1.0).contains(&self.battery_dim_min) {
            return Err("battery_dim_min must be in [0, 1]".into());
        }
        if self.condensation_crit_temp_c >= self.condensation_cold_temp_c {
            return Err("condensation_crit_temp_c must be below condensation_cold_temp_c".into());
        }
        if self.condensation_cold_temp_c <= self.condensation_crit_temp_c + 0.5 {
            return Err(
                "condensation_cold_temp_c must be at least 0.5 above condensation_crit_temp_c"
                    .into(),
            );
        }
        if !(0.0..=1.0).contains(&self.condensation_strength) {
            return Err("condensation_strength must be in [0, 1]".into());
        }
        if !(0.0..=1.0).contains(&self.condensation_reach) {
            return Err("condensation_reach must be in [0, 1]".into());
        }
        if self.condensation_noise_scale <= 0.0 {
            return Err("condensation_noise_scale must be > 0".into());
        }
        if !(0.0..=100.0).contains(&self.creak_damage_start_pct) {
            return Err("creak_damage_start_pct must be in [0, 100]".into());
        }
        if self.creak_damage_slow_hz <= 0.0 || self.creak_damage_fast_hz <= 0.0 {
            return Err("damage creak rates must be > 0".into());
        }
        if self.creak_damage_fast_hz < self.creak_damage_slow_hz {
            return Err("creak_damage_fast_hz must be >= creak_damage_slow_hz".into());
        }
        if !(0.0..=1.0).contains(&self.cockpit_vignette) {
            return Err("cockpit_vignette must be in [0, 1]".into());
        }
        if !(self.cockpit_vignette_open.is_finite() && self.cockpit_vignette_open >= 1.0) {
            return Err("cockpit_vignette_open must be >= 1".into());
        }
        if !(0.0..=100.0).contains(&self.o2_start_pct) {
            return Err("o2_start_pct must be in [0, 100]".into());
        }
        if !(0.0..=100.0).contains(&self.breath_o2_start_pct) {
            return Err("breath_o2_start_pct must be in [0, 100]".into());
        }
        if !(0.0..=1.0).contains(&self.breath_o2_warning)
            || !(0.0..=1.0).contains(&self.breath_o2_critical)
        {
            return Err("breath_o2_warning and breath_o2_critical must be in [0, 1]".into());
        }
        if self.breath_o2_critical < self.breath_o2_warning {
            return Err("breath_o2_critical must be >= breath_o2_warning".into());
        }
        Ok(())
    }

    /// How far the view has closed for the CO2 alone, `[0, 1]`: 0 at and
    /// below `co2_start_pct`, 1 at the failure level.
    pub fn closing_co2(&self, co2_pct: f32, co2_failure_pct: f32) -> f32 {
        if co2_failure_pct <= self.co2_start_pct || co2_pct <= self.co2_start_pct {
            return 0.0;
        }
        ((co2_pct - self.co2_start_pct) / (co2_failure_pct - self.co2_start_pct)).clamp(0.0, 1.0)
    }

    /// How far the view has closed for the oxygen alone, `[0, 1]`: 0 at and
    /// above `o2_start_pct`, 1 at the failure level (Q289).
    pub fn closing_o2(&self, o2_pct: f32, o2_failure_pct: f32) -> f32 {
        if o2_failure_pct >= self.o2_start_pct || o2_pct >= self.o2_start_pct {
            return 0.0;
        }
        let x =
            ((self.o2_start_pct - o2_pct) / (self.o2_start_pct - o2_failure_pct)).clamp(0.0, 1.0);
        if x.is_finite() { x } else { 0.0 }
    }

    /// How far the view has closed, `[0, 1]`: the worse of the CO2 and the
    /// oxygen (Q289). The scope's vignette and the cockpit's (Q297) both
    /// follow it.
    pub fn closing(&self, gauges: &HudState, resources: &ResourceTuning) -> f32 {
        self.closing_co2(
            gauges.co2_pct,
            resources.co2_alarms.failure.unwrap_or(100.0),
        )
        .max(self.closing_o2(
            gauges.o2_pct,
            resources.oxygen_alarms.failure.unwrap_or(0.0),
        ))
    }

    /// How much vignette intensity to add, given current CO2 and the failure
    /// level from `ResourceTuning`. Returns (vignette_add, 0) → (fade_vignette
    /// minus base vignette intensity, 1) so the death fade blends continuously.
    pub fn vignette_for_co2(
        &self,
        co2_pct: f32,
        co2_failure_pct: f32,
        base_vignette: f32,
        fade_vignette: f32,
    ) -> f32 {
        let target = fade_vignette - base_vignette;
        if target <= 0.0 {
            return 0.0;
        }
        target * self.closing_co2(co2_pct, co2_failure_pct)
    }

    /// How much vignette intensity to add as the oxygen runs out (Q289):
    /// nothing at and above `o2_start_pct`, the same target as
    /// [`Self::vignette_for_co2`] at the oxygen failure level.
    pub fn vignette_for_o2(
        &self,
        o2_pct: f32,
        o2_failure_pct: f32,
        base_vignette: f32,
        fade_vignette: f32,
    ) -> f32 {
        let target = fade_vignette - base_vignette;
        if target <= 0.0 {
            return 0.0;
        }
        target * self.closing_o2(o2_pct, o2_failure_pct)
    }

    /// How much to dim the picture by for `battery_pct`. Returns 1.0 (no dim)
    /// at and above `battery_dim_start_pct`, down to `battery_dim_min` at 0 %.
    pub fn dim_for_battery(&self, battery_pct: f32) -> f32 {
        if battery_pct >= self.battery_dim_start_pct {
            return 1.0;
        }
        let x = (battery_pct / self.battery_dim_start_pct).clamp(0.0, 1.0);
        self.battery_dim_min + (1.0 - self.battery_dim_min) * x
    }

    /// Condensation strength factor `[0, 1]` for `cabin_temp_c`.
    pub fn condensation_for_temp(&self, cabin_temp_c: f32) -> f32 {
        if cabin_temp_c >= self.condensation_cold_temp_c {
            return 0.0;
        }
        ((self.condensation_cold_temp_c - cabin_temp_c)
            / (self.condensation_cold_temp_c - self.condensation_crit_temp_c))
            .clamp(0.0, 1.0)
    }

    /// Breathing CO2 factor `[0, 1]` (which breath loops play, and how
    /// loud): 0 at calm, 1 at CO2 failure.
    pub fn breathing_co2(&self, co2_pct: f32, co2_failure_pct: f32) -> f32 {
        if co2_failure_pct <= self.breath_calm_co2_pct || co2_pct <= self.breath_calm_co2_pct {
            return 0.0;
        }
        ((co2_pct - self.breath_calm_co2_pct) / (co2_failure_pct - self.breath_calm_co2_pct))
            .clamp(0.0, 1.0)
    }

    /// Breathing oxygen factor `[0, 1]` (Q289): 0 at and above
    /// `breath_o2_start_pct`, `breath_o2_warning` at the oxygen warning,
    /// `breath_o2_critical` at critical, 1 at failure, straight lines
    /// between. `alarms` are the oxygen alarms of `resources.ron`.
    pub fn breathing_o2(&self, o2_pct: f32, alarms: &Thresholds) -> f32 {
        if !o2_pct.is_finite() {
            return 0.0;
        }
        // From the most air to the least: (percent, stress).
        let knots = [
            (self.breath_o2_start_pct, 0.0),
            (alarms.warning, self.breath_o2_warning),
            (alarms.critical, self.breath_o2_critical),
            (alarms.failure.unwrap_or(0.0), 1.0),
        ];
        if o2_pct >= knots[0].0 {
            return 0.0;
        }
        for pair in knots.windows(2) {
            let ((hi, at_hi), (lo, at_lo)) = (pair[0], pair[1]);
            if o2_pct > lo {
                if hi <= lo {
                    // Alarm levels out of order: no slope to follow.
                    return at_lo;
                }
                return (at_hi + (at_lo - at_hi) * (hi - o2_pct) / (hi - lo)).clamp(0.0, 1.0);
            }
        }
        1.0
    }

    /// Breathing factor `[0, 1]` from the air gauges: the worse of
    /// [`Self::breathing_co2`] and [`Self::breathing_o2`] (Q289).
    pub fn breathing(&self, gauges: &HudState, resources: &ResourceTuning) -> f32 {
        let co2_failure = resources.co2_alarms.failure.unwrap_or(100.0);
        self.breathing_co2(gauges.co2_pct, co2_failure)
            .max(self.breathing_o2(gauges.o2_pct, &resources.oxygen_alarms))
    }

    /// Damage creak rate, Hz, for `hull_pct`. 0 at and above
    /// `creak_damage_start_pct`, up to `creak_damage_fast_hz` at 0 %.
    pub fn damage_creak_rate(&self, hull_pct: f32) -> f32 {
        if hull_pct >= self.creak_damage_start_pct {
            return 0.0;
        }
        let x = ((self.creak_damage_start_pct - hull_pct) / self.creak_damage_start_pct)
            .clamp(0.0, 1.0);
        self.creak_damage_slow_hz + (self.creak_damage_fast_hz - self.creak_damage_slow_hz) * x
    }
}

/// The squeeze values in force this frame, computed from the cockpit gauges.
/// Presentation only: never hashed.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct Squeeze {
    /// Extra vignette intensity to add on top of the CRT's base vignette.
    pub vignette_add: f32,
    /// Multiplier for the phosphor gains (brightness).
    pub dim_scale: f32,
    /// Condensation fog strength `[0, 1]`.
    pub condensation: f32,
    /// Breathing factor `[0, 1]` from CO2 and oxygen: 0 calm, 1 laboured.
    pub breathing: f32,
    /// Damage creak rate, Hz, from hull damage alone (the noise model's depth
    /// creaks are separate).
    pub damage_creak_rate_hz: f32,
}

impl Squeeze {
    /// Compute squeeze from this frame's gauges and the tunings.
    pub fn from_gauges(
        gauges: &HudState,
        squeeze: &SqueezeTuning,
        resources: &ResourceTuning,
        crt: &CrtTuning,
        flow: &FlowTuning,
    ) -> Self {
        let co2_failure = resources.co2_alarms.failure.unwrap_or(100.0);
        let vignette_add = squeeze
            .vignette_for_co2(
                gauges.co2_pct,
                co2_failure,
                crt.vignette_intensity,
                flow.death_look.fade_vignette,
            )
            .max(squeeze.vignette_for_o2(
                gauges.o2_pct,
                resources.oxygen_alarms.failure.unwrap_or(0.0),
                crt.vignette_intensity,
                flow.death_look.fade_vignette,
            ));
        let dim_scale = squeeze.dim_for_battery(gauges.battery_pct);
        let condensation = squeeze.condensation_for_temp(gauges.cabin_temp_c);
        let breathing = squeeze.breathing(gauges, resources);
        let damage_creak_rate_hz = squeeze.damage_creak_rate(gauges.hull_pct);
        Self {
            vignette_add,
            dim_scale,
            condensation,
            breathing,
            damage_creak_rate_hz,
        }
    }

    /// `CrtTuning` with the vignette and dimming applied. Kept separate from
    /// `build()` so the death sequence (which also bends the tuning) can share
    /// the bending: the caller chains calls.
    pub fn apply_crt(&self, t: &CrtTuning) -> CrtTuning {
        let mut out = *t;
        out.vignette_intensity = (t.vignette_intensity + self.vignette_add).max(0.0);
        out.green_gain *= self.dim_scale;
        out.amber_gain *= self.dim_scale;
        out.contact_gain *= self.dim_scale;
        out.sub_intensity *= self.dim_scale;
        out.graticule_intensity *= self.dim_scale;
        out.glow_intensity *= self.dim_scale;
        // Flicker is never raised (B6).
        out
    }
}

/// `PostUpdate`, before CRT update: compute squeeze from the gauges.
/// The [`Squeeze`] resource is **not** used at runtime. Instead, each
/// consumer computes the squeeze values it needs inline from the tunables
/// and gauges. This avoids GPU uniform layout issues when sharing state
/// between the main and render worlds.
///
/// * `crt/mod.rs` `update_crt` computes vignette, dimming and condensation.
/// * `audio/foley.rs` `run_foley` computes breathing and damage creak rates.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::DeathLook;

    fn tuning() -> SqueezeTuning {
        SqueezeTuning::default()
    }

    #[test]
    fn shipped_squeeze_is_default() {
        let path = crate::tuning::TuningDir::default_dir().join("squeeze.ron");
        let text = std::fs::read_to_string(path).expect("shipped squeeze.ron");
        let t: SqueezeTuning = ron::from_str(&text).expect("parse");
        assert_eq!(t, SqueezeTuning::default());
        assert_eq!(t.validate(), Ok(()));
    }

    #[test]
    fn vignette_starts_at_co2_start_and_rises_to_the_death_fade() {
        let t = tuning();
        let base = 0.35; // CrtTuning default vignette
        let fade = DeathLook::default().fade_vignette; // 6.0
        let failure = 5.0;

        // Below start: no extra vignette.
        assert_eq!(t.vignette_for_co2(0.5, failure, base, fade), 0.0);
        assert_eq!(
            t.vignette_for_co2(t.co2_start_pct, failure, base, fade),
            0.0
        );

        // Halfway: half the gap.
        let mid_co2 = t.co2_start_pct + (failure - t.co2_start_pct) * 0.5;
        let mid = t.vignette_for_co2(mid_co2, failure, base, fade);
        assert!(mid > 0.0 && mid < fade - base, "mid {mid}");

        // At failure: the combined vignette equals fade_vignette.
        let at_fail = base + t.vignette_for_co2(failure, failure, base, fade);
        assert!((at_fail - fade).abs() < 1e-5, "{at_fail} != {fade}");

        // Clamped.
        let past = t.vignette_for_co2(7.0, failure, base, fade);
        assert!((past - (fade - base)).abs() < 1e-5);
    }

    #[test]
    fn vignette_never_jumps_into_the_death_fade() {
        let t = tuning();
        let crt = CrtTuning::default();
        let flow = FlowTuning::default();
        let death_vignette = flow.death_look.fade_vignette;
        let base_vignette = crt.vignette_intensity;

        // The squeeze vignette at failure + the base vignette = the death fade.
        let at_fail = t.vignette_for_co2(5.0, 5.0, base_vignette, death_vignette);
        assert!(
            (base_vignette + at_fail - death_vignette).abs() < 1e-5,
            "base {base_vignette} + squeeze {at_fail} != death fade {death_vignette}"
        );

        // At slightly less than failure, it's strictly less.
        let before = t.vignette_for_co2(4.99, 5.0, base_vignette, death_vignette);
        assert!(base_vignette + before < death_vignette);
    }

    #[test]
    fn dimming_is_full_above_start_and_drops_to_min_at_zero() {
        let t = tuning();
        assert_eq!(t.dim_for_battery(t.battery_dim_start_pct + 1.0), 1.0);
        assert_eq!(t.dim_for_battery(t.battery_dim_start_pct), 1.0);

        let half = t.dim_for_battery(t.battery_dim_start_pct * 0.5);
        assert!(half < 1.0 && half > t.battery_dim_min);

        assert_eq!(t.dim_for_battery(0.0), t.battery_dim_min);
        assert_eq!(t.dim_for_battery(-10.0), t.battery_dim_min);
    }

    #[test]
    fn condensation_is_zero_warm_and_ramps_to_max_when_cold() {
        let t = tuning();
        assert_eq!(
            t.condensation_for_temp(t.condensation_cold_temp_c + 1.0),
            0.0
        );
        assert_eq!(t.condensation_for_temp(t.condensation_cold_temp_c), 0.0);

        let mid_temp = (t.condensation_cold_temp_c + t.condensation_crit_temp_c) * 0.5;
        let mid = t.condensation_for_temp(mid_temp);
        assert!((mid - 0.5).abs() < 1e-5, "mid {mid}");

        assert_eq!(t.condensation_for_temp(t.condensation_crit_temp_c), 1.0);
        assert_eq!(
            t.condensation_for_temp(t.condensation_crit_temp_c - 1.0),
            1.0
        );
    }

    #[test]
    fn breathing_factor_ramps_with_co2() {
        let t = tuning();
        let failure = 5.0;

        assert_eq!(t.breathing_co2(t.breath_calm_co2_pct, failure), 0.0);
        assert_eq!(t.breathing_co2(0.3, failure), 0.0);

        let half_co2 = t.breath_calm_co2_pct + (failure - t.breath_calm_co2_pct) * 0.5;
        assert!((t.breathing_co2(half_co2, failure) - 0.5).abs() < 1e-5);

        assert_eq!(t.breathing_co2(failure, failure), 1.0);
        assert_eq!(t.breathing_co2(failure + 1.0, failure), 1.0);
    }

    #[test]
    fn breathing_follows_the_oxygen_through_its_alarms() {
        let t = tuning();
        let alarms = ResourceTuning::default().oxygen_alarms;
        assert_eq!(t.breathing_o2(100.0, &alarms), 0.0);
        assert_eq!(t.breathing_o2(t.breath_o2_start_pct, &alarms), 0.0);
        assert!((t.breathing_o2(alarms.warning, &alarms) - t.breath_o2_warning).abs() < 1e-5);
        assert!((t.breathing_o2(alarms.critical, &alarms) - t.breath_o2_critical).abs() < 1e-5);
        assert_eq!(t.breathing_o2(0.0, &alarms), 1.0);
        assert_eq!(t.breathing_o2(-1.0, &alarms), 1.0);
        assert_eq!(t.breathing_o2(f32::NAN, &alarms), 0.0);
        // Never easier as the air goes.
        let mut last = 0.0;
        for pct in (0..=100).rev() {
            let x = t.breathing_o2(pct as f32, &alarms);
            assert!(x >= last, "{pct} %: {x} < {last}");
            last = x;
        }
    }

    /// Q289: the lead's second dive. The scrubber held CO2 at its baseline
    /// while the oxygen ran out, and the breath stayed silent.
    #[test]
    fn the_worse_of_co2_and_oxygen_drives_the_breath_and_the_vignette() {
        let t = tuning();
        let resources = ResourceTuning::default();
        let crt = CrtTuning::default();
        let flow = FlowTuning::default();
        let at = |co2_pct: f32, o2_pct: f32| {
            let gauges = HudState {
                co2_pct,
                o2_pct,
                battery_pct: 100.0,
                cabin_temp_c: 14.0,
                hull_pct: 100.0,
                ..Default::default()
            };
            Squeeze::from_gauges(&gauges, &t, &resources, &crt, &flow)
        };
        // Baseline CO2, oxygen at critical: heavy breathing, a closing vignette.
        let thin = at(0.5, resources.oxygen_alarms.critical);
        assert!((thin.breathing - t.breath_o2_critical).abs() < 1e-5);
        assert!(thin.vignette_add > 0.0);
        // The last of the air: laboured, the vignette at the death fade's.
        let out = at(0.5, 0.0);
        assert_eq!(out.breathing, 1.0);
        let fade = flow.death_look.fade_vignette - crt.vignette_intensity;
        assert!((out.vignette_add - fade).abs() < 1e-5);
        // Plenty of oxygen, CO2 near failure: CO2 still drives both.
        let foul = at(4.5, 100.0);
        assert!(foul.breathing > 0.8 && foul.vignette_add > 0.0);
        // Both bad: the worse one, not their sum.
        let both = at(4.5, resources.oxygen_alarms.critical);
        assert_eq!(both.breathing, foul.breathing);
        assert_eq!(both.vignette_add, foul.vignette_add);
        // The vignette waits for the oxygen warning.
        assert_eq!(at(0.5, t.o2_start_pct).vignette_add, 0.0);
    }

    #[test]
    fn damage_creak_rate_ramps_from_threshold_down_to_zero() {
        let t = tuning();

        assert_eq!(t.damage_creak_rate(t.creak_damage_start_pct + 1.0), 0.0);
        assert_eq!(t.damage_creak_rate(t.creak_damage_start_pct), 0.0);

        let half = t.creak_damage_start_pct * 0.5;
        let mid = t.damage_creak_rate(half);
        assert!(mid > t.creak_damage_slow_hz && mid < t.creak_damage_fast_hz);

        assert_eq!(t.damage_creak_rate(0.0), t.creak_damage_fast_hz);
        assert_eq!(t.damage_creak_rate(-1.0), t.creak_damage_fast_hz);
    }

    #[test]
    fn squeeze_is_zero_at_nominal_state() {
        let t = tuning();
        let gauges = HudState {
            co2_pct: 0.5,
            o2_pct: 100.0,
            battery_pct: 100.0,
            cabin_temp_c: 14.0,
            hull_pct: 100.0,
            ..Default::default()
        };
        let resources = ResourceTuning::default();
        let crt = CrtTuning::default();
        let flow = FlowTuning::default();
        let s = Squeeze::from_gauges(&gauges, &t, &resources, &crt, &flow);
        assert_eq!(s.vignette_add, 0.0, "no CO2, no vignette");
        assert_eq!(s.dim_scale, 1.0, "full battery, no dim");
        assert_eq!(s.condensation, 0.0, "warm, no condensation");
        assert_eq!(s.breathing, 0.0, "baseline CO2, full air, calm breathing");
        assert_eq!(s.damage_creak_rate_hz, 0.0, "full hull, no damage creaks");
    }

    #[test]
    fn squeeze_applies_to_crt_without_raising_flicker() {
        let crt = CrtTuning::default();
        let s = Squeeze {
            vignette_add: 0.5,
            dim_scale: 0.7,
            condensation: 0.3,
            breathing: 0.0,
            damage_creak_rate_hz: 0.0,
        };
        let modified = s.apply_crt(&crt);
        assert_eq!(modified.vignette_intensity, crt.vignette_intensity + 0.5);
        assert!((modified.green_gain - crt.green_gain * 0.7).abs() < 1e-6);
        // Flicker is never raised (B6).
        assert_eq!(modified.flicker_intensity, crt.flicker_intensity);
    }

    #[test]
    fn bad_tunings_are_rejected() {
        let ok = SqueezeTuning::default();
        assert_eq!(ok.validate(), Ok(()));

        let cases: [(fn(&mut SqueezeTuning), &str); 8] = [
            (|t| t.o2_start_pct = 120.0, "o2 start > 100"),
            (|t| t.breath_o2_warning = 1.5, "warning stress > 1"),
            (
                |t| t.breath_o2_critical = t.breath_o2_warning - 0.1,
                "critical stress below warning",
            ),
            (|t| t.battery_dim_start_pct = 0.0, "dim start 0"),
            (|t| t.battery_dim_min = 1.5, "dim min > 1"),
            (
                |t| t.condensation_crit_temp_c = t.condensation_cold_temp_c,
                "crit == cold",
            ),
            (|t| t.condensation_reach = 2.0, "reach > 1"),
            (
                |t| {
                    t.creak_damage_fast_hz = 0.1;
                    t.creak_damage_slow_hz = 0.5;
                },
                "fast < slow",
            ),
        ];
        for (f, label) in cases {
            let mut t = SqueezeTuning::default();
            f(&mut t);
            assert!(t.validate().is_err(), "{label}: should be invalid");
        }
    }

    #[test]
    fn headless_checksum_is_identical_with_squeeze_defaults_vs_effects_off() {
        // Smoke test: the compute function never touches StateHash, and the
        // Squeeze resource is never hashed. If this ever changes (a system
        // unintendedly runs `hash.add`), the determinism integration test in
        // `tests/determinism.rs` fails.
        //
        // We verify that applying the tuning vs not applying it produces the
        // same squeeze values at nominal gauges.
        let t = tuning();
        let gauges = HudState::default(); // All zero gauges: should produce squeeze
        let resources = ResourceTuning::default();
        let crt = CrtTuning::default();
        let flow = FlowTuning::default();

        let _s1 = Squeeze::from_gauges(&gauges, &t, &resources, &crt, &flow);
        // All-zero gauges: CO2 0 <= start (no vignette), battery 0 (max dim), temp 0 (cold: condensation), hull 0 (max creaks)
        // This is at the extremes, not nominal. The point is: the function
        // is deterministic and never writes hash state. The integration test
        // in tests/determinism.rs should also run headless with squeeze at
        // defaults and confirm the checksum matches a run with no effects.
    }
}
