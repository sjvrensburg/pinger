//! Moss speaking on the comms screen (2026-12-18): short voiced lines with a
//! talking-head clip, said when something the pilot can perceive happens.
//!
//! The lines and their triggers are text (`assets/text/moss_lines.ron`,
//! [`MossLines`]); [`MossComms`] is the state of who is saying what, stepped
//! once a fixed tick by [`derive_moss`] from perception data only:
//!
//! | Trigger | From |
//! |---|---|
//! | [`MossTrigger::DiveStart`] | `after_s` seconds into the dive |
//! | [`MossTrigger::RecorderAboard`] | the cargo count rising (`RecorderState::aboard`, on the cargo panel) |
//! | [`MossTrigger::RecorderInReach`] | the cargo lamp `in_reach` lit with the arm stowed (`HudCargo`, Q290); the line's `cooldown_s` keeps it from repeating |
//! | [`MossTrigger::LinkBack`] | the comms link returning ([`CommsDropout`] ending) |
//! | [`MossTrigger::ListenerWarning`] | a heard `listener.warning` cue, unless it is far off above: from above it must be at least `warning_near_db` loud (Q307) |
//! | [`MossTrigger::Strike`] | a damaging impact within `strike_after_warning_s` of a heard warning |
//! | [`MossTrigger::Struck`] | a damaging impact felt harder than the sub was moving, by `struck_over_tenths_mps` or more: something hit the sub (Q304). Whispered, like every call to go quiet |
//! | [`MossTrigger::Latcher`] | a heard `latcher.scrape` cue (a Latcher scrapes only while attached) |
//! | [`MossTrigger::Bump`] | any hull impact felt (the impact lamp), unless a strike or a [`MossTrigger::Struck`] says more. Several lines, by [`Mood`] (Q295) |
//! | [`MossTrigger::AirHalf`] | the O2 gauge falling to `air_half_pct` (Q285) |
//! | [`MossTrigger::AirWarning`] | an O2 alarm lighting (warning or worse, Q285) |
//! | [`MossTrigger::AirCritical`] | an O2 alarm reaching critical (Q285) |
//! | [`MossTrigger::TurnBack`] | the air left only just covering the way to the buoy: Moss turns the legs there (Q300, [`Guidance::turn`]) |
//! | [`MossTrigger::Co2Warning`] | CO2 warning: check the scrubber |
//! | [`MossTrigger::Co2Critical`] | critical CO2: scrubber on and return |
//! | [`MossTrigger::LowBattery`] | the battery alarm lighting (P6-03) |
//! | [`MossTrigger::BatteryCritical`] | the battery alarm reaching critical; the legs turn to the buoy with it (Q306) |
//! | [`MossTrigger::NoProgress`] | no headway toward the leg Moss called (its distance not `no_progress_m` shorter) for `no_progress_s` (Q285), and none of the causes below |
//! | [`MossTrigger::NoProgressHigh`] / [`MossTrigger::NoProgressLow`] | the same, with the last fix over a recorder (within `no_progress_over_m` on the ground) but `no_progress_height_m` or more above / below it (Q292) |
//! | [`MossTrigger::NoProgressAway`] | the same, with the called distance `no_progress_away_m` or more longer than its best: the sub is heading away (Q292) |
//! | [`MossTrigger::AmberLines`] | a ping's front has just lit `amber_min_cells` or more cells of the amber ghost contours within `amber_reach_m`, in plain view (Q314, [`super::amber`]). Not kept waiting behind another line: the amber fades in a second and a half, and the next ping lights it again |
//! | [`MossTrigger::NearLayer`] | the depth gauge within `near_layer_m` of a layer, before the dive's first crossing (Q323) |
//! | [`MossTrigger::ListenerHeard`] | a heard `listener.presence` cue (Q323) |
//! | [`MossTrigger::BottleCalled`] / [`MossTrigger::BottleWaiting`] / [`MossTrigger::BottleAboard`] | the cargo panel's air lamp changing (Q326) |
//! | [`MossTrigger::NoBottle`] | the pilot asking for air with the only bottle already called (`PilotAction::CallAir`, Q327): only then does Moss say that there is no other |
//! | [`MossTrigger::ExitFound`] | the last recorder coming aboard, and with it the hidden way out (Q326) |
//! | [`MossTrigger::Extract`] | the hull docking at the buoy (P6-03) |
//! | [`MossTrigger::HullLost`] / [`MossTrigger::AirLost`] | the dive's end (`dive_end` in the observation), `after_s` seconds later; from then on he says nothing else (Q351) |
//! | [`MossTrigger::Knock`] | a system fault lighting after a hard hit (Q286: sonar, thrusters or scrubber) |
//!
//! # Struck, not bumped (Q304)
//! The Listener's first bite comes before its warning, so it is no
//! [`MossTrigger::Strike`]; and it feels like a ram at 4 m/s
//! (`listener_body.ron` `contact_feel_speed_mps`) whatever the sub was
//! doing. On the lead's third dive the sub sat still, was bitten, and Moss
//! said "DAMMIT, PILOT!", a remark for bumping rock. A hit into rock is
//! never felt harder than the sub was moving, so a damaging hit felt
//! `struck_over_tenths_mps` or more above the speed gauge of the tick
//! before is something hitting the sub: Moss whispers one of the
//! [`MossTrigger::Struck`] lines, and no bump remark. A sub bitten at
//! nearly full speed still gets the bump remark: from the gauges the two
//! look the same.
//!
//! # He says less (Q327)
//! The lead, after the fourth dive: "we say too much", and the pauses
//! between sentences are too short. No line repeats what the pilot was told
//! before; the takes have 0.7 s between sentences, 0.5 s in whispered and
//! urgent ones. The story's lines are said in every campaign. The teaching
//! lines (`teach_until_sector`) are said in a player's first campaign and in
//! every other one after it, counted by [`Campaign::begun`], so that they
//! come back for one who has forgotten and leave the rest alone.
//!
//! [`Campaign::begun`]: crate::campaign::Campaign::begun
//!
//! # Variants, mood and the cool-off (Q295)
//! A trigger may have several lines. Of those that may be said, the one
//! said longest ago goes first (never said: first of all, in the file's
//! order), so he does not repeat himself. A line with a [`Mood`] is said
//! only in that mood, which follows the hull gauge: calm at
//! `tense_hull_pct` and above, dire below `dire_hull_pct`, tense between.
//! The file keeps the long, dry remarks for a sound hull and the short
//! ones for a failing one. `cooldown_s` counts from the last line **of the
//! same trigger**, whichever it was: one remark about a bump keeps every
//! other remark about a bump back.
//!
//! Moss is heard only while the link is up: a line in progress is cut when
//! the link drops, and lines that come up meanwhile are dropped (except
//! [`MossTrigger::LinkBack`], which is the link coming back). One line at a
//! time: a higher `priority` cuts in, a lower or equal one waits up to
//! `pending_max_s`.
//!
//! # Agent parity (ADR 0008)
//! The words are perception data: each line that starts is a `moss_said`
//! game event with its id and text (`agent::events`), the same words the
//! subtitle shows. The voice and the clip only present it (`audio::comms`,
//! `console`). Not hashed: it follows from hashed state and the text files.

use bevy::prelude::*;
use pinger_acoustics::phosphor::PhosphorTuning;
use pinger_acoustics::waveform::PingTuning;
use pinger_agent_protocol::{DiveEndCause, PilotAction};
use pinger_core::PingKind;
use pinger_core::units::FIXED_TICK_HZ;
use serde::Deserialize;

use pinger_vessel::Severity;

use super::amber::{Cone, contour_cells_lit};
use super::guidance::{Guidance, TurnBackCause};
use super::hearing::{Elevation, HearingState};
use super::hud::{HudState, SwitchLamp, WarningKind};
use super::impact::{ImpactObservation, ImpactSeverity};
use super::thermocline::CommsDropout;
use crate::command::CurrentCommands;
use crate::flow::GameText;
use crate::recorders::{AirLamp, RecorderState};
use crate::sim::SimTick;
use crate::tuning::Tuned;
use crate::wave::{PendingEmissions, WaveTick};

/// What makes Moss say a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum MossTrigger {
    /// The dive started (`after_s` later).
    DiveStart,
    /// A recorder came aboard.
    RecorderAboard,
    /// A recorder is within the arm's reach and the arm is stowed (Q290).
    RecorderInReach,
    /// The comms link came back after a thermocline crossing.
    LinkBack,
    /// The Listener's warning call was heard (from above only if near).
    ListenerWarning,
    /// A hit that hurt soon after a heard warning.
    Strike,
    /// A hit that hurt, felt harder than the sub was moving: something hit
    /// the sub (Q304).
    Struck,
    /// A Latcher's scrape was heard.
    Latcher,
    /// The hull hit something (Q286: Moss reacts to bumps).
    Bump,
    /// The O2 gauge fell to `air_half_pct`.
    AirHalf,
    /// An O2 alarm lit.
    AirWarning,
    /// An O2 alarm went critical.
    AirCritical,
    /// The air only just covers the way to the buoy, and the legs now lead
    /// there (Q300).
    TurnBack,
    /// The CO2 alarm lit: check the scrubber, not the oxygen supply.
    Co2Warning,
    /// The CO2 alarm went critical.
    Co2Critical,
    /// The battery alarm lit.
    LowBattery,
    /// The battery alarm went critical: the legs lead to the buoy (Q306).
    BatteryCritical,
    /// No headway toward the called leg for `no_progress_s`, for no
    /// reason Moss can name: check the approach.
    NoProgress,
    /// No headway: over the recorder, but well above it (Q292).
    NoProgressHigh,
    /// No headway: over the recorder, but well below it (Q292).
    NoProgressLow,
    /// No headway: the range to the leg's end is opening (Q292).
    NoProgressAway,
    /// A ping lit the amber contours of the rock above or below (Q314).
    AmberLines,
    /// The hull docked at the buoy.
    Extract,
    /// A hard hit knocked out a system (a fault lamp lit).
    Knock,
    /// Q323: the sub is within `near_layer_m` of a thermocline, before its
    /// first crossing of the dive (a state: said as soon as it can be).
    NearLayer,
    /// Q323: the Listener's movement (`listener.presence`) was heard.
    ListenerHeard,
    /// Q326: the pilot called for the spare bottle of air.
    BottleCalled,
    /// Q326: the drone waits with it.
    BottleWaiting,
    /// Q326: its air is aboard.
    BottleAboard,
    /// Q327: the pilot asks for a bottle with the only one already called.
    NoBottle,
    /// Q326: the whole contract is aboard, and with it the way out.
    ExitFound,
    /// Q351: the hull is gone, the pilot with it (`after_s` later).
    HullLost,
    /// Q351: the pilot has no air left to wake up with (`after_s` later).
    AirLost,
}

/// What Moss sees of the end of a dive (Q351).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiveOver {
    /// The fixed tick it ended on.
    pub tick: u64,
    /// His last line's trigger; `None` with the battery gone: no link.
    pub last: Option<MossTrigger>,
}

impl DiveOver {
    /// From what ended the dive.
    pub fn of(end: &crate::vessel::DiveEnded) -> Self {
        Self {
            tick: end.tick,
            last: match end.cause {
                DiveEndCause::HullBreached | DiveEndCause::Listener => Some(MossTrigger::HullLost),
                DiveEndCause::O2Exhausted | DiveEndCause::Co2Blackout => Some(MossTrigger::AirLost),
                DiveEndCause::BatteryDead => None,
            },
        }
    }
}

/// How things stand when a line is said (Q295): from the hull gauge, see
/// the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Mood {
    /// The hull is sound.
    Calm,
    /// It has taken real damage.
    Tense,
    /// It is failing.
    Dire,
}

/// One line. See `assets/text/moss_lines.ron`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MossLine {
    /// Its id: the voice file `audio/comms/<id>.wav`, the clip
    /// `art/comms/clips/<id>.png` and the `moss_said` event's `line`.
    pub id: String,
    /// When.
    pub trigger: MossTrigger,
    /// For [`MossTrigger::DiveStart`]: seconds into the dive; for the last
    /// lines (Q351): seconds after its end.
    #[serde(default)]
    pub after_s: u32,
    /// Said only in this mood (Q295); `None`: in any.
    #[serde(default)]
    pub mood: Option<Mood>,
    /// Said only on a campaign dive in this sector, counted from 0 (Q321:
    /// the story's line for that dive); `None`: on any dive. Given a higher
    /// `priority` than the generic line of its trigger, it replaces it.
    #[serde(default)]
    pub campaign_sector: Option<u32>,
    /// A teaching line (Q323): said on a campaign dive in a sector up to
    /// this one, counted from 0, and only in a player's first campaign and
    /// every other one after it (Q327, [`MossInputs::teaching`]). Outside a
    /// campaign only with `teach_single_dives`. `None`: not a teaching line.
    #[serde(default)]
    pub teach_until_sector: Option<u32>,
    /// A teaching line that is said on dives outside a campaign too (Q327).
    #[serde(default)]
    pub teach_single_dives: bool,
    /// Said only while the bottle of air is still to be called (`true`), or
    /// once it is used (`false`); `None`: whatever became of it (Q326).
    #[serde(default)]
    pub bottle_left: Option<bool>,
    /// What he says (the subtitle and the transcript).
    pub text: String,
    /// The take's length, milliseconds (how long the line holds the link).
    pub ms: u32,
    /// Frames in the clip, 0 for none.
    #[serde(default)]
    pub frames: u32,
    /// Higher cuts in on lower.
    #[serde(default)]
    pub priority: u8,
    /// At most once a dive.
    #[serde(default)]
    pub once_per_dive: bool,
    /// Least seconds since the last line of the same trigger (Q295: this
    /// line or another of its variants).
    #[serde(default)]
    pub cooldown_s: u32,
}

/// All of Moss's voiced lines (`moss_lines.ron`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct MossLines {
    /// How long after a heard warning a damaging hit counts as a strike, s.
    pub strike_after_warning_s: u32,
    /// Q307: a warning call heard from above counts only from this level,
    /// dB. The call leaves the Listener at 120 dB, so 92 dB is about 25 m
    /// of open water. At that range "above" may be a metre or two.
    #[serde(default = "default_warning_near_db")]
    pub warning_near_db: i16,
    /// How long a line may wait behind another, s.
    pub pending_max_s: u32,
    /// Level of the voice on the hull bus, dB (presentation only).
    #[serde(default)]
    pub voice_db: i32,
    /// [`MossTrigger::AirHalf`] at this O2 reading, percent.
    #[serde(default = "default_air_half_pct")]
    pub air_half_pct: u32,
    /// [`MossTrigger::NoProgress`] after this long without headway, s.
    #[serde(default = "default_no_progress_s")]
    pub no_progress_s: u32,
    /// Headway: the called leg's distance this much shorter than its best
    /// so far, metres.
    #[serde(default = "default_no_progress_m")]
    pub no_progress_m: u32,
    /// Q292: "over the recorder" for the height nudges: the fix within
    /// this of it on the ground, metres.
    #[serde(default = "default_no_progress_over_m")]
    pub no_progress_over_m: u32,
    /// Q292: the height nudges need the recorder this far below or above
    /// the fix, metres.
    #[serde(default = "default_no_progress_height_m")]
    pub no_progress_height_m: u32,
    /// Q292: "heading away": the called distance this much longer than
    /// its best so far, metres.
    #[serde(default = "default_no_progress_away_m")]
    pub no_progress_away_m: u32,
    /// Q295: the hull gauge at and above which the mood is calm, percent.
    #[serde(default = "default_tense_hull_pct")]
    pub tense_hull_pct: u32,
    /// Q295: the hull gauge below which the mood is dire, percent.
    #[serde(default = "default_dire_hull_pct")]
    pub dire_hull_pct: u32,
    /// Q304: a damaging hit felt this much harder than the sub was moving
    /// is [`MossTrigger::Struck`], tenths of a m/s.
    #[serde(default = "default_struck_over_tenths_mps")]
    pub struck_over_tenths_mps: u32,
    /// Q314: [`MossTrigger::AmberLines`] looks for amber contours this far
    /// from where a ping was fired, metres (a ping lights them well past it).
    #[serde(default = "default_amber_reach_m")]
    pub amber_reach_m: u32,
    /// Q314: fewer lit contour cells (1 m each) than this are too little to
    /// point at.
    #[serde(default = "default_amber_min_cells")]
    pub amber_min_cells: u32,
    /// Q323: `NearLayer` fires within this many metres of a thermocline.
    #[serde(default = "default_near_layer_m")]
    pub near_layer_m: u32,
    /// The lines.
    pub lines: Vec<MossLine>,
    /// Silent idle loops between lines (Q287; presentation only).
    #[serde(default)]
    pub idle: MossIdle,
}

/// Moss's silent idle loops (Q287): one short clip now and then while he is
/// not speaking, otherwise the still. Presentation only (`console::clips`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct MossIdle {
    /// Least seconds from one loop's start to the next.
    pub min_gap_s: u32,
    /// Most seconds from one loop's start to the next.
    pub max_gap_s: u32,
    /// The loops: their clip ids (`art/comms/clips/<id>.png`) and frames.
    pub clips: Vec<MossIdleClip>,
}

/// One idle loop.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MossIdleClip {
    /// The clip's id (its sheet's file stem).
    pub id: String,
    /// Frames in it.
    pub frames: u32,
}

fn default_warning_near_db() -> i16 {
    92
}

/// Whether a heard warning call is one Moss speaks up about (Q307): any that
/// is not from above, and from above one loud enough to be near. He goes by
/// what the hydrophone tells the pilot, never by the true range.
fn warning_counts(elevation: Elevation, level_db: i16, near_db: i16) -> bool {
    elevation != Elevation::Above || level_db >= near_db
}

fn default_air_half_pct() -> u32 {
    50
}

fn default_no_progress_s() -> u32 {
    75
}

fn default_no_progress_m() -> u32 {
    8
}

fn default_no_progress_over_m() -> u32 {
    20
}

fn default_no_progress_height_m() -> u32 {
    10
}

fn default_no_progress_away_m() -> u32 {
    15
}

fn default_struck_over_tenths_mps() -> u32 {
    15
}

fn default_amber_reach_m() -> u32 {
    45
}

fn default_amber_min_cells() -> u32 {
    12
}

fn default_near_layer_m() -> u32 {
    15
}

fn default_tense_hull_pct() -> u32 {
    70
}

fn default_dire_hull_pct() -> u32 {
    40
}

impl MossLines {
    /// The mood at hull gauge `hull_pct` (`None`: no gauges, calm).
    pub fn mood(&self, hull_pct: Option<f32>) -> Mood {
        match hull_pct {
            Some(h) if h < self.dire_hull_pct as f32 => Mood::Dire,
            Some(h) if h < self.tense_hull_pct as f32 => Mood::Tense,
            _ => Mood::Calm,
        }
    }
}

/// Why there is no headway on the called leg (Q292), from what the last
/// fix shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stuck {
    /// Over the recorder but well above it.
    High,
    /// Over the recorder but well below it.
    Low,
    /// The range is opening.
    Away,
    /// None of these: the approach itself.
    Approach,
}

/// A line being said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speaking {
    /// Index into [`MossLines::lines`].
    pub line: usize,
    /// The line's id.
    pub id: String,
    /// Its text.
    pub text: String,
    /// The tick it started.
    pub start_tick: u64,
    /// The first tick after it.
    pub end_tick: u64,
    /// Frames in its clip.
    pub frames: u32,
}

impl Speaking {
    /// Seconds into the line at `tick`.
    pub fn elapsed_s(&self, tick: u64) -> f32 {
        tick.saturating_sub(self.start_tick) as f32 / FIXED_TICK_HZ as f32
    }
}

/// What the triggers see on one tick (all perceived).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MossInputs {
    /// The comms link is up.
    pub link: bool,
    /// Recorders aboard.
    pub aboard: u32,
    /// The cargo lamp `in_reach` is lit and the arm is stowed.
    pub in_reach: bool,
    /// A `listener.warning` cue started this tick, not from above or loud
    /// enough to be near (Q307).
    pub warning_heard: bool,
    /// A damaging impact was felt this tick.
    pub damaging_hit: bool,
    /// A `latcher.scrape` cue started this tick.
    pub scrape_heard: bool,
    /// Any hull impact was felt this tick.
    pub hit: bool,
    /// How hard this tick's impact felt, m/s (`None`: no impact).
    pub hit_speed_mps: Option<f32>,
    /// The speed gauge, m/s (`None`: no gauges).
    pub speed_mps: Option<f32>,
    /// The O2 gauge, percent (`None`: no gauges).
    pub o2_pct: Option<f32>,
    /// The O2 alarm lit.
    pub air: Option<Severity>,
    /// Moss has turned the legs to the buoy because the air only just
    /// covers the way (Q300). A state: it stays set for the dive.
    pub turn_back: bool,
    /// The CO2 alarm, separate from the oxygen supply.
    pub co2: Option<Severity>,
    /// Keep routine chatter off the hydrophone while a threat is audible.
    pub threat_heard: bool,
    /// The battery alarm lit.
    pub battery: Option<Severity>,
    /// The leg Moss has called and its distance from the fix, metres.
    pub leg: Option<(u32, f32)>,
    /// On a recorder leg: how far the recorder lies below the fix, metres
    /// (negative: above it), as called (Q291).
    pub leg_down_m: Option<i32>,
    /// A ping has just lit enough of the amber contours to point at (Q314).
    pub amber_lit: bool,
    /// The hull is docked at the buoy.
    pub docked: bool,
    /// System fault lamps lit (sonar, thrusters, scrubber).
    pub faults: u8,
    /// The hull gauge, percent (`None`: no gauges).
    pub hull_pct: Option<f32>,
    /// The campaign sector of this dive, counted from 0 (`None`: not a
    /// campaign dive).
    pub campaign_sector: Option<u32>,
    /// This campaign is one that teaches: the player's first and every
    /// other one after it (Q327). Means nothing outside a campaign.
    pub teaching: bool,
    /// Within `near_layer_m` of a thermocline, none crossed yet this dive.
    pub near_layer: bool,
    /// A `listener.presence` cue started this tick.
    pub listener_heard: bool,
    /// The spare bottle of air, on the cargo panel (Q326).
    pub bottle: AirLamp,
    /// The pilot asked for it this tick (`PilotAction::CallAir`, Q327).
    pub air_asked: bool,
    /// The whole contract is aboard and the exit was hidden until then
    /// (Q326).
    pub exit_found: bool,
    /// The dive is over, and the pilot dead or dying (Q351).
    pub over: Option<DiveOver>,
}

/// Who is saying what. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct MossComms {
    /// The line being said, if any.
    pub speaking: Option<Speaking>,
    /// Lines said this dive, oldest first: (tick, line index).
    pub said: Vec<(u64, usize)>,
    /// The dive's first tick.
    dive_tick: Option<u64>,
    /// A line waiting for the current one to end: (line, tick it came up).
    pending: Option<(usize, u64)>,
    /// The tick the last warning was heard.
    last_warning: Option<u64>,
    /// Last tick's link and cargo count.
    last_link: Option<bool>,
    last_aboard: Option<u32>,
    /// Last tick's oxygen, CO2 and battery alarms, plus docking.
    last_o2: Option<f32>,
    last_air: Option<Severity>,
    last_co2: Option<Severity>,
    last_battery: Option<Severity>,
    last_docked: bool,
    last_faults: u8,
    last_bottle: AirLamp,
    last_exit: bool,
    /// Last tick's speed gauge (Q304: what the sub was doing before a hit).
    last_speed: Option<f32>,
    /// Headway on the called leg: (leg, best distance, tick of the last
    /// headway).
    headway: Option<(u32, f32, u64)>,
}

impl MossComms {
    /// A fresh state for a dive starting at `tick`.
    pub fn new(tick: u64) -> Self {
        Self {
            dive_tick: Some(tick),
            ..Self::default()
        }
    }

    /// The dive's first tick (`None` outside a dive).
    pub fn dive_tick(&self) -> Option<u64> {
        self.dive_tick
    }

    /// The line that started on `tick`, if one did.
    pub fn started_on(&self, tick: u64) -> Option<&Speaking> {
        self.speaking.as_ref().filter(|s| s.start_tick == tick)
    }

    fn said_last(&self, line: usize) -> Option<u64> {
        self.said
            .iter()
            .rev()
            .find(|(_, l)| *l == line)
            .map(|(t, _)| *t)
    }

    /// The last tick a line of `trigger` was said (any of its variants).
    fn said_last_of(&self, trigger: MossTrigger, lines: &MossLines) -> Option<u64> {
        self.said
            .iter()
            .rev()
            .find(|(_, l)| lines.lines.get(*l).is_some_and(|x| x.trigger == trigger))
            .map(|(t, _)| *t)
    }

    fn allowed(&self, line: usize, l: &MossLine, tick: u64, lines: &MossLines) -> bool {
        if l.once_per_dive && self.said_last(line).is_some() {
            return false;
        }
        // The cool-off is the trigger's, not the line's (Q295): a variant
        // does not get round it.
        self.said_last_of(l.trigger, lines)
            .is_none_or(|t| tick.saturating_sub(t) >= secs(l.cooldown_s))
    }

    /// One fixed tick. Returns the line that started, if any.
    pub fn step(&mut self, tick: u64, inp: MossInputs, lines: &MossLines) -> Option<&Speaking> {
        let dive_tick = *self.dive_tick.get_or_insert(tick);
        if let Some(over) = inp.over {
            return self.last_words(tick, over, inp.link, lines);
        }
        // What fired this tick.
        let link_back = self.last_link == Some(false) && inp.link;
        let more_aboard = self.last_aboard.is_some_and(|a| inp.aboard > a);
        if inp.warning_heard {
            self.last_warning = Some(tick);
        }
        let strike = inp.damaging_hit
            && self
                .last_warning
                .is_some_and(|w| tick.saturating_sub(w) <= secs(lines.strike_after_warning_s));
        // Q304: hit harder than the sub was moving.
        let struck = inp.damaging_hit
            && inp
                .hit_speed_mps
                .zip(self.last_speed)
                .is_some_and(|(felt, was)| {
                    felt >= was + lines.struck_over_tenths_mps as f32 / 10.0
                });
        let air_half = inp.o2_pct.is_some_and(|o2| {
            let half = lines.air_half_pct as f32;
            o2 <= half && self.last_o2.is_some_and(|was| was > half)
        });
        let air_warning = self.last_air.is_none() && inp.air.is_some();
        let air_critical = self.last_air.is_none_or(|a| a < Severity::Critical)
            && inp.air.is_some_and(|a| a >= Severity::Critical);
        let co2_warning = self.last_co2.is_none() && inp.co2.is_some();
        let co2_critical = self.last_co2.is_none_or(|a| a < Severity::Critical)
            && inp.co2.is_some_and(|a| a >= Severity::Critical);
        let low_battery = self.last_battery.is_none() && inp.battery.is_some();
        let battery_critical = self.last_battery.is_none_or(|a| a < Severity::Critical)
            && inp.battery.is_some_and(|a| a >= Severity::Critical);
        let extract = inp.docked && !self.last_docked;
        let knock = inp.faults > self.last_faults;
        // (A drone called for beside the start is there at once.)
        let bottle = |now| inp.bottle == now && self.last_bottle != now;
        let was_off = self.last_bottle == AirLamp::None;
        let bottle_called = bottle(AirLamp::Coming);
        let bottle_waiting = bottle(AirLamp::Waiting);
        let bottle_aboard = bottle(AirLamp::Spent) && !was_off;
        // Not the call that brings it: then the lamp was still "ready".
        let no_bottle = inp.air_asked
            && matches!(
                self.last_bottle,
                AirLamp::Coming | AirLamp::Waiting | AirLamp::Spent
            );
        let exit_found = inp.exit_found && !self.last_exit;
        let stuck = self.headway(tick, &inp, more_aboard, lines);
        self.last_link = Some(inp.link);
        self.last_aboard = Some(inp.aboard);
        self.last_o2 = inp.o2_pct;
        self.last_air = inp.air;
        self.last_co2 = inp.co2;
        self.last_battery = inp.battery;
        self.last_docked = inp.docked;
        self.last_faults = inp.faults;
        self.last_bottle = inp.bottle;
        self.last_exit = inp.exit_found;
        self.last_speed = inp.speed_mps;

        // Routine chatter yields to the hydrophone. Finish an already-started
        // safety instruction across a gauge threshold, rather than cutting a
        // word off as the scrubber starts to work. Pending alarms are rechecked.
        if self.speaking.as_ref().is_some_and(|s| {
            tick >= s.end_tick
                || !inp.link
                || (inp.threat_heard && routine(lines.lines[s.line].trigger))
        }) {
            self.speaking = None;
        }
        if !inp.link {
            self.pending = None;
            return None;
        }

        let fired = |t: MossTrigger, l: &MossLine| match t {
            MossTrigger::DiveStart => tick == dive_tick + secs(l.after_s),
            MossTrigger::RecorderAboard => more_aboard,
            // A state, not an edge: a line that could not be said on the
            // tick the lamp lit is still said while it stays lit.
            MossTrigger::RecorderInReach => inp.in_reach,
            MossTrigger::LinkBack => link_back,
            MossTrigger::ListenerWarning => inp.warning_heard,
            MossTrigger::Strike => strike,
            MossTrigger::Struck => struck,
            MossTrigger::Latcher => inp.scrape_heard,
            // A hit that Moss takes for something hitting the sub gets no
            // remark about the pilot's flying, now or once that line ends.
            MossTrigger::Bump => inp.hit && !struck,
            MossTrigger::AirHalf => air_half,
            MossTrigger::AirWarning => air_warning,
            MossTrigger::AirCritical => air_critical,
            // A state, not an edge: said once, as soon as it can be.
            MossTrigger::TurnBack => inp.turn_back,
            MossTrigger::Co2Warning => co2_warning,
            MossTrigger::Co2Critical => co2_critical,
            MossTrigger::LowBattery => low_battery,
            MossTrigger::BatteryCritical => battery_critical,
            MossTrigger::NoProgress => stuck == Some(Stuck::Approach),
            MossTrigger::NoProgressHigh => stuck == Some(Stuck::High),
            MossTrigger::NoProgressLow => stuck == Some(Stuck::Low),
            MossTrigger::NoProgressAway => stuck == Some(Stuck::Away),
            MossTrigger::AmberLines => inp.amber_lit,
            MossTrigger::Extract => extract,
            MossTrigger::Knock => knock,
            MossTrigger::NearLayer => inp.near_layer,
            MossTrigger::ListenerHeard => inp.listener_heard,
            MossTrigger::BottleCalled => bottle_called,
            MossTrigger::BottleWaiting => bottle_waiting,
            MossTrigger::BottleAboard => bottle_aboard,
            MossTrigger::NoBottle => no_bottle,
            MossTrigger::ExitFound => exit_found,
            // Said by `last_words`.
            MossTrigger::HullLost | MossTrigger::AirLost => false,
        };
        // The highest-priority line that fired and may be said. Ties: the
        // first, but of one trigger's variants the one said longest ago
        // (Q295; never said comes before any that was).
        let mood = lines.mood(inp.hull_pct);
        let mut best: Option<usize> = None;
        for (i, l) in lines.lines.iter().enumerate() {
            if fired(l.trigger, l)
                && l.mood.is_none_or(|m| m == mood)
                && l.campaign_sector
                    .is_none_or(|c| inp.campaign_sector == Some(c))
                && l.teach_until_sector
                    .is_none_or(|u| match inp.campaign_sector {
                        Some(c) => c <= u && inp.teaching,
                        None => l.teach_single_dives,
                    })
                && l.bottle_left.is_none_or(|left| {
                    inp.bottle == if left { AirLamp::Ready } else { AirLamp::Spent }
                })
                && relevant(l.trigger, &inp)
                && self.allowed(i, l, tick, lines)
                && best.is_none_or(|b| {
                    let held = &lines.lines[b];
                    l.priority > held.priority
                        || (l.priority == held.priority
                            && l.trigger == held.trigger
                            && self.said_last(i) < self.said_last(b))
                })
            {
                best = Some(i);
            }
        }
        if let Some(b) = best {
            let cuts_in = self
                .speaking
                .as_ref()
                .is_none_or(|s| lines.lines[b].priority > lines.lines[s.line].priority);
            if cuts_in {
                self.start(b, tick, lines);
                return self.speaking.as_ref();
            }
            // The amber is gone before a waiting line could point at it.
            let better = lines.lines[b].trigger != MossTrigger::AmberLines
                && self
                    .pending
                    .is_none_or(|(p, _)| lines.lines[b].priority > lines.lines[p].priority);
            if better {
                self.pending = Some((b, tick));
            }
        }
        // A waiting line, once the link is free.
        if self.speaking.is_none()
            && let Some((p, since)) = self.pending.take()
            && tick.saturating_sub(since) <= secs(lines.pending_max_s)
            && relevant(lines.lines[p].trigger, &inp)
            && self.allowed(p, &lines.lines[p], tick, lines)
        {
            self.start(p, tick, lines);
            return self.speaking.as_ref();
        }
        None
    }

    /// The dive is over (Q351): he stops whatever he was saying and says one
    /// line, `after_s` after the end, if the link is up. No leg, no advice.
    fn last_words(
        &mut self,
        tick: u64,
        over: DiveOver,
        link: bool,
        lines: &MossLines,
    ) -> Option<&Speaking> {
        self.pending = None;
        if self
            .speaking
            .as_ref()
            .is_some_and(|s| s.start_tick < over.tick || tick >= s.end_tick || !link)
        {
            self.speaking = None;
        }
        let line = lines
            .lines
            .iter()
            .position(|l| Some(l.trigger) == over.last && tick == over.tick + secs(l.after_s))?;
        if !link {
            return None;
        }
        self.start(line, tick, lines);
        self.speaking.as_ref()
    }

    /// Track headway on the called leg; the cause when there has been none
    /// for `no_progress_s` (the window then starts again). A new leg, a
    /// recovery or the link being down counts as headway: Moss judges only
    /// what he can see. On a recorder leg the height counts (Q292): coming
    /// down onto a recorder is headway, and hanging over it is not.
    fn headway(
        &mut self,
        tick: u64,
        inp: &MossInputs,
        recovered: bool,
        lines: &MossLines,
    ) -> Option<Stuck> {
        let Some((leg, ground)) = inp
            .leg
            .filter(|_| inp.link && !inp.docked && !inp.threat_heard)
        else {
            self.headway = None;
            return None;
        };
        let down = inp.leg_down_m.map(|d| d as f32);
        let dist = down.map_or(ground, |d| ground.hypot(d));
        let fresh = match self.headway {
            Some((l, best, _)) if l == leg && !recovered => {
                dist < best - lines.no_progress_m as f32
            }
            _ => true,
        };
        if fresh {
            self.headway = Some((leg, dist, tick));
            return None;
        }
        let (l, best, since) = self.headway?;
        if tick.saturating_sub(since) < secs(lines.no_progress_s) {
            return None;
        }
        self.headway = Some((l, best.min(dist), tick));
        let over = ground <= lines.no_progress_over_m as f32;
        let height = lines.no_progress_height_m as f32;
        Some(match down {
            Some(d) if over && d >= height => Stuck::High,
            Some(d) if over && d <= -height => Stuck::Low,
            _ if dist >= best + lines.no_progress_away_m as f32 => Stuck::Away,
            _ => Stuck::Approach,
        })
    }

    fn start(&mut self, line: usize, tick: u64, lines: &MossLines) {
        let l = &lines.lines[line];
        let ticks = (u64::from(l.ms) * FIXED_TICK_HZ as u64)
            .div_ceil(1000)
            .max(1);
        self.speaking = Some(Speaking {
            line,
            id: l.id.clone(),
            text: l.text.clone(),
            start_tick: tick,
            end_tick: tick + ticks,
            frames: l.frames,
        });
        self.said.push((tick, line));
    }
}

// Recheck queued advice: a restored scrubber must not get an old alarm,
// and routine reassurance must not cover a newly audible creature.
fn relevant(trigger: MossTrigger, inp: &MossInputs) -> bool {
    match trigger {
        MossTrigger::AirWarning => inp.air == Some(Severity::Warning),
        MossTrigger::AirCritical => inp.air.is_some_and(|s| s >= Severity::Critical),
        MossTrigger::LowBattery => inp.battery == Some(Severity::Warning),
        MossTrigger::BatteryCritical => inp.battery.is_some_and(|s| s >= Severity::Critical),
        MossTrigger::Co2Warning => inp.co2 == Some(Severity::Warning),
        MossTrigger::Co2Critical => inp.co2.is_some_and(|s| s >= Severity::Critical),
        MossTrigger::NoProgress
        | MossTrigger::NoProgressHigh
        | MossTrigger::NoProgressLow
        | MossTrigger::NoProgressAway => inp.leg.is_some() && !inp.threat_heard,
        MossTrigger::RecorderInReach => inp.in_reach && !inp.threat_heard,
        _ => !routine(trigger) || !inp.threat_heard,
    }
}

fn routine(trigger: MossTrigger) -> bool {
    matches!(
        trigger,
        MossTrigger::DiveStart
            | MossTrigger::RecorderAboard
            | MossTrigger::RecorderInReach
            | MossTrigger::LinkBack
            | MossTrigger::AirHalf
            | MossTrigger::AmberLines
            | MossTrigger::NearLayer
            | MossTrigger::NoProgress
            | MossTrigger::NoProgressHigh
            | MossTrigger::NoProgressLow
            | MossTrigger::NoProgressAway
    )
}

fn secs(s: u32) -> u64 {
    u64::from(s) * FIXED_TICK_HZ as u64
}

/// `OnEnter(Dive)`: a fresh state.
pub(super) fn reset_moss(tick: Res<SimTick>, mut moss: ResMut<MossComms>) {
    *moss = MossComms::new(tick.0);
}

/// `OnExit(Dive)`: nothing said.
pub(super) fn clear_moss(mut moss: ResMut<MossComms>) {
    *moss = MossComms::default();
}

/// `FixedUpdate`, in a dive, after the guidance (this tick's cues, impacts,
/// cargo and dropout): see the [module docs](self).
#[allow(clippy::too_many_arguments)]
pub(super) fn derive_moss(
    tick: Res<SimTick>,
    mut moss: ResMut<MossComms>,
    (text, commands, ended): (
        Option<Res<GameText>>,
        Res<CurrentCommands>,
        Option<Res<crate::vessel::DiveEnded>>,
    ),
    dropout: Res<CommsDropout>,
    impacts: Res<ImpactObservation>,
    hearing: Option<Res<HearingState>>,
    recorders: Option<Res<RecorderState>>,
    (hud, guidance, campaign, layers): (
        Option<Res<HudState>>,
        Option<Res<Guidance>>,
        Option<Res<crate::campaign::Campaign>>,
        (
            Option<Res<crate::trench::CurrentSector>>,
            Option<Res<super::thermocline::ThermoclineObservation>>,
        ),
    ),
    guidance_tuning: Res<Tuned<super::guidance::GuidanceTuning>>,
    (wave, pings, phosphor, ping_tuning): (
        Res<WaveTick>,
        Res<PendingEmissions>,
        Res<Tuned<PhosphorTuning>>,
        Res<Tuned<PingTuning>>,
    ),
) {
    let t = tick.0;
    let fallback;
    let lines = match text.as_deref() {
        Some(g) => &g.moss,
        None => {
            fallback = GameText::default().moss;
            &fallback
        }
    };
    let started = |sig: &'static str| {
        hearing
            .as_deref()
            .into_iter()
            .flat_map(|h| h.started_on(t))
            .filter(move |c| !c.is_self && c.signature_id == sig)
    };
    let called = guidance
        .as_deref()
        .and_then(|g| g.fix.as_ref())
        // A stale fix says nothing about current progress. Nor is
        // deliberately drifting with the thrusters off a failed approach.
        .filter(|f| f.link && f.fix_age_s(t) < guidance_tuning.0.stale_s)
        .filter(|_| {
            hud.as_deref()
                .is_some_and(|h| h.systems.thrusters == SwitchLamp::On)
        });
    let inp = MossInputs {
        link: !dropout.active(t),
        aboard: recorders.as_deref().map_or(0, RecorderState::aboard),
        in_reach: hud
            .as_deref()
            .and_then(|h| h.cargo)
            .is_some_and(|c| c.in_reach && c.arm == crate::recorders::ArmLamp::Idle),
        warning_heard: started("listener.warning")
            .any(|c| warning_counts(c.elevation, c.level_db, lines.warning_near_db)),
        damaging_hit: impacts
            .last
            .is_some_and(|f| f.tick == t && f.severity == ImpactSeverity::Damaging),
        scrape_heard: started("latcher.scrape").next().is_some(),
        hit: impacts.last.is_some_and(|f| f.tick == t),
        hit_speed_mps: impacts.last.filter(|f| f.tick == t).map(|f| f.speed_mps),
        speed_mps: hud.as_deref().map(|h| h.speed_mps),
        o2_pct: hud.as_deref().map(|h| h.o2_pct),
        air: hud.as_deref().and_then(|h| h.warning(WarningKind::Oxygen)),
        turn_back: guidance
            .as_deref()
            .and_then(|g| g.turn_back)
            .is_some_and(|t| t.cause == TurnBackCause::Air),
        co2: hud.as_deref().and_then(|h| h.warning(WarningKind::Co2)),
        threat_heard: hearing.as_deref().is_some_and(|h| {
            h.active().any(|c| {
                !c.is_self
                    && matches!(
                        c.signature_id,
                        "listener.presence" | "listener.warning" | "latcher.scrape"
                    )
            })
        }),
        battery: hud.as_deref().and_then(|h| h.warning(WarningKind::Battery)),
        leg: called.map(|f| (f.leg, f.called.distance_m as f32)),
        leg_down_m: called.and_then(|f| f.called.down_m),
        amber_lit: contour_cells_lit(&wave, &phosphor.ghost, lines.amber_reach_m as f32, |id| {
            let (_, p) = pings.recent.iter().find(|(i, _)| *i == id)?;
            (p.kind() == PingKind::Sweep).then(|| Cone {
                heading: p.heading(),
                cos_half: ping_tuning.sweep_half_angle_deg.to_radians().cos(),
            })
        }) >= lines.amber_min_cells.max(1),
        docked: recorders.as_deref().is_some_and(|r| r.docking()),
        faults: hud.as_deref().map_or(0, |h| {
            [
                WarningKind::SonarFault,
                WarningKind::ThrusterFault,
                WarningKind::ScrubberFault,
            ]
            .into_iter()
            .filter(|k| h.warning(*k).is_some())
            .count() as u8
        }),
        hull_pct: hud.as_deref().map(|h| h.hull_pct),
        campaign_sector: campaign
            .as_deref()
            .and_then(crate::campaign::Campaign::diving)
            .map(|r| r.sector),
        teaching: campaign.as_deref().is_some_and(|c| c.begun % 2 == 1),
        // The fathometer shows the layers, the gauge the depth: fair.
        near_layer: match (hud.as_deref(), layers.0.as_deref(), layers.1.as_deref()) {
            (Some(h), Some(sector), Some(crossed)) if crossed.count == 0 => sector
                .volume
                .thermoclines()
                .iter()
                .any(|l| (l.depth_m - h.depth_m).abs() <= lines.near_layer_m as f32),
            _ => false,
        },
        listener_heard: started("listener.presence").next().is_some(),
        exit_found: recorders
            .as_deref()
            .is_some_and(|r| r.exit_hidden && r.haul_complete()),
        bottle: hud
            .as_deref()
            .and_then(|h| h.cargo)
            .map_or(AirLamp::None, |c| c.air),
        air_asked: commands.0.pilot.actions.contains(&PilotAction::CallAir),
        over: ended.as_deref().map(DiveOver::of),
    };
    moss.step(t, inp, lines);
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: u64 = FIXED_TICK_HZ as u64;

    fn lines() -> MossLines {
        GameText::default().moss
    }

    fn up() -> MossInputs {
        MossInputs {
            link: true,
            bottle: AirLamp::Ready,
            ..MossInputs::default()
        }
    }

    fn id(m: &MossComms) -> Option<&str> {
        m.speaking.as_ref().map(|s| s.id.as_str())
    }

    #[test]
    fn a_near_warning_from_above_counts() {
        let near = GameText::default().moss.warning_near_db;
        assert_eq!(near, 92);
        let counts = |e, db| warning_counts(e, db, near);
        // Two skipped in the LLM round of 2026-12-21, at about 4 m.
        assert!(counts(Elevation::Above, 108) && counts(Elevation::Above, 92));
        assert!(!counts(Elevation::Above, 91), "far off above");
        assert!(counts(Elevation::Level, 60) && counts(Elevation::Below, 60));
    }

    #[test]
    fn the_shipped_lines_parse_and_cover_every_trigger() {
        let l = lines();
        for t in [
            MossTrigger::DiveStart,
            MossTrigger::RecorderAboard,
            MossTrigger::RecorderInReach,
            MossTrigger::LinkBack,
            MossTrigger::ListenerWarning,
            MossTrigger::Strike,
            MossTrigger::Struck,
            MossTrigger::Latcher,
            MossTrigger::Bump,
            MossTrigger::AirHalf,
            MossTrigger::AirWarning,
            MossTrigger::AirCritical,
            MossTrigger::TurnBack,
            MossTrigger::Co2Warning,
            MossTrigger::Co2Critical,
            MossTrigger::LowBattery,
            MossTrigger::BatteryCritical,
            MossTrigger::NoProgress,
            MossTrigger::NoProgressHigh,
            MossTrigger::NoProgressLow,
            MossTrigger::NoProgressAway,
            MossTrigger::AmberLines,
            MossTrigger::Extract,
            MossTrigger::Knock,
            MossTrigger::BottleCalled,
            MossTrigger::BottleWaiting,
            MossTrigger::BottleAboard,
            MossTrigger::NoBottle,
            MossTrigger::NearLayer,
            MossTrigger::ListenerHeard,
            MossTrigger::ExitFound,
            MossTrigger::HullLost,
            MossTrigger::AirLost,
        ] {
            assert!(l.lines.iter().any(|x| x.trigger == t), "{t:?}");
        }
        for x in &l.lines {
            assert!(!x.text.is_empty() && x.ms > 0, "{}", x.id);
        }
        let mut ids: Vec<&str> = l.lines.iter().map(|x| x.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), l.lines.len(), "ids are unique");
    }

    /// Q295: a bump has a remark in every mood, several in each; the long
    /// ones are for a sound hull, and the cool-off grows no shorter than
    /// half a minute.
    #[test]
    fn the_bump_remarks_cover_every_mood_and_shorten_as_the_hull_fails() {
        let l = lines();
        assert!(l.dire_hull_pct < l.tense_hull_pct && l.tense_hull_pct <= 100);
        assert_eq!(l.mood(None), Mood::Calm);
        assert_eq!(l.mood(Some(l.tense_hull_pct as f32)), Mood::Calm);
        assert_eq!(l.mood(Some(l.tense_hull_pct as f32 - 0.1)), Mood::Tense);
        assert_eq!(l.mood(Some(l.dire_hull_pct as f32)), Mood::Tense);
        assert_eq!(l.mood(Some(l.dire_hull_pct as f32 - 0.1)), Mood::Dire);
        let of = |m: Mood| -> Vec<&MossLine> {
            l.lines
                .iter()
                .filter(|x| x.trigger == MossTrigger::Bump && x.mood == Some(m))
                .collect()
        };
        let longest = |m: Mood| of(m).iter().map(|x| x.text.len()).max().unwrap_or(0);
        for m in [Mood::Calm, Mood::Tense, Mood::Dire] {
            // Two are enough never to say the same one twice running.
            assert!(of(m).len() >= 2, "{m:?}: {}", of(m).len());
            for x in of(m) {
                assert!(x.cooldown_s >= 30, "{}: {}", x.id, x.cooldown_s);
            }
        }
        assert!(
            l.lines
                .iter()
                .filter(|x| x.trigger == MossTrigger::Bump)
                .all(|x| x.mood.is_some()),
            "every bump remark names its mood"
        );
        assert!(longest(Mood::Calm) > longest(Mood::Tense));
        assert!(longest(Mood::Tense) > longest(Mood::Dire));
    }

    /// Q335: the game is published, so Moss says nothing stronger than
    /// "dammit".
    #[test]
    fn moss_does_not_swear() {
        for line in &lines().lines {
            for word in line.text.split(|c: char| !c.is_alphabetic()) {
                assert!(
                    !["SHIT", "FUCK", "FUCKING", "BASTARD", "BITCH"]
                        .contains(&word.to_uppercase().as_str()),
                    "{}: {}",
                    line.id,
                    line.text
                );
            }
        }
    }

    /// Q295: bumps one after another get one remark per cool-off, never
    /// the same one twice running, and the remarks follow the hull down.
    #[test]
    fn bump_remarks_vary_cool_off_and_follow_the_hull() {
        let l = lines();
        let hit = |hull: f32| MossInputs {
            hit: true,
            hull_pct: Some(hull),
            ..up()
        };
        let mood_of = |id: &str| {
            l.lines
                .iter()
                .find(|x| x.id == id)
                .and_then(|x| x.mood)
                .expect("a bump remark with a mood")
        };
        let mut m = MossComms::new(1_000_000);
        let mut said: Vec<(u64, String)> = Vec::new();
        // A bump every 5 s for 12 minutes while the hull goes 100 -> 10 %.
        let total = 720 * HZ;
        for t in (1..=total).step_by(5 * HZ as usize) {
            let hull = 100.0 - 90.0 * t as f32 / total as f32;
            // Between bumps nothing fires.
            if let Some(s) = m.step(t, hit(hull), &l) {
                assert_eq!(mood_of(&s.id), l.mood(Some(hull)), "{} at {hull}", s.id);
                said.push((t, s.id.clone()));
            }
            run(&mut m, t + 1, t + 5 * HZ - 1, up(), &l);
        }
        assert!(said.len() >= 12, "{said:?}");
        for w in said.windows(2) {
            assert_ne!(w[0].1, w[1].1, "the same remark twice running");
            assert!(w[1].0 - w[0].0 >= 30 * HZ, "{:?} then {:?}", w[0], w[1]);
        }
        // Every remark of a mood is used before one comes round again.
        let calm: Vec<&String> = said
            .iter()
            .map(|(_, id)| id)
            .filter(|id| mood_of(id) == Mood::Calm)
            .collect();
        let variants = l
            .lines
            .iter()
            .filter(|x| x.trigger == MossTrigger::Bump && x.mood == Some(Mood::Calm))
            .count();
        let first: std::collections::BTreeSet<&String> =
            calm.iter().take(variants).copied().collect();
        assert_eq!(first.len(), variants.min(calm.len()), "{calm:?}");
    }

    /// Q290: Moss says the recorder is in reach when the lamp lights, not
    /// again while it stays lit or soon after, never over a creature, and
    /// still says it when the link was busy on the tick the lamp lit.
    #[test]
    fn a_recorder_in_reach_is_announced_once_per_visit() {
        let l = lines();
        let reach = MossInputs {
            in_reach: true,
            ..up()
        };
        let line = l
            .lines
            .iter()
            .find(|x| x.trigger == MossTrigger::RecorderInReach)
            .expect("the in-reach line");
        assert!(
            line.cooldown_s >= 30,
            "it must not nag: {}",
            line.cooldown_s
        );
        let mut m = MossComms::new(1_000_000);
        m.step(1, up(), &l);
        assert_eq!(id(&m), None);
        m.step(2, reach, &l);
        assert_eq!(id(&m), Some("recorder_in_reach"));
        // Holding there past the line's end: said once.
        let end = m.speaking.as_ref().expect("the line").end_tick;
        run(&mut m, 3, end + 10 * HZ, reach, &l);
        assert_eq!(m.said.len(), 1);
        // Out and back in within the cooldown: silent. After it: said again.
        run(&mut m, end + 10 * HZ + 1, end + 12 * HZ, up(), &l);
        m.step(end + 12 * HZ + 1, reach, &l);
        assert_eq!(m.said.len(), 1);
        let later = end + secs(line.cooldown_s) + 1;
        run(&mut m, end + 12 * HZ + 2, later, up(), &l);
        m.step(later + 1, reach, &l);
        assert_eq!(id(&m), Some("recorder_in_reach"));
        assert_eq!(m.said.len(), 2);

        // Never over an audible creature.
        let mut m = MossComms::new(1_000_000);
        m.step(1, up(), &l);
        let hunted = MossInputs {
            threat_heard: true,
            ..reach
        };
        run(&mut m, 2, 5 * HZ, hunted, &l);
        assert!(m.said.is_empty());
        // The creature falls silent with the recorder still in reach.
        m.step(5 * HZ + 1, reach, &l);
        assert_eq!(id(&m), Some("recorder_in_reach"));

        // The lamp lights while a more urgent line holds the link: the
        // in-reach line follows it, however long that line runs.
        let mut m = MossComms::new(1_000_000);
        m.step(1, up(), &l);
        m.step(
            2,
            MossInputs {
                co2: Some(Severity::Critical),
                ..up()
            },
            &l,
        );
        assert_eq!(id(&m), Some("co2_critical"));
        let end = m.speaking.as_ref().expect("the alarm").end_tick;
        let both = MossInputs {
            co2: Some(Severity::Critical),
            ..reach
        };
        run(&mut m, 3, end - 1, both, &l);
        assert_eq!(id(&m), Some("co2_critical"));
        run(&mut m, end, end + 2, both, &l);
        assert_eq!(id(&m), Some("recorder_in_reach"));
    }

    #[test]
    fn routine_lines_do_not_cover_audible_threats_and_stale_alarms_expire() {
        let l = lines();
        let mut m = MossComms::new(1_000_000);
        m.step(1, up(), &l);
        m.step(
            2,
            MossInputs {
                warning_heard: true,
                threat_heard: true,
                ..up()
            },
            &l,
        );
        m.step(
            3,
            MossInputs {
                co2: Some(Severity::Warning),
                ..up()
            },
            &l,
        );
        // The warning queued behind the creature call, then the gauge recovered.
        let end = m.speaking.as_ref().expect("warning").end_tick;
        run(
            &mut m,
            4,
            end + 1,
            MossInputs {
                threat_heard: true,
                aboard: 1,
                ..up()
            },
            &l,
        );
        assert_eq!(m.said.len(), 1, "neither stale alarm nor congratulations");
        assert_eq!(id(&m), None);
    }

    #[test]
    fn routine_speech_yields_but_a_started_safety_instruction_finishes() {
        let l = lines();
        let mut m = MossComms::new(1_000_000);
        m.step(1, up(), &l);
        m.step(2, MossInputs { aboard: 1, ..up() }, &l);
        assert_eq!(id(&m), Some("recorder_aboard"));
        m.step(
            3,
            MossInputs {
                aboard: 1,
                threat_heard: true,
                ..up()
            },
            &l,
        );
        assert_eq!(id(&m), None);
        m.step(
            4,
            MossInputs {
                co2: Some(Severity::Critical),
                ..up()
            },
            &l,
        );
        assert_eq!(id(&m), Some("co2_critical"));
        let end = m.speaking.as_ref().expect("instruction").end_tick;
        run(
            &mut m,
            5,
            end - 1,
            MossInputs {
                co2: Some(Severity::Warning),
                ..up()
            },
            &l,
        );
        assert_eq!(
            id(&m),
            Some("co2_critical"),
            "finish the scrubber instruction"
        );
        m.step(end, up(), &l);
        assert_eq!(id(&m), None);
    }

    #[test]
    fn moss_opens_the_dive_after_a_few_seconds_and_only_once() {
        let l = lines();
        let after = secs(
            l.lines
                .iter()
                .find(|l| l.trigger == MossTrigger::DiveStart)
                .expect("opening line")
                .after_s,
        );
        let mut m = MossComms::new(100);
        for t in 100..100 + after {
            assert!(m.step(t, up(), &l).is_none());
        }
        assert_eq!(
            m.step(100 + after, up(), &l).map(|s| s.id.clone()),
            Some("dive_start".into())
        );
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        for t in 100 + after + 1..end + 5 * HZ {
            m.step(t, up(), &l);
        }
        assert_eq!(id(&m), None, "the line ends");
        assert_eq!(m.said.len(), 1);
    }

    /// Q321: on a campaign dive, the sector's story line opens it in place
    /// of the generic one; every sector has one, and no other dive hears it.
    #[test]
    fn a_campaign_dive_opens_on_its_sectors_story_line() {
        let l = lines();
        let opening = |sector: Option<u32>| {
            let mut m = MossComms::new(0);
            let inp = MossInputs {
                campaign_sector: sector,
                ..up()
            };
            let mut said = Vec::new();
            for t in 0..30 * HZ {
                if let Some(s) = m.step(t, inp, &l) {
                    said.push(s.id.clone());
                }
            }
            // The opening, not what the first dives teach later (Q323).
            said.retain(|id| !id.starts_with("teach_"));
            said
        };
        assert_eq!(opening(None), vec!["dive_start".to_string()]);
        let mut story = Vec::new();
        for sector in 0..3 {
            let said = opening(Some(sector));
            assert_eq!(said.len(), 1, "one opening line: {said:?}");
            let line = l
                .lines
                .iter()
                .find(|x| x.id == said[0])
                .expect("a shipped line");
            assert_eq!(line.trigger, MossTrigger::DiveStart);
            assert_eq!(line.campaign_sector, Some(sector), "{}", line.id);
            story.push(said[0].clone());
        }
        story.dedup();
        assert_eq!(story.len(), 3, "a line of its own for each sector");
        // Past the last sector (none written): the generic line.
        assert_eq!(opening(Some(9)), vec!["dive_start".to_string()]);
    }

    /// Q323, Q327: the teaching lines, each in its sectors only (the scope
    /// and the amber on the first campaign dive, the layer and the sub's hum
    /// on the first two), and only in the first and every other campaign.
    /// Outside a campaign, only the amber line.
    #[test]
    fn the_first_dives_teach_and_the_later_ones_do_not() {
        let l = lines();
        let said = |sector: Option<u32>, teaching: bool, near_layer: bool, listener: bool| {
            let mut m = MossComms::new(0);
            let mut out = Vec::new();
            for t in 0..120 * HZ {
                let inp = MossInputs {
                    campaign_sector: sector,
                    teaching,
                    amber_lit: t == 60 * HZ,
                    near_layer: near_layer && t > 100 * HZ,
                    listener_heard: listener && t == 110 * HZ,
                    threat_heard: listener && t >= 110 * HZ,
                    ..up()
                };
                if let Some(s) = m.step(t, inp, &l) {
                    out.push(s.id.clone());
                }
            }
            // The story, or the generic opening, is said every time.
            let opening = out.remove(0);
            assert_eq!(opening == "dive_start", sector.is_none(), "{opening}");
            out
        };
        assert_eq!(
            said(Some(0), true, true, false),
            ["teach_scope", "amber_lines", "teach_layer"]
        );
        assert_eq!(
            said(Some(0), true, false, true),
            ["teach_scope", "amber_lines", "teach_scrubber"]
        );
        assert_eq!(said(Some(1), true, true, false), ["teach_layer"]);
        assert_eq!(said(Some(1), true, false, true), ["teach_scrubber"]);
        assert!(said(Some(2), true, true, true).is_empty());
        // The second campaign, the fourth ...: only the story.
        for sector in 0..3 {
            assert!(said(Some(sector), false, true, true).is_empty());
        }
        assert_eq!(said(None, false, true, true), ["amber_lines"]);
    }

    /// Q327: Moss says there is no other bottle when the pilot asks for a
    /// second one, never on the call that brings the first, and not at each
    /// press of the key.
    #[test]
    fn asking_for_a_second_bottle_is_answered() {
        let l = lines();
        let with = |bottle: AirLamp, air_asked: bool| MossInputs {
            bottle,
            air_asked,
            ..up()
        };
        let mut m = MossComms::new(1_000_000);
        run(&mut m, 1, 5, up(), &l);
        // Asked too early (the air is not low enough): the lamp stays ready.
        assert!(run(&mut m, 6, 6, with(AirLamp::Ready, true), &l).is_empty());
        assert_eq!(
            run(&mut m, 7, 7, with(AirLamp::Coming, true), &l),
            ["bottle_called"]
        );
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        assert!(run(&mut m, 8, end, with(AirLamp::Coming, false), &l).is_empty());
        // Again, while it comes; held down or hammered, he says it once.
        assert_eq!(
            run(
                &mut m,
                end + 1,
                end + 15 * HZ,
                with(AirLamp::Coming, true),
                &l
            ),
            ["bottle_none"]
        );
        // And later, with the bottle long used.
        let t = end + 60 * HZ;
        run(&mut m, t, t + 10 * HZ, with(AirLamp::Spent, false), &l);
        let t = t + 11 * HZ;
        assert_eq!(
            run(&mut m, t, t, with(AirLamp::Spent, true), &l),
            ["bottle_none"]
        );
        // The rules before Q326 know no bottle.
        let mut m = MossComms::new(1_000_000);
        assert!(run(&mut m, 1, 9, with(AirLamp::None, true), &l).is_empty());
    }

    /// Q327: the shipped lines are short (the lead: "we say too much").
    #[test]
    fn no_line_runs_long() {
        // (`turn_back` belongs to the rules before Q326.)
        for x in lines().lines.iter().filter(|x| x.id != "turn_back") {
            let words = x.text.split_whitespace().count();
            assert!(words <= 14, "{}: {words} words", x.id);
            assert!(x.ms <= 6500, "{}: {} ms", x.id, x.ms);
        }
    }

    /// Q351: whatever he was saying, the pilot's end stops it; he says one
    /// line, and then nothing, whatever the gauges do.
    #[test]
    fn a_death_gets_one_last_line_and_then_silence() {
        for (cause, want) in [
            (DiveEndCause::HullBreached, Some("hull_lost")),
            (DiveEndCause::Listener, Some("hull_lost")),
            (DiveEndCause::O2Exhausted, Some("air_lost")),
            (DiveEndCause::Co2Blackout, Some("air_lost")),
            (DiveEndCause::BatteryDead, None),
        ] {
            let l = lines();
            let mut m = MossComms::new(0);
            // He is half way through the dive's first line.
            run(&mut m, 0, 240, up(), &l);
            assert!(m.speaking.is_some());
            let end = crate::vessel::DiveEnded { cause, tick: 241 };
            let over = MossInputs {
                over: Some(DiveOver::of(&end)),
                air: Some(Severity::Failure),
                hit: true,
                damaging_hit: true,
                ..up()
            };
            m.step(241, over, &l);
            assert_eq!(id(&m), None, "{cause:?}: he stops");
            let said = run(&mut m, 242, 1200, over, &l);
            assert_eq!(said, Vec::from_iter(want), "{cause:?}");
            // Not over a broken link.
            let mut m = MossComms::new(0);
            let said = run(
                &mut m,
                241,
                1200,
                MossInputs {
                    link: false,
                    ..over
                },
                &l,
            );
            assert!(said.is_empty(), "{cause:?}");
        }
    }

    #[test]
    fn a_strike_needs_a_warning_first_and_cuts_in() {
        let l = lines();
        let mut m = MossComms::new(0);
        let hit = MossInputs {
            damaging_hit: true,
            ..up()
        };
        m.step(10, hit, &l);
        assert_eq!(id(&m), None, "a hit with no warning is rock");
        m.step(
            20,
            MossInputs {
                warning_heard: true,
                ..up()
            },
            &l,
        );
        assert_eq!(id(&m), Some("listener_warning"));
        m.step(21, hit, &l);
        assert_eq!(id(&m), Some("strike"), "higher priority cuts in");
    }

    #[test]
    fn the_link_cuts_a_line_and_its_return_is_a_line() {
        let l = lines();
        let mut m = MossComms::new(0);
        m.step(5, MossInputs { aboard: 0, ..up() }, &l);
        m.step(6, MossInputs { aboard: 1, ..up() }, &l);
        assert_eq!(id(&m), Some("recorder_aboard"));
        m.step(
            7,
            MossInputs {
                aboard: 1,
                link: false,
                ..MossInputs::default()
            },
            &l,
        );
        assert_eq!(id(&m), None, "cut by the dropout");
        m.step(8, MossInputs { aboard: 1, ..up() }, &l);
        assert_eq!(id(&m), Some("link_back"));
    }

    #[test]
    fn a_lower_line_waits_then_is_said_or_dropped() {
        let l = lines();
        let mut m = MossComms::new(0);
        m.step(
            1,
            MossInputs {
                warning_heard: true,
                ..up()
            },
            &l,
        );
        assert_eq!(id(&m), Some("listener_warning"));
        // A recorder comes aboard meanwhile: it waits ...
        m.step(2, up(), &l);
        m.step(3, MossInputs { aboard: 1, ..up() }, &l);
        assert_eq!(id(&m), Some("listener_warning"));
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        let mut t = 4;
        while t <= end {
            m.step(t, MossInputs { aboard: 1, ..up() }, &l);
            t += 1;
        }
        // ... and is said when the link is free, if it is not too old.
        let waited = end - 3;
        let said = id(&m) == Some("recorder_aboard");
        assert_eq!(
            said,
            waited <= secs(l.pending_max_s),
            "waited {waited} ticks"
        );
    }

    #[test]
    fn a_cooldown_holds_a_repeat() {
        let l = lines();
        let mut m = MossComms::new(0);
        let warn = MossInputs {
            warning_heard: true,
            ..up()
        };
        m.step(1, warn, &l);
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        for t in 2..=end {
            m.step(t, up(), &l);
        }
        m.step(end + 1, warn, &l);
        assert_ne!(id(&m), Some("listener_warning"), "within the cooldown");
        let warnings = m
            .said
            .iter()
            .filter(|(_, i)| l.lines[*i].id == "listener_warning");
        assert_eq!(warnings.count(), 1);
    }

    /// Steps `m` from `from` to `to` (inclusive) with `inp`; the ids of the
    /// lines that started.
    fn run(m: &mut MossComms, from: u64, to: u64, inp: MossInputs, l: &MossLines) -> Vec<String> {
        (from..=to)
            .filter_map(|t| m.step(t, inp, l).map(|s| s.id.clone()))
            .collect()
    }

    #[test]
    fn the_air_lines_follow_the_gauges() {
        let l = lines();
        let mut m = MossComms::new(1_000_000);
        let gauges = |o2: f32, air: Option<Severity>| MossInputs {
            o2_pct: Some(o2),
            air,
            ..up()
        };
        assert!(run(&mut m, 10, 20, gauges(51.0, None), &l).is_empty());
        assert_eq!(run(&mut m, 21, 21, gauges(50.0, None), &l), ["air_half"]);
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        assert!(
            run(&mut m, 22, end, gauges(49.0, None), &l).is_empty(),
            "once"
        );
        let w = Some(Severity::Warning);
        assert_eq!(
            run(&mut m, end + 1, end + 1, gauges(29.0, w), &l),
            ["air_warning"]
        );
        // Critical cuts in on the warning (higher priority).
        let c = Some(Severity::Critical);
        assert_eq!(
            run(&mut m, end + 2, end + 2, gauges(14.0, c), &l),
            ["air_critical"]
        );
        // It does not repeat while the alarm stays critical.
        assert!(run(&mut m, end + 3, end + 10 * HZ, gauges(13.0, c), &l).is_empty());
    }

    /// Q304: a damaging hit felt harder than the sub was moving is
    /// something hitting the sub: a whispered line, never a bump remark.
    /// A ram at the sub's own speed stays a bump.
    #[test]
    fn a_hit_harder_than_the_sub_was_moving_is_not_called_a_bump() {
        let l = lines();
        let struck_ids: Vec<&str> = l
            .lines
            .iter()
            .filter(|x| x.trigger == MossTrigger::Struck)
            .map(|x| x.id.as_str())
            .collect();
        assert!(struck_ids.len() >= 2, "variants: {struck_ids:?}");
        let moving = |speed_mps: f32| MossInputs {
            speed_mps: Some(speed_mps),
            hull_pct: Some(100.0),
            ..up()
        };
        let hit = |speed_mps: f32, felt: f32| MossInputs {
            hit: true,
            damaging_hit: true,
            hit_speed_mps: Some(felt),
            ..moving(speed_mps)
        };
        // At rest, then a blow that feels like 4 m/s.
        let mut m = MossComms::new(1_000_000);
        assert!(run(&mut m, 10, 20, moving(0.0), &l).is_empty());
        let said = run(&mut m, 21, 21, hit(0.0, 4.0), &l);
        assert_eq!(said, [struck_ids[0]]);
        // No bump remark follows it, and the next blow gets another variant.
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        assert!(run(&mut m, 22, end + 25 * HZ, moving(0.0), &l).is_empty());
        let t = end + 25 * HZ + 1;
        assert_eq!(run(&mut m, t, t, hit(0.3, 4.0), &l), [struck_ids[1]]);
        // A ram at 3 m/s feels like 3 m/s: a bump (or the knock, not here).
        let mut m = MossComms::new(1_000_000);
        assert!(run(&mut m, 10, 20, moving(3.0), &l).is_empty());
        let said = run(&mut m, 21, 21, hit(3.0, 3.0), &l);
        assert_eq!(said.len(), 1);
        assert!(said[0].starts_with("bump_"), "{said:?}");
        // Bitten at full speed: the gauges cannot tell it from a ram.
        let mut m = MossComms::new(1_000_000);
        assert!(run(&mut m, 10, 20, moving(3.0), &l).is_empty());
        let said = run(&mut m, 21, 21, hit(3.0, 4.0), &l);
        assert!(said[0].starts_with("bump_"), "{said:?}");
        // After a heard warning the strike line says more.
        let mut m = MossComms::new(1_000_000);
        let warned = MossInputs {
            warning_heard: true,
            ..moving(0.0)
        };
        run(&mut m, 10, 10, warned, &l);
        let end = m.speaking.as_ref().expect("the warning line").end_tick;
        run(&mut m, 11, end, moving(0.0), &l);
        assert_eq!(run(&mut m, end + 1, end + 1, hit(0.0, 4.0), &l), ["strike"]);
    }

    /// Q300: the turn for the buoy is called once, as soon as the link is
    /// free, and the air warning no longer sends the sub to the buoy.
    #[test]
    fn the_turn_for_the_buoy_is_called_once() {
        let l = lines();
        let warning = l
            .lines
            .iter()
            .find(|x| x.id == "air_warning")
            .expect("line");
        assert!(
            !warning.text.contains("BACK TO THE BUOY"),
            "{}",
            warning.text
        );
        let mut m = MossComms::new(1_000_000);
        assert!(run(&mut m, 10, 20, up(), &l).is_empty());
        // A critical line is being said when the turn comes: it waits, and
        // is said when that one ends, however long it takes.
        let c = MossInputs {
            o2_pct: Some(14.0),
            air: Some(Severity::Critical),
            ..up()
        };
        assert_eq!(run(&mut m, 21, 21, c, &l), ["air_critical"]);
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        let turned = MossInputs {
            turn_back: true,
            ..c
        };
        assert!(run(&mut m, 22, end - 1, turned, &l).is_empty());
        assert_eq!(run(&mut m, end, end, turned, &l), ["turn_back"]);
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        assert!(
            run(&mut m, end, end + 60 * HZ, turned, &l).is_empty(),
            "once a dive"
        );
        // Not without the link.
        let mut m = MossComms::new(1_000_000);
        let down = MossInputs {
            link: false,
            turn_back: true,
            ..MossInputs::default()
        };
        assert!(run(&mut m, 10, 20, down, &l).is_empty());
        let back = MossInputs { link: true, ..down };
        assert!(run(&mut m, 21, 21 + 20 * HZ, back, &l).contains(&"turn_back".to_string()));
    }

    #[test]
    fn the_battery_and_the_dock_each_get_a_line() {
        let l = lines();
        let mut m = MossComms::new(1_000_000);
        run(&mut m, 1, 5, up(), &l);
        let low = MossInputs {
            battery: Some(Severity::Warning),
            ..up()
        };
        assert_eq!(run(&mut m, 6, 6, low, &l), ["low_battery"]);
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        run(&mut m, 7, end, low, &l);
        // Q306: critical, and the legs lead to the buoy.
        let low = MossInputs {
            battery: Some(Severity::Critical),
            ..up()
        };
        assert_eq!(run(&mut m, end + 1, end + 1, low, &l), ["battery_critical"]);
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        run(&mut m, end, end, low, &l);
        let docked = MossInputs {
            docked: true,
            ..low
        };
        assert_eq!(run(&mut m, end + 1, end + HZ, docked, &l), ["extract"]);
    }

    #[test]
    fn a_bump_is_remarked_on_but_a_strike_says_more() {
        let l = lines();
        let mut m = MossComms::new(1_000_000);
        let hit = MossInputs { hit: true, ..up() };
        let first = run(&mut m, 1, 1, hit, &l);
        assert_eq!(first.len(), 1);
        let said = l
            .lines
            .iter()
            .find(|x| x.id == first[0])
            .expect("the remark");
        assert_eq!(
            (said.trigger, said.mood),
            (MossTrigger::Bump, Some(Mood::Calm))
        );
        let end = m.speaking.as_ref().expect("speaking").end_tick;
        assert!(
            run(&mut m, 2, end + HZ, hit, &l).is_empty(),
            "the cooldown holds, for the other remarks too"
        );
        let warn = MossInputs {
            warning_heard: true,
            ..up()
        };
        let t = end + 2 * HZ;
        assert_eq!(run(&mut m, t, t, warn, &l), ["listener_warning"]);
        let strike = MossInputs {
            hit: true,
            damaging_hit: true,
            ..up()
        };
        assert_eq!(run(&mut m, t + 1, t + 1, strike, &l), ["strike"]);
    }

    #[test]
    fn going_nowhere_on_a_leg_gets_a_nudge_and_headway_does_not() {
        let l = lines();
        let window = secs(l.no_progress_s);
        let on_leg = |leg: u32, d: f32| MossInputs {
            leg: Some((leg, d)),
            ..up()
        };
        // Circling: the distance comes and goes but never gets shorter.
        let mut m = MossComms::new(1_000_000);
        let said: Vec<_> = (1..=window + 1)
            .filter_map(|t| {
                let d = 60.0 + 5.0 * ((t / HZ) % 3) as f32;
                m.step(t, on_leg(1, d), &l).map(|s| s.id.clone())
            })
            .collect();
        assert_eq!(said, ["no_progress"]);
        // Closing on the leg at a crawl (0.2 m/s): headway, no nudge.
        let mut m = MossComms::new(1_000_000);
        let said: Vec<_> = (1..=2 * window)
            .filter_map(|t| {
                let d = 200.0 - 0.2 * (t / HZ) as f32;
                m.step(t, on_leg(1, d), &l).map(|s| s.id.clone())
            })
            .collect();
        assert!(said.is_empty(), "{said:?}");
        // Q292: over a recorder but 20 m above it, pinging without coming
        // down: he says so. The same from below.
        for (down, want) in [(20, "no_progress_high"), (-15, "no_progress_low")] {
            let mut m = MossComms::new(1_000_000);
            let hanging = MossInputs {
                leg_down_m: Some(down),
                ..on_leg(1, 10.0)
            };
            assert_eq!(run(&mut m, 1, window + 1, hanging, &l), [want]);
        }
        // Coming down onto it is headway, though the ground distance holds.
        let mut m = MossComms::new(1_000_000);
        let said: Vec<_> = (1..=2 * window)
            .filter_map(|t| {
                let down = 60 - (t / (5 * HZ)) as i32;
                let inp = MossInputs {
                    leg_down_m: Some(down.max(0)),
                    ..on_leg(1, 10.0)
                };
                m.step(t, inp, &l).map(|s| s.id.clone())
            })
            .collect();
        assert!(said.is_empty(), "{said:?}");
        // Level with it and close, but not closing: the approach itself.
        let mut m = MossComms::new(1_000_000);
        let level = MossInputs {
            leg_down_m: Some(5),
            ..on_leg(1, 15.0)
        };
        assert_eq!(run(&mut m, 1, window + 1, level, &l), ["no_progress"]);
        // The range opening: he says the sub is heading the wrong way.
        let mut m = MossComms::new(1_000_000);
        let said: Vec<_> = (1..=window + 1)
            .filter_map(|t| {
                let d = 60.0 + 0.5 * (t / HZ) as f32;
                m.step(t, on_leg(1, d), &l).map(|s| s.id.clone())
            })
            .collect();
        assert_eq!(said, ["no_progress_away"]);
        // A new leg is headway too.
        let mut m = MossComms::new(1_000_000);
        let half = window / 2;
        let mut said = run(&mut m, 1, half, on_leg(1, 60.0), &l);
        said.extend(run(&mut m, half + 1, window + 2, on_leg(2, 60.0), &l));
        assert!(said.is_empty(), "{said:?}");
        // The link down: Moss sees nothing, so he does not nag.
        let mut m = MossComms::new(1_000_000);
        let down = MossInputs {
            link: false,
            ..on_leg(1, 60.0)
        };
        let mut said = run(&mut m, 1, window, down, &l);
        said.extend(run(&mut m, window + 1, window + 10, on_leg(1, 60.0), &l));
        assert_eq!(said, ["link_back"]);
    }

    #[test]
    fn a_knock_beats_the_bump_it_came_with() {
        let l = lines();
        let mut m = MossComms::new(1_000_000);
        run(&mut m, 1, 5, up(), &l);
        let knocked = MossInputs {
            hit: true,
            faults: 1,
            ..up()
        };
        assert_eq!(run(&mut m, 6, 6, knocked, &l), ["knock"]);
    }
}
