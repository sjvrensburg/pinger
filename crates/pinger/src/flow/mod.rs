//! The dive flow (P6-01): title → briefing → dive → (extraction) → debrief,
//! the death sequence, and the debrief's numbers.
//!
//! # Screens and commands (ADR 0008 R1, R3)
//! Every transition is a [`UiCommand`] latched in [`CurrentCommands`] (or a
//! rule of the dive itself), handled in `FixedUpdate`, so humans, agents and
//! replays move through the screens on the same ticks. What each screen shows
//! is data ([`crate::perception::screen`]); the renderer only draws it.
//!
//! | Screen ([`AppState`]) | Command | Goes to |
//! |---|---|---|
//! | `title` | `Select("new_campaign")`; `Advance` with no campaign in progress | `briefing` of a new campaign's first sector ([`crate::campaign`], Q248) |
//! | `title` | `Select("continue_campaign")`, `Advance` (a campaign is in progress) | `briefing` of its current sector |
//! | `title` | `Select("new_dive")` | `briefing` of a single dive |
//! | `title` | `Select("dive")` (quick dive, `--dive`) | `dive`, no briefing ([`crate::vessel::dive`]) |
//! | `title` | `Select("sandbox")` (`--sandbox`) | `sandbox` ([`crate::sandbox`]) |
//! | `briefing` | `Select("start_dive")`, `Advance` | `dive` (a generated sector loads first in the windowed game) |
//! | `briefing` | `Select("back")`, `Back` | `title` |
//! | `dive` | the dive ends ([`DiveEnded`]) | the death sequence, then `debrief` after `death_sequence_s` |
//! | `dive` | docked at the buoy ([`ExtractionRequested`], P6-02) | `extraction` |
//! | `extraction` | `Select("continue")`, `Advance`, or `extraction_s` pass | `debrief` |
//! | `debrief` | `Select("title")`, `Advance`, `Back` | `title` |
//! | `debrief` | `Select("new_dive")` | `briefing` |
//! | `debrief` (campaign, sectors left) | `Select("new_dive")`, `Advance` | `briefing` of the next sector, or of the same one if the contract stands |
//! | `debrief` (campaign over: the sub lost or the dive given up, Q326) | `Select("new_campaign")`, `Advance` | `briefing` of a new campaign |
//! | `debrief` (campaign complete) | `Select("play_recorder")`, `Advance` | the same, with the `recorder` menu over it (Q321: the *Tern*'s last recorder) |
//! | `dive` | `Select("abandon_dive")` (the pause menu, P6-04) | `debrief`, outcome `abandoned`, no death sequence |
//! | `dive` | `Select("quit_to_title")` (the pause menu; not offered in a campaign dive, which it gives up, Q326) | `title`, no debrief |
//!
//! The pause, settings, controls and credits menus are over these screens
//! and hold the clock while open ([`menu`], P6-04): `Select("pause")` in a
//! dive, `Select("settings")` / `Select("credits")` on the title.
//!
//! Unknown ids do nothing. A dive is never saved (review B5): every dive
//! starts fresh from the briefing or the title. Only the campaign's progress
//! between dives is kept ([`crate::campaign::store`]).
//!
//! # The death sequence
//! On the tick the dive ends ([`DiveEnded`], [`crate::vessel::dive_end`]) a
//! [`DeathSequence`] starts and runs `death_sequence_s` (`flow.ron`): the
//! sub drifts dark, the HUD says `DIVE OVER`, the dive screen's body carries
//! the cause's headline, and the cockpit dies around the pilot
//! ([`crate::death_scene`], Q351), the scope in the cause's [`DeathStyle`]
//! ([`crate::crt::death`]). A [`DeathSequenceStarted`] message goes out
//! once. Then the [`DiveReport`] is taken and the debrief shows.
//!
//! # Extraction
//! [`ExtractionRequested`] is inserted when the sub has docked at the buoy
//! with the contract aboard ([`crate::recorders`], P6-02, Q326). A dive
//! that has ended cannot be extracted. The [`DiveReport`] counts the
//! recorders aboard at the end (also when the sub was lost with them) and
//! is a `success` only for an extraction with all the contract's
//! recorders (open question Q124).
//!
//! # Determinism
//! [`DiveReport`] is hashed while it exists. The death sequence and the
//! screen timers are derived from hashed state ([`DiveEnded`], the tick, the
//! tunables) and the command log.

pub mod menu;
pub mod text;

use bevy::prelude::*;
use pinger_agent_protocol::{DebriefReport, DiveEndCause, DiveOutcome, UiCommand};
use pinger_core::StableHasher;
use pinger_core::units::FIXED_TICK_HZ;
use serde::{Deserialize, Serialize};

pub use menu::{Menu, MenuOverlay, MenuPlugin, clock_held};
pub use text::{BriefingText, CauseText, CommsText, CreditsText, DebriefText, GameText};

use crate::campaign::{CONTINUE_CAMPAIGN_ID, Campaign, NEW_CAMPAIGN_ID};
use crate::command::CurrentCommands;
use crate::determinism::{DeterminismSystems, StateHash};
use crate::sim::SimTick;
use crate::state::AppState;
use crate::trench::sector::hold_dive_for_generation;
use crate::tuning::Tuned;
use crate::vessel::{DiveEnded, Vessel, VesselSystems};

/// Title and debrief: open the briefing.
pub const NEW_DIVE_ID: &str = "new_dive";
/// Briefing: begin the descent.
pub const START_DIVE_ID: &str = "start_dive";
/// Briefing: back to the title.
pub const BACK_ID: &str = "back";
/// Extraction: skip to the debrief.
pub const CONTINUE_ID: &str = "continue";
/// Debrief: back to the title.
pub const TITLE_ID: &str = "title";

/// Most seconds a timed screen may be set to.
const MAX_SCREEN_S: f32 = 60.0;

/// Most sectors a campaign may be set to.
const MAX_CAMPAIGN_SECTORS: u32 = 99;

/// Timings of the flow and the look of the death sequence
/// (`assets/tuning/flow.ron`). Recorded and hashed like every tunable.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FlowTuning {
    /// How long the death sequence runs before the debrief, game seconds.
    pub death_sequence_s: f32,
    /// How long the extraction screen shows before the debrief (unless
    /// skipped), game seconds.
    pub extraction_s: f32,
    /// A hull breach this soon after a Listener's hit took hull is the
    /// Listener's ([`DiveEndCause::Listener`]), game seconds (open question
    /// Q109).
    pub listener_blame_s: f32,
    /// Recorders the contract asks for (the briefing's `{recorders}`, the
    /// debrief's total). P6-02 places them.
    pub recorders_contract: u32,
    /// Sectors in a campaign ([`crate::campaign`], Q248): clearing this many
    /// completes it.
    pub campaign_sectors: u32,
    /// A lost sub or a dive given up ends the campaign (Q326). Tunables
    /// without this field are a recording from before it, and mean `false`.
    #[serde(default = "before_q326")]
    pub loss_ends_campaign: bool,
    /// The browser edition (Q338, `--demo`): only this many of the campaign's
    /// sectors can be dived, then its debrief points to the full game. 0: the
    /// whole campaign.
    pub demo_sectors: u32,
    /// The CRT side of the death sequence.
    pub death_look: DeathLook,
}

/// [`FlowTuning::loss_ends_campaign`] of tunables that do not say.
fn before_q326() -> bool {
    false
}

impl Default for FlowTuning {
    fn default() -> Self {
        Self {
            death_sequence_s: crate::death_scene::SCENE_S,
            extraction_s: 3.0,
            listener_blame_s: 3.0,
            recorders_contract: 3,
            campaign_sectors: 3,
            loss_ends_campaign: true,
            demo_sectors: 0,
            death_look: DeathLook::default(),
        }
    }
}

/// How the CRT composite dies ([`crate::crt::death`]). Flicker is never
/// raised (photosensitivity, review B6).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeathLook {
    /// [`DeathStyle::Static`]: the noise floor rises to this (`crt.ron`
    /// `noise_intensity` scale) while the picture fades under it.
    pub static_noise: f32,
    /// [`DeathStyle::Fade`]: the vignette closes in to this
    /// (`vignette_intensity` scale) while the picture dims.
    pub fade_vignette: f32,
    /// [`DeathStyle::Collapse`]: the share of the sequence the picture takes
    /// to shrink to a dot; the dot then fades.
    pub collapse_share: f32,
}

impl Default for DeathLook {
    fn default() -> Self {
        Self {
            static_noise: 0.7,
            fade_vignette: 6.0,
            collapse_share: 0.6,
        }
    }
}

impl FlowTuning {
    /// This game holds only the campaign's first sectors (Q338).
    pub fn demo(&self) -> bool {
        self.demo_sectors > 0
    }

    /// The sectors that can be dived: the campaign's, or the demo's.
    pub fn open_sectors(&self) -> u32 {
        if self.demo() {
            self.demo_sectors.min(self.campaign_sectors)
        } else {
            self.campaign_sectors
        }
    }

    /// Reject values the flow cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("death_sequence_s", self.death_sequence_s),
            ("extraction_s", self.extraction_s),
            ("listener_blame_s", self.listener_blame_s),
        ] {
            if !(v.is_finite() && (0.0..=MAX_SCREEN_S).contains(&v)) {
                return Err(format!("{name} {v} outside [0, {MAX_SCREEN_S}] s"));
            }
        }
        if !(1..=MAX_CAMPAIGN_SECTORS).contains(&self.campaign_sectors) {
            return Err(format!(
                "campaign_sectors {} outside [1, {MAX_CAMPAIGN_SECTORS}]",
                self.campaign_sectors
            ));
        }
        let l = &self.death_look;
        for (name, v) in [
            ("death_look.static_noise", l.static_noise),
            ("death_look.fade_vignette", l.fade_vignette),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{name} {v} must be finite and >= 0"));
            }
        }
        if !(l.collapse_share.is_finite() && l.collapse_share > 0.0 && l.collapse_share <= 1.0) {
            return Err(format!(
                "death_look.collapse_share {} outside (0, 1]",
                l.collapse_share
            ));
        }
        Ok(())
    }

    /// The death sequence, whole ticks.
    pub fn death_ticks(&self) -> u64 {
        secs_to_ticks(self.death_sequence_s)
    }

    /// The extraction screen, whole ticks.
    pub fn extraction_ticks(&self) -> u64 {
        secs_to_ticks(self.extraction_s)
    }

    /// The Listener blame window, whole ticks.
    pub fn listener_blame_ticks(&self) -> u64 {
        secs_to_ticks(self.listener_blame_s)
    }
}

fn secs_to_ticks(s: f32) -> u64 {
    (f64::from(s.max(0.0)) * FIXED_TICK_HZ).round() as u64
}

/// How the scope dies for a cause (presentation; open question Q110).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeathStyle {
    /// Static floods the scope as the picture goes (hull breach, the
    /// Listener).
    Static,
    /// The picture dims and the dark closes in from the edges (O2, CO2: the
    /// pilot passes out).
    Fade,
    /// The picture shrinks to a dot and goes out, like a CRT losing power
    /// (battery dead).
    Collapse,
}

impl DeathStyle {
    /// The style of `cause`.
    pub fn of(cause: DiveEndCause) -> Self {
        match cause {
            DiveEndCause::HullBreached | DiveEndCause::Listener => Self::Static,
            DiveEndCause::O2Exhausted | DiveEndCause::Co2Blackout => Self::Fade,
            DiveEndCause::BatteryDead => Self::Collapse,
        }
    }
}

/// The death sequence running (perception data, in a dive that has ended):
/// what the CRT, the console and the audio play.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeathSequence {
    /// Why the dive ended.
    pub cause: DiveEndCause,
    /// The look.
    pub style: DeathStyle,
    /// The tick the dive ended.
    pub started_tick: u64,
    /// Ticks since then.
    pub elapsed_ticks: u64,
    /// Its whole length, ticks (`death_sequence_s`).
    pub duration_ticks: u64,
}

impl DeathSequence {
    /// How far it has run, `[0, 1]`.
    pub fn progress(&self) -> f32 {
        if self.duration_ticks == 0 {
            1.0
        } else {
            (self.elapsed_ticks as f32 / self.duration_ticks as f32).clamp(0.0, 1.0)
        }
    }
}

/// Sent once when a death sequence starts (the scene itself follows
/// [`DeathSequence`], so that a replay can begin in the middle of it).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeathSequenceStarted {
    /// Why the dive ended.
    pub cause: DiveEndCause,
    /// The look the CRT plays.
    pub style: DeathStyle,
    /// The tick the dive ended.
    pub tick: u64,
    /// The sequence's length, ticks.
    pub duration_ticks: u64,
}

/// Ends a dive by extraction: inserted when the sub has docked at the buoy
/// with recorders aboard ([`crate::recorders`], P6-02; tests may insert it
/// too). Ignored once the dive has ended; removed on entering a dive.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExtractionRequested {
    /// Recorders aboard.
    pub recorders: u32,
}

/// When the current dive's descent began: the tick its first tick follows.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiveClock {
    /// [`SimTick`] on entering the dive.
    pub started_tick: u64,
}

/// When the extraction screen was entered.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractionClock {
    /// [`SimTick`] on entering it.
    pub entered_tick: u64,
}

/// The finished dive, for the extraction and debrief screens. Taken when
/// the dive is left; removed on starting the next one.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Deref)]
pub struct DiveReport(pub DebriefReport);

impl DiveReport {
    /// Feed into a checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        let r = &self.0;
        let outcome: u8 = match r.outcome {
            DiveOutcome::Lost => 0,
            DiveOutcome::Extracted => 1,
            DiveOutcome::Abandoned => 2,
        };
        h.write(&[outcome, r.cause.map_or(255, cause_code)])
            .write_u64(u64::from(r.duration_s))
            .write_f32s(&[r.hull_pct])
            .write_u64(u64::from(r.recorders_recovered))
            .write_u64(u64::from(r.recorders_total))
            .write_bool(r.success);
    }
}

/// A cause's code in checksums (stable: append new causes).
pub fn cause_code(cause: DiveEndCause) -> u8 {
    match cause {
        DiveEndCause::HullBreached => 0,
        DiveEndCause::O2Exhausted => 1,
        DiveEndCause::Co2Blackout => 2,
        DiveEndCause::BatteryDead => 3,
        DiveEndCause::Listener => 4,
    }
}

/// The report of a dive that began at `started_tick` and ends at `end_tick`,
/// with `recorders_recovered` aboard. A success is an extraction with every
/// recorder the contract asks for (P6-02, open question Q124).
pub fn report(
    outcome: DiveOutcome,
    cause: Option<DiveEndCause>,
    started_tick: u64,
    end_tick: u64,
    hull_pct: f64,
    recorders_recovered: u32,
    flow: &FlowTuning,
) -> DebriefReport {
    DebriefReport {
        outcome,
        cause,
        duration_s: (end_tick.saturating_sub(started_tick) as f64 / FIXED_TICK_HZ) as u32,
        hull_pct: hull_pct.clamp(0.0, 100.0).round() as f32,
        recorders_recovered,
        recorders_total: flow.recorders_contract,
        success: outcome == DiveOutcome::Extracted
            && flow.recorders_contract > 0
            && recorders_recovered >= flow.recorders_contract,
    }
}

/// The flow's systems in `FixedUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum FlowSystems {
    /// Screen commands and the dive's end: after [`VesselSystems::Step`]
    /// (so a dive that ended this tick starts its sequence this tick).
    Rules,
}

/// The dive flow. Part of [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct FlowPlugin;

impl Plugin for FlowPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(GameText::load(&GameText::default_dir()))
            .add_plugins(MenuPlugin)
            .add_message::<DeathSequenceStarted>()
            .configure_sets(
                FixedUpdate,
                FlowSystems::Rules
                    .after(VesselSystems::Step)
                    .after(crate::command::CommandSystems::Latch),
            )
            .add_systems(OnEnter(AppState::Title), forget_dive)
            .add_systems(OnEnter(AppState::Briefing), forget_dive)
            .add_systems(OnEnter(AppState::Dive), start_dive_clock)
            .add_systems(OnExit(AppState::Dive), end_death_sequence)
            .add_systems(OnEnter(AppState::Extraction), start_extraction_clock)
            .add_systems(
                FixedUpdate,
                (
                    title_rules.run_if(in_state(AppState::Title)),
                    // In the briefing nothing of a dive runs, and the wave is
                    // idle; what does is ordered in `crate::order`.
                    briefing_rules
                        .ambiguous_with_all()
                        .run_if(in_state(AppState::Briefing)),
                    dive_rules.run_if(in_state(AppState::Dive)),
                    extraction_rules.run_if(in_state(AppState::Extraction)),
                    debrief_rules
                        // Moss talks in a dive only.
                        .ambiguous_with(crate::perception::PerceptionSystems::Moss)
                        .run_if(in_state(AppState::Debrief)),
                )
                    .chain()
                    .in_set(FlowSystems::Rules),
            )
            .add_systems(
                FixedLast,
                hash_report.in_set(DeterminismSystems::Contribute),
            );
    }
}

/// This tick's UI commands.
fn ui(cmds: &CurrentCommands) -> &[UiCommand] {
    &cmds.ui
}

/// `Select { id }` with this id, or (when `advance`) `Advance`, this tick.
fn chose(cmds: &[UiCommand], id: &str, advance: bool) -> bool {
    cmds.iter().any(|c| match c {
        UiCommand::Select { id: s } => s == id,
        UiCommand::Advance => advance,
        _ => false,
    })
}

/// `Select("back")` or `Back` this tick.
fn went_back(cmds: &[UiCommand], back_id: &str) -> bool {
    cmds.iter().any(|c| match c {
        UiCommand::Select { id } => id == back_id,
        UiCommand::Back => true,
        _ => false,
    })
}

/// `OnEnter(Title | Briefing)`: the last dive is over and done with.
fn forget_dive(mut commands: Commands) {
    commands.remove_resource::<DiveReport>();
    commands.remove_resource::<DiveEnded>();
    commands.remove_resource::<ExtractionRequested>();
}

/// `OnEnter(Dive)`: the descent begins; a fresh dive has no report.
fn start_dive_clock(mut commands: Commands, tick: Res<SimTick>) {
    commands.insert_resource(DiveClock {
        started_tick: tick.0,
    });
    commands.remove_resource::<DiveReport>();
    commands.remove_resource::<ExtractionRequested>();
}

/// `OnExit(Dive)`.
fn end_death_sequence(mut commands: Commands) {
    commands.remove_resource::<DeathSequence>();
}

/// `OnEnter(Extraction)`.
fn start_extraction_clock(mut commands: Commands, tick: Res<SimTick>) {
    commands.insert_resource(ExtractionClock {
        entered_tick: tick.0,
    });
}

/// `FixedUpdate` (title): open the briefing, of the campaign in progress
/// (`continue_campaign`), of a new one (`new_campaign`), or of a single
/// dive (`new_dive`). `Advance` is the title's first item: the campaign in
/// progress if there is one, else a new one.
fn title_rules(
    cmds: Res<CurrentCommands>,
    flow: Res<Tuned<FlowTuning>>,
    seed: Option<Res<crate::runtime::RunSeed>>,
    mut campaign: ResMut<Campaign>,
    mut next: ResMut<NextState<AppState>>,
) {
    let cmds = ui(&cmds);
    let continuable = campaign.continuable(flow.open_sectors());
    if continuable && chose(cmds, CONTINUE_CAMPAIGN_ID, true) {
        campaign.active = true;
        next.set(AppState::Briefing);
    } else if chose(cmds, NEW_CAMPAIGN_ID, !continuable) {
        campaign.begin(crate::campaign::run_seed(seed.as_deref()));
        info!("campaign: begun {:?}", campaign.run);
        next.set(AppState::Briefing);
    } else if chose(cmds, NEW_DIVE_ID, false) {
        next.set(AppState::Briefing);
    }
}

/// `FixedUpdate` (briefing): `start_dive` / `Advance` begins the descent
/// (once a generated sector is ready, in the windowed game); `back` / `Back`
/// returns to the title.
fn briefing_rules(world: &mut World) {
    let cmds = world.resource::<CurrentCommands>().ui.clone();
    if went_back(&cmds, BACK_ID) {
        world
            .resource_mut::<NextState<AppState>>()
            .set(AppState::Title);
    } else if chose(&cmds, START_DIVE_ID, true) && !hold_dive_for_generation(world) {
        world
            .resource_mut::<NextState<AppState>>()
            .set(AppState::Dive);
    }
}

/// `FixedUpdate` (dive, after the vessel step): run the death sequence of a
/// dive that has ended and then go to the debrief; or leave for the
/// extraction when P6-02 asks; or abandon the dive or quit to the title as
/// the pause menu asked (P6-04).
#[allow(clippy::too_many_arguments)]
fn dive_rules(
    mut commands: Commands,
    cmds: Res<CurrentCommands>,
    tick: Res<SimTick>,
    flow: Res<Tuned<FlowTuning>>,
    ended: Option<Res<DiveEnded>>,
    extraction: Option<Res<ExtractionRequested>>,
    clock: Option<Res<DiveClock>>,
    subs: Query<&Vessel>,
    cargo: Option<Res<crate::recorders::RecorderState>>,
    mut campaign: ResMut<Campaign>,
    mut death: Option<ResMut<DeathSequence>>,
    mut started: MessageWriter<DeathSequenceStarted>,
    mut next: ResMut<NextState<AppState>>,
) {
    let started_tick = clock.map_or(0, |c| c.started_tick);
    let hull = subs.iter().next().map_or(0.0, |v| v.resources.hull_pct);
    if let Some(end) = ended.as_deref() {
        let seq = DeathSequence {
            cause: end.cause,
            style: DeathStyle::of(end.cause),
            started_tick: end.tick,
            elapsed_ticks: tick.0.saturating_sub(end.tick),
            duration_ticks: flow.death_ticks(),
        };
        match death.as_deref_mut() {
            Some(d) => *d = seq,
            None => {
                info!("tick {}: death sequence ({:?})", tick.0, seq.style);
                started.write(DeathSequenceStarted {
                    cause: seq.cause,
                    style: seq.style,
                    tick: seq.started_tick,
                    duration_ticks: seq.duration_ticks,
                });
                commands.insert_resource(seq);
            }
        }
        if seq.elapsed_ticks >= seq.duration_ticks {
            commands.insert_resource(DiveReport(report(
                DiveOutcome::Lost,
                Some(end.cause),
                started_tick,
                end.tick,
                hull,
                cargo.map_or(0, |c| c.aboard()),
                &flow,
            )));
            next.set(AppState::Debrief);
        }
    } else if chose(ui(&cmds), menu::ABANDON_ID, false) {
        info!("tick {}: the dive is abandoned", tick.0);
        commands.insert_resource(DiveReport(report(
            DiveOutcome::Abandoned,
            None,
            started_tick,
            tick.0,
            hull,
            cargo.map_or(0, |c| c.aboard()),
            &flow,
        )));
        next.set(AppState::Debrief);
    } else if chose(ui(&cmds), menu::QUIT_ID, false) {
        info!("tick {}: quit to the title", tick.0);
        if flow.loss_ends_campaign {
            campaign.give_up();
        } else {
            campaign.dive_again();
        }
        next.set(AppState::Title);
    } else if let Some(req) = extraction.as_deref() {
        commands.insert_resource(DiveReport(report(
            DiveOutcome::Extracted,
            None,
            started_tick,
            tick.0,
            hull,
            req.recorders,
            &flow,
        )));
        commands.remove_resource::<ExtractionRequested>();
        next.set(AppState::Extraction);
    }
}

/// `FixedUpdate` (extraction): on to the debrief after `extraction_s`, or
/// at once on `continue` / `Advance`.
fn extraction_rules(
    cmds: Res<CurrentCommands>,
    tick: Res<SimTick>,
    flow: Res<Tuned<FlowTuning>>,
    clock: Option<Res<ExtractionClock>>,
    mut next: ResMut<NextState<AppState>>,
) {
    let entered = clock.map_or(tick.0, |c| c.entered_tick);
    if chose(ui(&cmds), CONTINUE_ID, true)
        || tick.0.saturating_sub(entered) >= flow.extraction_ticks()
    {
        next.set(AppState::Debrief);
    }
}

/// `FixedUpdate` (debrief): `title` / `Advance` / `Back` to the title,
/// `new_dive` to a new briefing. In a campaign with sectors left `new_dive`
/// is the first item (the next sector, or the same one again) and `Advance`
/// takes it; a complete campaign has only the title to go to, and one that
/// is over (Q326) the title or a new campaign, which `Advance` takes.
fn debrief_rules(
    cmds: Res<CurrentCommands>,
    flow: Res<Tuned<FlowTuning>>,
    seed: Option<Res<crate::runtime::RunSeed>>,
    mut campaign: ResMut<Campaign>,
    mut next: ResMut<NextState<AppState>>,
) {
    let cmds = ui(&cmds);
    let in_campaign = campaign.diving().is_some();
    if campaign.diving().is_some_and(|r| r.over) && chose(cmds, NEW_CAMPAIGN_ID, true) {
        campaign.begin(crate::campaign::run_seed(seed.as_deref()));
        // The lost dive's report still stands on this screen: it is not the
        // new campaign's to count.
        campaign.scored = true;
        info!("campaign: begun {:?}", campaign.run);
        next.set(AppState::Briefing);
        return;
    }
    let goes_on = in_campaign && campaign.continuable(flow.open_sectors());
    if (goes_on || !in_campaign) && chose(cmds, NEW_DIVE_ID, goes_on) {
        next.set(AppState::Briefing);
    } else if chose(cmds, TITLE_ID, true) || went_back(cmds, TITLE_ID) {
        next.set(AppState::Title);
    }
}

/// Checksum contribution, only while a report exists.
fn hash_report(report: Option<Res<DiveReport>>, mut hash: ResMut<StateHash>) {
    if let Some(r) = report {
        hash.add("flow.report", |h| r.hash_into(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_validate_and_bad_values_do_not() {
        let t = FlowTuning::default();
        assert_eq!(t.validate(), Ok(()));
        assert_eq!(t.death_ticks(), 600);
        assert_eq!(t.listener_blame_ticks(), 180);
        for bad in [
            FlowTuning {
                death_sequence_s: f32::NAN,
                ..t
            },
            FlowTuning {
                extraction_s: -1.0,
                ..t
            },
            FlowTuning {
                listener_blame_s: 1e9,
                ..t
            },
            FlowTuning {
                campaign_sectors: 0,
                ..t
            },
            FlowTuning {
                death_look: DeathLook {
                    collapse_share: 0.0,
                    ..t.death_look
                },
                ..t
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn every_cause_has_a_style_and_a_code() {
        let causes = [
            DiveEndCause::HullBreached,
            DiveEndCause::O2Exhausted,
            DiveEndCause::Co2Blackout,
            DiveEndCause::BatteryDead,
            DiveEndCause::Listener,
        ];
        let codes: Vec<u8> = causes.iter().map(|&c| cause_code(c)).collect();
        assert_eq!(codes, [0, 1, 2, 3, 4]);
        assert_eq!(DeathStyle::of(DiveEndCause::Listener), DeathStyle::Static);
        assert_eq!(DeathStyle::of(DiveEndCause::Co2Blackout), DeathStyle::Fade);
        assert_eq!(
            DeathStyle::of(DiveEndCause::BatteryDead),
            DeathStyle::Collapse
        );
    }

    #[test]
    fn reports_round_time_and_hull() {
        let r = report(
            DiveOutcome::Lost,
            Some(DiveEndCause::HullBreached),
            10,
            10 + 125 * 60 + 59,
            42.6,
            0,
            &FlowTuning::default(),
        );
        assert_eq!(
            (r.duration_s, r.hull_pct, r.recorders_total),
            (125, 43.0, 3)
        );
        let seq = DeathSequence {
            cause: DiveEndCause::BatteryDead,
            style: DeathStyle::Collapse,
            started_tick: 5,
            elapsed_ticks: 60,
            duration_ticks: 240,
        };
        assert_eq!(seq.progress(), 0.25);
        assert_eq!(
            DeathSequence {
                duration_ticks: 0,
                ..seq
            }
            .progress(),
            1.0
        );
    }
}
