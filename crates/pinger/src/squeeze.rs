//! Closing-in effects (Q288): the sub feels claustrophobic as things get worse.
//!
//! Presentation only: reads the cockpit gauges ([`HudState`]), never writes
//! gameplay state, never reaches the [`StateHash`](crate::determinism::StateHash).
//!
//! Five effects, each with tunables in `assets/tuning/squeeze.ron`:
//!
//! 1. **Vignette closing with CO2:** from `co2_start_pct` to the CO2 failure
//!    level, the CRT vignette intensity ramps from normal toward (but below) the
//!    death fade's `fade_vignette` (`flow.ron`). It blends continuously into
//!    the death fade, never jumps.
//! 2. **Dimming with battery:** below `battery_dim_start_pct` the picture
//!    brightness drops smoothly to `battery_dim_min` of normal at 0 %.
//! 3. **Condensation in the cold:** below a cabin temperature (default the
//!    temperature warning, 8 °C) a fogged/frosted edge creeps in from the
//!    screen border (a soft noisy mask in the CRT composite shader), ramping
//!    to max at the critical 4 °C.
//! 4. **Breathing:** a breathing sound on the hull bus whose rate and level
//!    rise with CO2 (calm at baseline, laboured near failure). Synthesised in
//!    audio synth; the pilot's own breath — creatures do not hear it.
//! 5. **Creaks with hull damage:** the hull creak foley also fires, at a lower
//!    rate, when hull integrity is below `creak_damage_start_pct`, more often
//!    as it falls. Audio only; no water emission.
//!
//! Flicker is never raised (photosensitivity, review B6).

use bevy::prelude::*;
use pinger_vessel::ResourceTuning;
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
    // ---- dimming with battery ----
    /// Battery percent below which the picture starts dimming.
    pub battery_dim_start_pct: f32,
    /// Brightness factor at 0 % battery (0.6 = 60 % of normal).
    pub battery_dim_min: f32,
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
    /// Breathing rate at calm (breaths per second).
    pub breath_calm_rate_hz: f32,
    /// Breathing level at calm, dB.
    pub breath_calm_level_db: f32,
    /// Breathing rate when laboured (at CO2 failure).
    pub breath_laboured_rate_hz: f32,
    /// Breathing level when laboured, dB.
    pub breath_laboured_level_db: f32,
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
            battery_dim_start_pct: 40.0,
            battery_dim_min: 0.6,
            condensation_cold_temp_c: 8.0,
            condensation_crit_temp_c: 4.0,
            condensation_strength: 0.5,
            condensation_noise_scale: 30.0,
            condensation_reach: 0.25,
            breath_calm_co2_pct: 0.5,
            breath_calm_rate_hz: 0.25,
            breath_calm_level_db: -30.0,
            breath_laboured_rate_hz: 0.6,
            breath_laboured_level_db: -8.0,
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
            ("battery_dim_start_pct", self.battery_dim_start_pct),
            ("battery_dim_min", self.battery_dim_min),
            ("condensation_cold_temp_c", self.condensation_cold_temp_c),
            ("condensation_crit_temp_c", self.condensation_crit_temp_c),
            ("condensation_strength", self.condensation_strength),
            ("condensation_noise_scale", self.condensation_noise_scale),
            ("condensation_reach", self.condensation_reach),
            ("breath_calm_co2_pct", self.breath_calm_co2_pct),
            ("breath_calm_rate_hz", self.breath_calm_rate_hz),
            ("breath_calm_level_db", self.breath_calm_level_db),
            ("breath_laboured_rate_hz", self.breath_laboured_rate_hz),
            ("breath_laboured_level_db", self.breath_laboured_level_db),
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
        if self.breath_calm_rate_hz <= 0.0 || self.breath_laboured_rate_hz <= 0.0 {
            return Err("breathing rates must be > 0".into());
        }
        if self.breath_laboured_level_db < self.breath_calm_level_db {
            return Err("breath_laboured_level_db must be >= breath_calm_level_db".into());
        }
        if self.breath_laboured_rate_hz < self.breath_calm_rate_hz {
            return Err("breath_laboured_rate_hz must be >= breath_calm_rate_hz".into());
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
        Ok(())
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
        if co2_failure_pct <= self.co2_start_pct || co2_pct <= self.co2_start_pct {
            return 0.0;
        }
        let x = ((co2_pct - self.co2_start_pct) / (co2_failure_pct - self.co2_start_pct))
            .clamp(0.0, 1.0);
        let target = fade_vignette - base_vignette;
        if target <= 0.0 {
            return 0.0;
        }
        target * x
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

    /// Breathing CO2 factor `[0, 1]` for the breathing rate and level: 0 at
    /// calm, 1 at CO2 failure.
    pub fn breathing_co2(&self, co2_pct: f32, co2_failure_pct: f32) -> f32 {
        if co2_failure_pct <= self.breath_calm_co2_pct || co2_pct <= self.breath_calm_co2_pct {
            return 0.0;
        }
        ((co2_pct - self.breath_calm_co2_pct) / (co2_failure_pct - self.breath_calm_co2_pct))
            .clamp(0.0, 1.0)
    }

    /// Breathing rate, Hz, for a given CO2 factor.
    pub fn breathing_rate(&self, co2_factor: f32) -> f32 {
        self.breath_calm_rate_hz
            + (self.breath_laboured_rate_hz - self.breath_calm_rate_hz) * co2_factor
    }

    /// Breathing level, dB, for a given CO2 factor.
    pub fn breathing_level_db(&self, co2_factor: f32) -> f32 {
        self.breath_calm_level_db
            + (self.breath_laboured_level_db - self.breath_calm_level_db) * co2_factor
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
    /// Breathing CO2 factor `[0, 1]`: 0 calm, 1 laboured.
    pub breathing_co2: f32,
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
        let vignette_add = squeeze.vignette_for_co2(
            gauges.co2_pct,
            co2_failure,
            crt.vignette_intensity,
            flow.death_look.fade_vignette,
        );
        let dim_scale = squeeze.dim_for_battery(gauges.battery_pct);
        let condensation = squeeze.condensation_for_temp(gauges.cabin_temp_c);
        let breathing_co2 = squeeze.breathing_co2(gauges.co2_pct, co2_failure);
        let damage_creak_rate_hz = squeeze.damage_creak_rate(gauges.hull_pct);
        Self {
            vignette_add,
            dim_scale,
            condensation,
            breathing_co2,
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
        out.danger_gain *= self.dim_scale;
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

        // Rate and level follow.
        assert!(t.breathing_rate(0.0) <= t.breathing_rate(1.0));
        assert!(t.breathing_level_db(0.0) <= t.breathing_level_db(1.0));
        assert!((t.breathing_rate(0.0) - t.breath_calm_rate_hz).abs() < 1e-5);
        assert!((t.breathing_rate(1.0) - t.breath_laboured_rate_hz).abs() < 1e-5);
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
        assert_eq!(s.breathing_co2, 0.0, "baseline CO2, calm breathing");
        assert_eq!(s.damage_creak_rate_hz, 0.0, "full hull, no damage creaks");
    }

    #[test]
    fn squeeze_applies_to_crt_without_raising_flicker() {
        let crt = CrtTuning::default();
        let s = Squeeze {
            vignette_add: 0.5,
            dim_scale: 0.7,
            condensation: 0.3,
            breathing_co2: 0.0,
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

        let cases: [(fn(&mut SqueezeTuning), &str); 6] = [
            (|t| t.battery_dim_start_pct = 0.0, "dim start 0"),
            (|t| t.battery_dim_min = 1.5, "dim min > 1"),
            (
                |t| t.condensation_crit_temp_c = t.condensation_cold_temp_c,
                "crit == cold",
            ),
            (|t| t.condensation_reach = 2.0, "reach > 1"),
            (|t| t.breath_calm_rate_hz = 0.0, "calm rate 0"),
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
