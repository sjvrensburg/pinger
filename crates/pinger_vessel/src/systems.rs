//! On-board system switches the player controls.

use serde::{Deserialize, Serialize};

/// Ballast trim. Changing it runs the (loud) pumps or vents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TrimState {
    /// Lighter than water: rises.
    Positive,
    /// Holds depth (approximately; see P2-05).
    #[default]
    Neutral,
    /// Heavier than water: sinks.
    Negative,
}

/// Which noisy systems are running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemSwitches {
    pub scrubber: bool,
    pub heater: bool,
    pub thrusters: bool,
}

impl Default for SystemSwitches {
    fn default() -> Self {
        Self {
            scrubber: true,
            heater: true,
            thrusters: true,
        }
    }
}

impl SystemSwitches {
    /// Everything that hums is off ("running dark").
    pub fn running_dark(&self) -> bool {
        !self.scrubber && !self.heater && !self.thrusters
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_not_dark() {
        assert!(!SystemSwitches::default().running_dark());
        let dark = SystemSwitches {
            scrubber: false,
            heater: false,
            thrusters: false,
        };
        assert!(dark.running_dark());
    }
}
