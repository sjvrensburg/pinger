//! Which range the pilot keeps the scope on (Q298).
//!
//! The scope has two ranges (Q256): the close view (80 m) a dive starts on
//! (Q288) and the long range (220 m). A pilot manoeuvres on the close view
//! and looks out on the long range to get their bearings in a large cavern
//! (the lead, 2026-12-20). The bot does the same with what it knows:
//!
//! * the close view, always, except
//! * for [`PilotConfig::look_out_s`] after a sweep that goes out with no
//!   rock known within [`PilotConfig::cavern_m`]: open water, where the
//!   sweep's returns come from beyond the close view (a sweep reaches about
//!   100 m ahead, a tick about 30 m).
//!
//! Among rock a sweep changes nothing: the close view shows all of it.
//! The switch is `PilotAction::ScopeRange`, a toggle; the gauge
//! (`HudFrame.scope_range_m`) says where it stands a decision later, so it
//! is not flipped twice within a second.

use crate::waypoint_pilot::PilotConfig;

/// Scope ranges below this, metres, are the close view (the long range is
/// 220 m, the close 80 m, Q256).
const LONG_RANGE_MIN_M: u16 = 150;

/// The pilot's use of the scope's range switch.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ScopeLook {
    /// The look out lasts until this game second.
    until_s: f64,
    /// When the switch was last flipped, game seconds.
    last_flip_s: f64,
}

impl Default for ScopeLook {
    fn default() -> Self {
        Self {
            until_s: f64::NEG_INFINITY,
            last_flip_s: f64::NEG_INFINITY,
        }
    }
}

impl ScopeLook {
    /// Whether to flip the range switch this decision.
    ///
    /// * `swept`: a sweep goes out with this command;
    /// * `room_m`: the distance to the nearest known rock, metres (at least
    ///   `cavern_m` when none is known that near);
    /// * `range_m`: the range on the gauge (`None`: not shown, no flip).
    pub(crate) fn flip(
        &mut self,
        t: f64,
        swept: bool,
        room_m: f32,
        range_m: Option<u16>,
        cfg: &PilotConfig,
    ) -> bool {
        if swept && cfg.look_out_s > 0.0 && room_m >= cfg.cavern_m {
            self.until_s = t + f64::from(cfg.look_out_s);
        }
        let Some(range_m) = range_m else {
            return false;
        };
        let (long, want_long) = (range_m >= LONG_RANGE_MIN_M, t < self.until_s);
        if long == want_long || t - self.last_flip_s <= 1.0 {
            return false;
        }
        self.last_flip_s = t;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOSE: Option<u16> = Some(80);
    const LONG: Option<u16> = Some(220);

    #[test]
    fn a_sweep_in_open_water_is_a_look_out_and_then_back_to_the_close_view() {
        let cfg = PilotConfig::default();
        let mut look = ScopeLook::default();
        // Flying on the close view: nothing to flip.
        assert!(!look.flip(10.0, false, 60.0, CLOSE, &cfg));
        // A sweep with no rock near: out to the long range, once (the
        // gauge still reads close a quarter second later).
        assert!(look.flip(11.0, true, cfg.cavern_m, CLOSE, &cfg));
        assert!(!look.flip(11.25, false, 60.0, CLOSE, &cfg));
        // On the long range for the look ...
        let end = 11.0 + f64::from(cfg.look_out_s);
        assert!(!look.flip(end - 0.25, false, 60.0, LONG, &cfg));
        // ... and back when it is over.
        assert!(look.flip(end, false, 60.0, LONG, &cfg));
        assert!(!look.flip(end + 2.0, false, 60.0, CLOSE, &cfg));
    }

    #[test]
    fn among_rock_a_sweep_stays_on_the_close_view() {
        let cfg = PilotConfig::default();
        let mut look = ScopeLook::default();
        assert!(!look.flip(5.0, true, cfg.cavern_m - 1.0, CLOSE, &cfg));
        assert!(!look.flip(9.0, true, 8.0, CLOSE, &cfg));
    }

    #[test]
    fn a_second_sweep_in_the_open_extends_the_look() {
        let cfg = PilotConfig::default();
        let mut look = ScopeLook::default();
        assert!(look.flip(0.0, true, 60.0, CLOSE, &cfg));
        let again = f64::from(cfg.look_out_s) - 1.0;
        assert!(!look.flip(again, true, 60.0, LONG, &cfg));
        // Past the first look's end, still out.
        assert!(!look.flip(again + 2.0, false, 60.0, LONG, &cfg));
        assert!(look.flip(again + f64::from(cfg.look_out_s), false, 60.0, LONG, &cfg));
    }

    #[test]
    fn a_scope_found_on_the_long_range_is_brought_in_and_no_gauge_means_no_flip() {
        let cfg = PilotConfig::default();
        let mut look = ScopeLook::default();
        assert!(look.flip(1.0, false, 60.0, LONG, &cfg));
        assert!(!look.flip(1.5, false, 60.0, LONG, &cfg), "the gauge lags");
        assert!(!look.flip(9.0, true, 60.0, None, &cfg));
        // Switched off: a sweep in the open is no look out.
        let off = PilotConfig {
            look_out_s: 0.0,
            ..PilotConfig::default()
        };
        let mut look = ScopeLook::default();
        assert!(!look.flip(1.0, true, 60.0, CLOSE, &off));
    }
}
