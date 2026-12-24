//! The screens' text (P6-01): `assets/text/briefing.ron`,
//! `assets/text/debrief.ron` and (P6-04) `assets/text/credits.ron`.
//!
//! Read once at app build from `<asset root>/assets/text/`, so a writer can
//! replace the text without a rebuild. A copy of each shipped file is built
//! into the binary and used when the file is missing or does not parse (a
//! warning is logged). Text is presentation: it is neither recorded in
//! replays nor hashed, and no rule reads it.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use pinger_agent_protocol::{CampaignStatus, DiveEndCause};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The shipped briefing, built in as the fallback.
const BRIEFING_RON: &str = include_str!("../../../../assets/text/briefing.ron");
/// The shipped debrief text, built in as the fallback.
const DEBRIEF_RON: &str = include_str!("../../../../assets/text/debrief.ron");
/// The shipped comms lines, built in as the fallback.
const COMMS_RON: &str = include_str!("../../../../assets/text/comms.ron");
/// Moss's shipped voiced lines, built in as the fallback.
const MOSS_RON: &str = include_str!("../../../../assets/text/moss_lines.ron");
/// The shipped credits, built in as the fallback.
const CREDITS_RON: &str = include_str!("../../../../assets/text/credits.ron");

/// `assets/text/briefing.ron`: the contract shown before the descent.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BriefingText {
    /// The screen's headline.
    pub title: String,
    /// Body lines for the hand-built test sector.
    pub test_sector: Vec<String>,
    /// Body lines for a generated sector.
    pub generated_sector: Vec<String>,
    /// Body lines for a campaign's sector (Q248).
    pub campaign_sector: Vec<String>,
    /// `{tern}` in them: the *Tern*'s last dive, one line for each sector
    /// (Q328; past the last one, that one).
    pub tern: Vec<String>,
    /// `{bottle}` in them while the campaign's spare bottle of air is left
    /// (Q326).
    pub bottle_left: String,
    /// ... and once it has been used.
    pub bottle_used: String,
}

/// `line` with the campaign's numbers filled in: `{number}` (the sector,
/// counted from 1, at most `{sectors}`), `{sectors}`, `{dives}`, `{lost}`,
/// `{hauled}` (recorders brought up over all dives).
pub fn fill_campaign(line: &str, c: &CampaignStatus) -> String {
    line.replace(
        "{number}",
        &(c.sector.min(c.sectors.saturating_sub(1)) + 1).to_string(),
    )
    .replace("{sectors}", &c.sectors.to_string())
    .replace("{dives}", &c.dives.to_string())
    .replace("{lost}", &c.lost.to_string())
    .replace("{hauled}", &c.recorders.to_string())
}

impl BriefingText {
    /// The body for the test sector (`sector: None`) or generated sector
    /// `sector`, with `{recorders}` and `{sector}` filled in.
    pub fn body(&self, sector: Option<u32>, recorders: u32) -> Vec<String> {
        let lines = match sector {
            None => &self.test_sector,
            Some(_) => &self.generated_sector,
        };
        lines
            .iter()
            .map(|l| {
                let l = l.replace("{recorders}", &recorders.to_string());
                match sector {
                    Some(i) => l.replace("{sector}", &format!("{i:02}")),
                    None => l,
                }
            })
            .collect()
    }

    /// The body for the campaign's current sector, with `{recorders}` and
    /// the campaign's numbers ([`fill_campaign`]) and its `{bottle}` (Q326)
    /// and `{tern}` (Q328) filled in.
    pub fn campaign_body(&self, campaign: &CampaignStatus, recorders: u32) -> Vec<String> {
        let bottle = if campaign.bottle_used {
            &self.bottle_used
        } else {
            &self.bottle_left
        };
        let tern = (self.tern.get(campaign.sector as usize))
            .or(self.tern.last())
            .map_or("", String::as_str);
        self.campaign_sector
            .iter()
            .map(|l| l.replace("{recorders}", &recorders.to_string()))
            .map(|l| l.replace("{bottle}", bottle).replace("{tern}", tern))
            .map(|l| fill_campaign(&l, campaign))
            .collect()
    }
}

/// What the pilot is told about one way of dying.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CauseText {
    /// Shown as the dive ends (the dive screen's body during the death
    /// sequence).
    pub headline: String,
    /// The debrief's cause line.
    pub line: String,
}

/// `assets/text/debrief.ron`: the end of a dive.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DebriefText {
    /// The debrief's headline when the sub was lost.
    pub lost_title: String,
    /// The debrief's headline after an extraction.
    pub extracted_title: String,
    /// The extraction screen's headline.
    pub extraction_title: String,
    /// The extraction screen's line.
    pub extraction_line: String,
    /// The debrief's line after an extraction.
    pub extracted_line: String,
    /// The debrief's headline after an extraction short of the contract
    /// (P6-02: some recorders left behind).
    pub partial_title: String,
    /// The debrief's line after a partial extraction.
    pub partial_line: String,
    /// The debrief's headline after the pilot abandoned the dive (P6-04).
    pub abandoned_title: String,
    /// The debrief's line after the pilot abandoned the dive.
    pub abandoned_line: String,
    /// A campaign debrief's last line when it ended with the sub (Q326).
    pub campaign_over_line: String,
    /// A campaign debrief's last line when the dive cleared its sector and
    /// more are left (Q248; [`fill_campaign`], `{number}` is the next one).
    pub campaign_cleared_line: String,
    /// ... when the contract still stands (`{number}` is the same sector).
    pub campaign_stands_line: String,
    /// The debrief's headline when the last sector is cleared.
    pub campaign_complete_title: String,
    /// ... and its last line.
    pub campaign_complete_line: String,
    /// The browser edition's end (Q338): the last lines of the debrief of the
    /// last sector it holds.
    pub demo_over_lines: Vec<String>,
    /// The *Tern*'s last recorder (Q321): its screen's headline ...
    pub ending_title: String,
    /// ... and its transcript, one string per line ("" a blank line).
    pub ending_lines: Vec<String>,
    /// [`DiveEndCause::HullBreached`].
    pub hull_breached: CauseText,
    /// [`DiveEndCause::Listener`].
    pub listener: CauseText,
    /// [`DiveEndCause::O2Exhausted`].
    pub o2_exhausted: CauseText,
    /// [`DiveEndCause::Co2Blackout`].
    pub co2_blackout: CauseText,
    /// [`DiveEndCause::BatteryDead`].
    pub battery_dead: CauseText,
}

impl DebriefText {
    /// The text of `cause`.
    pub fn cause(&self, cause: DiveEndCause) -> &CauseText {
        match cause {
            DiveEndCause::HullBreached => &self.hull_breached,
            DiveEndCause::Listener => &self.listener,
            DiveEndCause::O2Exhausted => &self.o2_exhausted,
            DiveEndCause::Co2Blackout => &self.co2_blackout,
            DiveEndCause::BatteryDead => &self.battery_dead,
        }
    }
}

/// `assets/text/credits.ron`: the credits and third-party notices
/// (P6-04; the obligations are in `assets/LICENSES.md`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CreditsText {
    /// The screen's headline.
    pub title: String,
    /// Body lines as shown (empty strings are blank lines).
    pub lines: Vec<String>,
}

/// `assets/text/comms.ron`: what Moss says over the acoustic link (Q255;
/// P6-03 adds the story lines).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CommsText {
    /// Who is speaking, printed above a call.
    pub speaker: String,
    /// The call for a leg that ends at a point on the way. `{direction}` is
    /// the compass point from the last fix of the sub ("NORTH-EAST"),
    /// `{distance}` the rounded distance in metres and `{depth}` the
    /// point's charted depth in whole metres, in every call.
    pub leg_waypoint: String,
    /// The call for a leg that ends at a recorder (Q291). `{height}` is one
    /// of the three height lines below: where the recorder lies from the
    /// last fix.
    pub leg_recorder: String,
    /// `{height}` for a recorder below the fix; `{metres}` is how far, rounded.
    pub height_below: String,
    /// `{height}` for a recorder above the fix.
    pub height_above: String,
    /// `{height}` for a recorder level with the fix.
    pub height_level: String,
    /// The whole call when the fix is right over a recorder (`{metres}`
    /// above it), in place of `leg_recorder`.
    pub recorder_under: String,
    /// The whole call when the fix is right under a recorder.
    pub recorder_over: String,
    /// The whole call when the fix is on the recorder.
    pub recorder_here: String,
    /// Said before the call when Moss leads the sub to another recorder than
    /// before, with the old one still waiting (Q324).
    pub other_recorder: String,
    /// The call for a leg that ends at the buoy.
    pub leg_buoy: String,
    /// The leg ends at the drone with the bottle of air (Q326).
    pub leg_air: String,
    /// The drone is right under the fix.
    pub air_under: String,
    /// The drone is right above the fix.
    pub air_over: String,
    /// The fix is on the drone.
    pub air_here: String,
    /// Under the call, how old the fix it stands on is: `{age}` is whole
    /// seconds.
    pub fix: String,
    /// Shown in place of the fix while the link is down.
    pub link_down: String,
}

impl CommsText {
    /// `template` with a leg's numbers filled in.
    pub fn fill(template: &str, direction: &str, distance_m: u32, depth_m: i32) -> String {
        template
            .replace("{direction}", direction)
            .replace("{distance}", &distance_m.to_string())
            .replace("{depth}", &depth_m.to_string())
    }

    /// The call for a leg that ends at a recorder (Q291): the direction and
    /// distance over the ground as in every call, and how far the recorder
    /// lies below the fix (`down_m`; negative above, 0 level) in place of a
    /// depth. `distance_m` 0: the fix is right over, under or on it.
    pub fn recorder_call(
        &self,
        direction: &str,
        distance_m: u32,
        depth_m: i32,
        down_m: i32,
    ) -> String {
        let metres = down_m.unsigned_abs().to_string();
        let (height, on_top) = match down_m.signum() {
            1 => (&self.height_below, &self.recorder_under),
            -1 => (&self.height_above, &self.recorder_over),
            _ => (&self.height_level, &self.recorder_here),
        };
        let template = if distance_m == 0 {
            on_top
        } else {
            &self.leg_recorder
        };
        Self::fill(template, direction, distance_m, depth_m)
            .replace("{height}", height)
            .replace("{metres}", &metres)
    }

    /// [`recorder_call`](Self::recorder_call) for the drone with the bottle
    /// of air (Q326).
    pub fn air_call(&self, direction: &str, distance_m: u32, depth_m: i32, down_m: i32) -> String {
        let metres = down_m.unsigned_abs().to_string();
        let (height, on_top) = match down_m.signum() {
            1 => (&self.height_below, &self.air_under),
            -1 => (&self.height_above, &self.air_over),
            _ => (&self.height_level, &self.air_here),
        };
        let template = if distance_m == 0 {
            on_top
        } else {
            &self.leg_air
        };
        Self::fill(template, direction, distance_m, depth_m)
            .replace("{height}", height)
            .replace("{metres}", &metres)
    }

    /// The fix row for a fix `age_s` seconds old.
    pub fn fix_age(&self, age_s: u32) -> String {
        self.fix.replace("{age}", &age_s.to_string())
    }
}

/// All screen text in force. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct GameText {
    /// `briefing.ron`.
    pub briefing: BriefingText,
    /// `debrief.ron`.
    pub debrief: DebriefText,
    /// `credits.ron`.
    pub credits: CreditsText,
    /// `comms.ron`.
    pub comms: CommsText,
    /// `moss_lines.ron`: Moss's voiced lines.
    pub moss: crate::perception::MossLines,
}

impl Default for GameText {
    /// The built-in copies of the shipped files.
    fn default() -> Self {
        Self {
            briefing: parse_or_builtin("briefing", None, BRIEFING_RON),
            debrief: parse_or_builtin("debrief", None, DEBRIEF_RON),
            credits: parse_or_builtin("credits", None, CREDITS_RON),
            comms: parse_or_builtin("comms", None, COMMS_RON),
            moss: parse_or_builtin("moss_lines", None, MOSS_RON),
        }
    }
}

impl GameText {
    /// `<asset root>/assets/text`.
    pub fn default_dir() -> PathBuf {
        crate::files::base_path().join("assets").join("text")
    }

    /// Read the files in `dir`; each missing or bad one falls back to its
    /// built-in copy.
    pub fn load(dir: &Path) -> Self {
        let read = |name: &str| crate::files::read_to_string(&dir.join(format!("{name}.ron"))).ok();
        Self {
            briefing: parse_or_builtin("briefing", read("briefing").as_deref(), BRIEFING_RON),
            debrief: parse_or_builtin("debrief", read("debrief").as_deref(), DEBRIEF_RON),
            credits: parse_or_builtin("credits", read("credits").as_deref(), CREDITS_RON),
            comms: parse_or_builtin("comms", read("comms").as_deref(), COMMS_RON),
            moss: parse_or_builtin("moss_lines", read("moss_lines").as_deref(), MOSS_RON),
        }
    }
}

/// `text` parsed, else the built-in copy (which a test proves parses).
fn parse_or_builtin<T: DeserializeOwned + Default>(
    name: &str,
    text: Option<&str>,
    builtin: &str,
) -> T {
    if let Some(text) = text {
        match ron::from_str(text) {
            Ok(v) => return v,
            Err(e) => warn!("text: {name}.ron: {e}; using the built-in copy"),
        }
    }
    ron::from_str(builtin).unwrap_or_else(|e| {
        error!("text: the built-in {name}.ron does not parse: {e}");
        T::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_text_parses_and_fills_in() {
        let briefing: BriefingText = ron::from_str(BRIEFING_RON).expect("briefing.ron");
        let debrief: DebriefText = ron::from_str(DEBRIEF_RON).expect("debrief.ron");
        let comms: CommsText = ron::from_str(COMMS_RON).expect("comms.ron");
        assert_eq!(GameText::default().comms, comms);
        for line in [&comms.leg_waypoint, &comms.leg_buoy] {
            let said = CommsText::fill(line, "NORTH-EAST", 30, 3040);
            assert!(
                said.contains("NORTH-EAST") && said.contains("30") && said.contains("3040"),
                "{said}"
            );
            assert!(!said.contains('{'), "{said}");
        }
        // A recorder's call is relative (Q291): never a depth.
        for (distance, down, words) in [
            (30, 20, ["NORTH-EAST", "30", "20", "BELOW"]),
            (30, -15, ["NORTH-EAST", "30", "15", "ABOVE"]),
            (10, 0, ["NORTH-EAST", "10", "LEVEL", "RECORDER"]),
            (0, 20, ["UNDER", "20", "RECORDER", "DOWN"]),
            (0, -5, ["ABOVE", "5", "RECORDER", "UP"]),
            (0, 0, ["ON THE RECORDER", "ARM", "STILL", "RECORDER"]),
        ] {
            let said = comms.recorder_call("NORTH-EAST", distance, 3040, down);
            for word in words {
                assert!(said.contains(word), "{distance} {down}: {said}");
            }
            assert!(!said.contains('{') && !said.contains("3040"), "{said}");
            assert_eq!(said.contains("NORTH-EAST"), distance > 0, "{said}");
        }
        assert!(!comms.speaker.is_empty() && !comms.link_down.is_empty());
        assert!(comms.other_recorder.contains("ANOTHER RECORDER"));
        let age = comms.fix_age(42);
        assert!(age.contains("42") && !age.contains('{'), "{age}");
        assert_eq!(GameText::default().briefing, briefing);
        let test = briefing.body(None, 3);
        assert!(
            test.iter().any(|l| l.contains("RECOVER THE 3 RECORDERS")),
            "{test:?}"
        );
        let generated = briefing.body(Some(4), 3);
        assert!(
            generated.iter().any(|l| l.contains("SECTOR 04")),
            "{generated:?}"
        );
        for cause in [
            DiveEndCause::HullBreached,
            DiveEndCause::Listener,
            DiveEndCause::O2Exhausted,
            DiveEndCause::Co2Blackout,
            DiveEndCause::BatteryDead,
        ] {
            let t = debrief.cause(cause);
            assert!(!t.headline.is_empty() && !t.line.is_empty(), "{cause:?}");
        }
        assert!(!debrief.lost_title.is_empty() && !debrief.extracted_title.is_empty());
        assert!(!debrief.partial_title.is_empty() && !debrief.partial_line.is_empty());
        assert!(!debrief.abandoned_title.is_empty() && !debrief.abandoned_line.is_empty());
        let status = CampaignStatus {
            active: true,
            sector: 1,
            sectors: 3,
            dives: 4,
            lost: 2,
            recorders: 5,
            complete: false,
            ..CampaignStatus::default()
        };
        let campaign = briefing.campaign_body(&status, 3);
        assert!(
            campaign.iter().any(|l| l.contains("SECTOR 2 OF 3"))
                && campaign
                    .iter()
                    .any(|l| l.contains("RECOVER THE 3 RECORDERS"))
                && campaign
                    .iter()
                    .any(|l| l.contains("ONE") && l.contains("BOTTLE")),
            "{campaign:?}"
        );
        // Q328: the Tern's dive has a line of its own in each sector, and the
        // last recorder is not numbered against the nine brought up.
        let told: std::collections::BTreeSet<String> = (0..3)
            .map(|sector| {
                let body = briefing.campaign_body(&CampaignStatus { sector, ..status }, 3);
                assert!(!body.iter().any(|l| l.contains('{')), "{body:?}");
                body.iter()
                    .find(|l| l.contains("TERN"))
                    .expect("a line on the Tern")
                    .clone()
            })
            .collect();
        assert_eq!(told.len(), 3, "{told:?}");
        assert!(!debrief.ending_title.contains("FOUR"));
        let spent = CampaignStatus {
            bottle_used: true,
            ..status
        };
        let without = briefing.campaign_body(&spent, 3);
        assert!(
            without
                .iter()
                .any(|l| l.starts_with("NO DRONE LEFT") && l.contains("BOTTLE")),
            "{without:?}"
        );
        // More would not fit beside the map (Q314, Q324).
        for body in [&test, &generated, &campaign] {
            assert!(body.len() <= 8, "{body:?}");
        }
        for line in [
            &debrief.campaign_over_line,
            &debrief.campaign_cleared_line,
            &debrief.campaign_stands_line,
            &debrief.campaign_complete_title,
            &debrief.campaign_complete_line,
        ] {
            let filled = fill_campaign(line, &status);
            assert!(!filled.is_empty() && !filled.contains('{'), "{filled:?}");
        }
        assert_eq!(debrief.demo_over_lines.len(), 3);
        // A complete campaign's sector number stays within the campaign.
        let done = CampaignStatus {
            sector: 3,
            complete: true,
            ..status
        };
        assert_eq!(fill_campaign("{number}/{sectors}", &done), "3/3");
        let credits: CreditsText = ron::from_str(CREDITS_RON).expect("credits.ron");
        assert_eq!(GameText::default().credits, credits);
        let all = credits.lines.join("\n");
        // The notices assets/LICENSES.md obliges us to show (Q90, Q92).
        for must in [
            "Copyright (c) 2002 IRCAM (Institut de Recherche et Coordination Acoustique/Musique). All Rights Reserved",
            "LISTEN",
            "triple_buffer",
            "MPL-2.0",
            "VT323",
            "SIL Open Font License",
            "MOSS-SoundEffect",
            "Apache-2.0",
        ] {
            assert!(all.contains(must), "credits.ron lacks {must:?}");
        }
    }

    #[test]
    fn a_bad_or_missing_file_falls_back_to_the_built_in_copy() {
        let dir = std::env::temp_dir().join(format!("pinger-text-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp");
        std::fs::write(dir.join("briefing.ron"), "(title: \"CUSTOM\")").expect("write");
        std::fs::write(dir.join("debrief.ron"), "not ron").expect("write");
        let text = GameText::load(&dir);
        assert_eq!(text.briefing.title, "CUSTOM");
        assert_eq!(text.debrief, GameText::default().debrief);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
