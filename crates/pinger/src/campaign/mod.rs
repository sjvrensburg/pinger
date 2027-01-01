//! The campaign (Q248): a run of generated sectors, each dived until its
//! contract is fulfilled, so the sector index (and with it the map's threat
//! dial, Q245, and the Listener's tiers, Q246) rises as the player
//! progresses.
//!
//! # Rules
//! * The title's `new_campaign` begins one: campaign number `n` of this save
//!   takes the seed [`campaign_seed`]`(run seed, n)`, so a second campaign
//!   has other sectors than the first. `continue_campaign` goes on with the
//!   one in progress. Both open the briefing.
//! * A campaign dive is in `generate(campaign seed, sector, procgen.ron)`,
//!   whatever `dive.ron` `sector` says (its `retries` still apply). A single
//!   dive (`new_dive`, the quick `dive`) is untouched by the campaign.
//! * **Only a fulfilled contract clears a sector** (an extraction with every
//!   recorder, [`DebriefReport::success`](pinger_agent_protocol::DebriefReport)):
//!   the next dive is one sector on.
//! * **One life, one bottle** (Q326): a lost sub, or a dive given up from the
//!   pause menu (abandoned, or quit to the title), **ends the campaign**
//!   ([`CampaignRun::over`]; `flow.ron` `loss_ends_campaign`). The next one is
//!   new, with new maps. And the spare bottle of air ([`crate::drone`]) is
//!   one for all its dives ([`CampaignRun::bottle_used`]). A game closed in
//!   the middle of a dive is neither: the dive starts again from its
//!   briefing, without the bottle if it was called.
//!   (Before Q326 a lost sub, an abandoned dive or a partial haul left the
//!   contract standing: the next dive was the same sector and map, Q249.)
//! * After `flow.ron` `campaign_sectors` sectors the campaign is complete.
//! * **The browser edition** (Q338, `--demo`: `flow.ron` `demo_sectors` 1 and
//!   no `loss_ends_campaign`) stops after the first sector, and until that one
//!   is cleared it can be dived again, bottle and all.
//! * Leaving for the title keeps the campaign; `continue_campaign` resumes it.
//!
//! # Determinism and saves
//! [`Campaign`] is gameplay state: only the rules here change it, from
//! commands, and it is hashed (once a campaign exists, so older replays keep
//! their checksums). A save ([`store`]) reaches the game as a command,
//! [`UiCommand::LoadCampaign`], queued for the first tick: a recording of a
//! session that continued a saved campaign holds the save and replays.
//!
//! # Perception
//! The briefing and the debrief print where the campaign stands
//! ([`crate::perception::screen`]); observations carry the same as
//! [`CampaignStatus`] (never the seed).

pub mod store;

use bevy::prelude::*;
use pinger_agent_protocol::{CampaignRun, CampaignSave, CampaignStatus, DiveOutcome, UiCommand};
use pinger_core::{Seed, StableHasher};

use crate::command::CurrentCommands;
use crate::determinism::{DeterminismSystems, StateHash};
use crate::flow::{DiveReport, FlowSystems, FlowTuning};
use crate::runtime::RunSeed;
use crate::state::AppState;
use crate::trench::sector::CAMPAIGN_STREAM;
use crate::tuning::Tuned;

/// Title: begin a new campaign.
pub const NEW_CAMPAIGN_ID: &str = "new_campaign";
/// Title: go on with the campaign in progress.
pub const CONTINUE_CAMPAIGN_ID: &str = "continue_campaign";

/// The seed of campaign number `n` (0-based) of a run or a save. Campaign 0
/// is the run seed's `"campaign"` stream: the sectors `--sector generated:N`
/// dives.
pub fn campaign_seed(run: Seed, n: u32) -> Seed {
    if n == 0 {
        run.derive(CAMPAIGN_STREAM)
    } else {
        run.derive(&format!("{CAMPAIGN_STREAM}/{n}"))
    }
}

/// The campaign's state. See the [module docs](self).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Campaign {
    /// Campaigns begun so far (in this run, or in the save it loaded).
    pub begun: u32,
    /// The campaign in progress, or the finished one.
    pub run: Option<CampaignRun>,
    /// The briefing, dive or debrief on screen belongs to [`run`](Self::run).
    pub active: bool,
    /// The current dive's report has been counted.
    pub scored: bool,
}

impl Campaign {
    /// What a save holds.
    pub fn save(&self) -> CampaignSave {
        CampaignSave {
            begun: self.begun,
            run: self.run,
        }
    }

    /// The campaign whose dive is on (or about to be), if one is.
    pub fn diving(&self) -> Option<&CampaignRun> {
        self.run.as_ref().filter(|_| self.active)
    }

    /// There is a campaign with sectors left, of `sectors`.
    pub fn continuable(&self, sectors: u32) -> bool {
        self.run.is_some_and(|r| r.sector < sectors && !r.over)
    }

    /// The bottle of air was called (Q326): a campaign's dive uses its only one.
    pub fn use_bottle(&mut self) {
        if let Some(run) = self.run.as_mut().filter(|_| self.active) {
            run.bottle_used = true;
        }
    }

    /// The pilot left the campaign's dive for the title: with
    /// [`FlowTuning::loss_ends_campaign`] that gives it up (Q326).
    pub fn give_up(&mut self) {
        if let Some(run) = self.run.as_mut().filter(|_| self.active) {
            run.over = true;
        }
    }

    /// A sector that is dived again after a loss is dived as it was the first
    /// time: with its bottle of air (Q338, the browser edition).
    pub fn dive_again(&mut self) {
        if let Some(run) = self.run.as_mut().filter(|_| self.active) {
            run.bottle_used = false;
        }
    }

    /// Where it stands, for the screens and observations; `None` without a
    /// campaign.
    pub fn status(&self, sectors: u32) -> Option<CampaignStatus> {
        self.run.map(|r| CampaignStatus {
            active: self.active,
            sector: r.sector,
            sectors,
            dives: r.dives,
            lost: r.lost,
            recorders: r.recorders,
            complete: r.sector >= sectors,
            bottle_used: r.bottle_used,
            over: r.over,
        })
    }

    /// Begin a new campaign from `run_seed` and make it the active one.
    pub fn begin(&mut self, run_seed: Seed) {
        self.run = Some(CampaignRun {
            seed: campaign_seed(run_seed, self.begun).0,
            ..default()
        });
        self.begun = self.begun.saturating_add(1);
        self.active = true;
        self.scored = false;
    }

    /// Count a finished dive: a fulfilled contract clears the sector, and
    /// with `loss_ends` a lost sub or an abandoned dive ends the campaign
    /// (Q326). Does nothing outside a campaign dive or when already counted.
    pub fn score(&mut self, report: &pinger_agent_protocol::DebriefReport, loss_ends: bool) {
        if self.scored || !self.active {
            return;
        }
        let Some(run) = self.run.as_mut() else {
            return;
        };
        self.scored = true;
        match report.outcome {
            DiveOutcome::Extracted => {
                run.recorders = run.recorders.saturating_add(report.recorders_recovered);
            }
            DiveOutcome::Lost => run.lost = run.lost.saturating_add(1),
            DiveOutcome::Abandoned => {}
        }
        if report.success {
            run.sector = run.sector.saturating_add(1);
        }
        if report.outcome != DiveOutcome::Extracted {
            if loss_ends {
                run.over = true;
            } else {
                self.dive_again();
            }
        }
    }

    /// Feed into a checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(u64::from(self.begun))
            .write_bool(self.active)
            .write_bool(self.scored)
            .write_bool(self.run.is_some());
        if let Some(r) = self.run {
            h.write_u64(r.seed)
                .write_u64(u64::from(r.sector))
                .write_u64(u64::from(r.dives))
                .write_u64(u64::from(r.lost))
                .write_u64(u64::from(r.recorders));
            // Only once set: recordings from before Q326 have neither.
            if r.bottle_used || r.over {
                h.write_bool(r.bottle_used).write_bool(r.over);
            }
        }
    }
}

/// The campaign. Part of [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct CampaignPlugin;

impl Plugin for CampaignPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Campaign>()
            .add_systems(OnEnter(AppState::Title), leave_campaign)
            .add_systems(OnEnter(AppState::Dive), count_dive)
            .add_systems(
                FixedUpdate,
                (
                    load_campaign
                        .after(crate::command::CommandSystems::Latch)
                        .before(crate::recorders::RecorderSystems::Arm)
                        .before(FlowSystems::Rules),
                    score_dive
                        .after(FlowSystems::Rules)
                        .after(crate::perception::PerceptionSystems::Moss),
                ),
            )
            .add_systems(
                FixedLast,
                hash_campaign.in_set(DeterminismSystems::Contribute),
            );
    }
}

/// `OnEnter(Title)`: whatever comes next is not a campaign dive until the
/// title says so.
fn leave_campaign(mut campaign: ResMut<Campaign>) {
    if campaign.active {
        campaign.active = false;
    }
}

/// `OnEnter(Dive)`: a campaign dive begins.
fn count_dive(mut campaign: ResMut<Campaign>) {
    if !campaign.active {
        return;
    }
    campaign.scored = false;
    if let Some(run) = campaign.run.as_mut() {
        run.dives = run.dives.saturating_add(1);
    }
}

/// `FixedUpdate`: [`UiCommand::LoadCampaign`] on the boot or title screen
/// replaces the campaign state with the save's.
fn load_campaign(
    cmds: Res<CurrentCommands>,
    state: Res<State<AppState>>,
    mut campaign: ResMut<Campaign>,
) {
    let Some(save) = cmds.ui.iter().rev().find_map(|c| match c {
        UiCommand::LoadCampaign { save } => Some(*save),
        _ => None,
    }) else {
        return;
    };
    if !matches!(state.get(), AppState::Boot | AppState::Title) {
        warn!("campaign: load_campaign ignored off the title screen");
        return;
    }
    info!("campaign: loaded {save:?}");
    *campaign = Campaign {
        begun: save.begun,
        run: save.run,
        active: false,
        scored: false,
    };
}

/// `FixedUpdate`, after the flow's rules made the [`DiveReport`]: count it.
fn score_dive(
    report: Option<Res<DiveReport>>,
    flow: Res<Tuned<FlowTuning>>,
    mut campaign: ResMut<Campaign>,
) {
    let Some(report) = report else {
        return;
    };
    if campaign.scored || !campaign.active || campaign.run.is_none() {
        return;
    }
    campaign.score(&report.0, flow.loss_ends_campaign);
    if let Some(s) = campaign.status(flow.campaign_sectors) {
        info!(
            "campaign: dive {} counted; sector {} of {}{}",
            s.dives,
            s.sector.min(s.sectors.saturating_sub(1)) + 1,
            s.sectors,
            match (s.complete, s.over) {
                (true, _) => " (complete)",
                (_, true) => " (over)",
                _ => "",
            }
        );
    }
}

/// Checksum contribution, once a campaign exists.
fn hash_campaign(campaign: Res<Campaign>, mut hash: ResMut<StateHash>) {
    if *campaign != Campaign::default() {
        hash.add("campaign", |h| campaign.hash_into(h));
    }
}

/// The campaign's seed and sector for a dive started now, if the dive
/// belongs to one.
pub fn dive_sector(world: &World) -> Option<(Seed, u32)> {
    world
        .get_resource::<Campaign>()
        .and_then(Campaign::diving)
        .map(|r| (Seed(r.seed), r.sector))
}

/// A new campaign's seed needs the run seed.
pub fn run_seed(seed: Option<&RunSeed>) -> Seed {
    seed.map_or(Seed(0), |s| s.0)
}

#[cfg(test)]
mod tests {
    use pinger_agent_protocol::DebriefReport;

    use super::*;

    fn report(outcome: DiveOutcome, recovered: u32) -> DebriefReport {
        DebriefReport {
            outcome,
            recorders_recovered: recovered,
            recorders_total: 3,
            success: outcome == DiveOutcome::Extracted && recovered >= 3,
            ..default()
        }
    }

    #[test]
    fn campaign_zero_is_the_generated_sector_stream_and_later_ones_differ() {
        let run = Seed(7);
        assert_eq!(campaign_seed(run, 0), run.derive(CAMPAIGN_STREAM));
        assert_ne!(campaign_seed(run, 1), campaign_seed(run, 0));
        assert_ne!(campaign_seed(run, 2), campaign_seed(run, 1));
        let mut c = Campaign::default();
        c.begin(run);
        let first = c.run.expect("run").seed;
        c.begin(run);
        assert_eq!(c.begun, 2);
        assert_ne!(c.run.expect("run").seed, first);
    }

    #[test]
    fn only_a_fulfilled_contract_clears_a_sector() {
        let mut c = Campaign::default();
        c.begin(Seed(1));
        // Lost: the sector stands, the loss is counted, once.
        c.score(&report(DiveOutcome::Lost, 2), false);
        c.score(&report(DiveOutcome::Lost, 2), false);
        let r = c.run.expect("run");
        assert_eq!((r.sector, r.lost, r.recorders), (0, 1, 0));
        // A partial haul: recorders count, the sector stands.
        c.scored = false;
        c.score(&report(DiveOutcome::Extracted, 2), false);
        c.scored = false;
        c.score(&report(DiveOutcome::Abandoned, 1), false);
        let r = c.run.expect("run");
        assert_eq!((r.sector, r.lost, r.recorders), (0, 1, 2));
        assert!(c.continuable(3));
        // The contract, three times: complete.
        for _ in 0..3 {
            c.scored = false;
            c.score(&report(DiveOutcome::Extracted, 3), true);
        }
        let s = c.status(3).expect("status");
        assert_eq!((s.sector, s.recorders, s.complete), (3, 11, true));
        assert!(!c.continuable(3));
        // Not a campaign dive: nothing is counted.
        c.active = false;
        c.scored = false;
        c.score(&report(DiveOutcome::Lost, 0), true);
        assert_eq!(c.run.expect("run").lost, 1);
        assert_eq!(dive_sector(&World::new()), None);
    }

    /// Q326: a lost sub or a dive given up ends the campaign; the bottle is
    /// one for all of it, and a new campaign has its own.
    #[test]
    fn one_life_and_one_bottle_a_campaign() {
        for give_up in [
            |c: &mut Campaign| c.score(&report(DiveOutcome::Lost, 2), true),
            |c: &mut Campaign| c.score(&report(DiveOutcome::Abandoned, 0), true),
            Campaign::give_up,
        ] {
            let mut c = Campaign::default();
            c.begin(Seed(1));
            c.use_bottle();
            c.score(&report(DiveOutcome::Extracted, 3), true);
            c.scored = false;
            let s = c.status(3).expect("status");
            assert!(s.bottle_used && !s.over && c.continuable(3));
            give_up(&mut c);
            let s = c.status(3).expect("status");
            assert!(s.over && !s.complete && !c.continuable(3));
            assert_eq!(s.sector, 1);
            c.begin(Seed(1));
            let s = c.status(3).expect("status");
            assert!(!s.over && !s.bottle_used && c.continuable(3));
            // Outside a campaign dive neither means anything.
            c.active = false;
            c.use_bottle();
            c.give_up();
            let r = c.run.expect("run");
            assert!(!r.over && !r.bottle_used);
        }
    }

    #[test]
    fn the_hash_follows_every_field() {
        let hash = |c: &Campaign| {
            let mut h = StableHasher::new();
            c.hash_into(&mut h);
            h.finish()
        };
        let mut c = Campaign::default();
        c.begin(Seed(3));
        let base = hash(&c);
        let mut seen = vec![base];
        for f in 0..9 {
            let mut d = c;
            let run = d.run.as_mut().expect("run");
            match f {
                0 => d.begun += 1,
                1 => d.active = false,
                2 => d.scored = true,
                3 => run.sector += 1,
                4 => run.dives += 1,
                5 => run.lost += 1,
                6 => run.bottle_used = true,
                7 => run.over = true,
                _ => run.recorders += 1,
            }
            let h = hash(&d);
            assert!(!seen.contains(&h), "field {f}");
            seen.push(h);
        }
    }
}
