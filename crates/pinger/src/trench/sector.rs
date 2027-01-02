//! Which sector a dive is in (P4-10): the hand-built `test_sector` or a
//! generated one (`pinger_procgen`), and what the dive sets up from it.
//!
//! # Choosing
//! `dive.ron` ([`DiveTuning::sector`](crate::vessel::DiveTuning::sector),
//! a tunable) holds a [`SectorChoice`]: `Test` (the default, open question
//! Q101) or `Generated(campaign, index, retries)`. `--sector generated[:N]`
//! pins that tunable from the command line; agents pass a `dive` tunables
//! override in `reset`. With [`SectorChoice::Generated`] the **campaign
//! seed** is `campaign` when given, else the run seed's `"campaign"` stream
//! (`--seed`), and the sector is `generate(campaign, index, procgen.ron)`.
//! Both the choice and `procgen.ron` ([`GenConfig`], a tunable too) are in
//! the `.pingrec` header and the checksum, so a generated dive replays.
//!
//! A **campaign** dive ([`crate::campaign`], Q248) is always generated:
//! sector `index` = the sectors cleared, of the campaign's own seed, whatever
//! `dive.ron` says ([`current_request`]).
//!
//! # Rejection
//! A rejected seed (a [`GenError`] other than a bad config) is retried with
//! `campaign.derive("retry/<n>")`, `n = 1..=retries` (default 16), same
//! sector index; after that, or at once on a bad config, the dive falls back
//! to `test_sector` ([`SectorSource::Fallback`]). See [`resolve`].
//!
//! # When it is generated ([`SectorLoadMode`])
//! The sector must exist on the dive's first tick, and the ticks must never
//! depend on how long generation took in wall time.
//! The briefing's map charts it too ([`SectorLayout::survey`], Q324), so it
//! is made when the briefing opens ([`prepare_sector`]) and kept as the
//! [`PreparedSector`], which the dive takes over.
//! * **Sync** (headless, agents, replays, the replay viewer): generated
//!   inside `OnEnter(Briefing)`, or for a dive without a briefing inside
//!   `OnEnter(Dive)` ([`SectorSystems::Setup`]); between ticks, so a
//!   headless run never sees it take time.
//! * **Async** (the windowed game): the briefing starts a [`SectorTask`] on
//!   the [`AsyncComputeTaskPool`] and goes on; the map appears when it is
//!   done. If the briefing's `Select { id: "start_dive" }` (or the title's
//!   quick `Select { id: "dive" }`, which starts the task itself) comes
//!   before that, at tick N, the dive is not entered yet: the game **holds
//!   the fixed clock** (pauses `Time<Virtual>` and discards the rest of the
//!   frame's overstep, so no tick runs) and the loading screen shows. When
//!   the task is done ([`poll_sector_task`], `Update`) the dive is entered
//!   and the clock runs again: the dive starts on tick N + 1, as in a
//!   headless run of the same commands. The longest frame while it ran is
//!   logged (`procgen: ... longest frame`) and kept in [`SectorLoadReport`].
//!   In a browser the generator runs in the page's worker instead (Q329,
//!   `docs/web.md`): the task pool there shares the page's only thread.
//!
//! # What the dive gets ([`SectorLayout`])
//! The volume (streamed as [`CurrentSector`], with its thermoclines), the
//! spawn and its heading (a generated sector faces the first tunnel out of
//! the entry chamber, Q102), the creatures' nav graph and spawn list (a
//! generated sector: its Latcher and Listener placements with the Listener's
//! graph, `listener_nav_graph()`, Q103), and the recorder and buoy points as
//! data only (P6-02 makes them objects). It is hashed into the checksum
//! (`trench.layout`).

use std::sync::Arc;
use std::thread::ThreadId;
use std::time::Duration;

use bevy::prelude::*;
use bevy::tasks::futures::check_ready;
use bevy::tasks::{AsyncComputeTaskPool, Task};
use pinger_agent_protocol::telemetry::{ChamberRegion, ChamberShape};
use pinger_core::{Seed, StableHasher, TrenchPos};
use pinger_fauna::{NavGraph, test_sector_nav};
use pinger_procgen::{CreatureKind, GenConfig, GeneratedSector, LinkKind, generate};
use pinger_trench::{
    Survey, SurveyPassage, SurveyRoom, TestSector, TrenchSectorVolume, shared_test_sector,
};
use serde::{Deserialize, Serialize};

use super::CurrentSector;
use crate::ai::{SpawnPoint, Species, SwarmSpawn};
use crate::determinism::{DeterminismSystems, StateHash};
use crate::runtime::RunSeed;
use crate::state::AppState;
use crate::tuning::Tuned;
use crate::vessel::{DiveTuning, SPAWN_HEADING_RAD};

/// Default retries of a rejected generated sector before the fallback.
pub const DEFAULT_RETRIES: u32 = 16;

/// The seed stream of the run seed that is the campaign seed when
/// [`SectorChoice::Generated`] names none.
pub const CAMPAIGN_STREAM: &str = "campaign";

/// Which sector a dive uses (`dive.ron` `sector`). See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SectorChoice {
    /// The hand-built `test_sector` (P2-04). The default (open question Q101).
    #[default]
    Test,
    /// A generated sector (P4-10).
    Generated {
        /// Campaign seed; `None`: the run seed's `"campaign"` stream, so
        /// `--seed` picks the sector.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        campaign: Option<u64>,
        /// Sector index within the campaign.
        #[serde(default)]
        index: u32,
        /// Rejected seeds retried (`retry/1` … `retry/<retries>`) before the
        /// fallback to `test_sector`.
        #[serde(default = "default_retries")]
        retries: u32,
    },
}

fn default_retries() -> u32 {
    DEFAULT_RETRIES
}

impl SectorChoice {
    /// A generated sector: the run's campaign, sector `index`, default retries.
    pub fn generated(index: u32) -> Self {
        Self::Generated {
            campaign: None,
            index,
            retries: DEFAULT_RETRIES,
        }
    }
}

/// Everything that decides a dive's sector: the choice resolved against the
/// run seed and `procgen.ron`. Two equal requests give the same sector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SectorRequest {
    /// `test_sector`.
    Test,
    /// `generate(campaign, index, config)`, with retries.
    Generated {
        /// The campaign seed.
        campaign: Seed,
        /// The sector index.
        index: u32,
        /// Retries of a rejected seed.
        retries: u32,
        /// `procgen.ron` in force.
        config: Box<GenConfig>,
    },
}

impl SectorRequest {
    /// Resolve `choice` for run seed `run` with `config` (`procgen.ron`).
    pub fn new(choice: SectorChoice, run: Seed, config: &GenConfig) -> Self {
        match choice {
            SectorChoice::Test => Self::Test,
            SectorChoice::Generated {
                campaign,
                index,
                retries,
            } => Self::Generated {
                campaign: campaign.map_or_else(|| run.derive(CAMPAIGN_STREAM), Seed),
                index,
                retries,
                config: Box::new(config.clone()),
            },
        }
    }

    /// Whether this needs the generator.
    pub fn is_generated(&self) -> bool {
        matches!(self, Self::Generated { .. })
    }
}

pub use pinger_procgen::chart::attempt_seed;

/// Where a dive's sector came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectorSource {
    /// The hand-built `test_sector`.
    Test,
    /// Generated; `attempt` 0 is the campaign seed, `n` its `retry/<n>`.
    Generated {
        /// The campaign seed.
        campaign: Seed,
        /// The sector index.
        index: u32,
        /// Which attempt was accepted.
        attempt: u32,
    },
    /// Every attempt was rejected (or the config is bad): `test_sector`.
    Fallback {
        /// The campaign seed.
        campaign: Seed,
        /// The sector index.
        index: u32,
        /// Attempts made.
        attempts: u32,
    },
}

impl SectorSource {
    /// How far into its campaign this sector is (the test sector: 0). What
    /// grows with progress is keyed on it (Q245, Q246).
    pub fn sector_index(self) -> u32 {
        match self {
            Self::Test => 0,
            Self::Generated { index, .. } | Self::Fallback { index, .. } => index,
        }
    }
}

impl SectorSource {
    /// Short description for logs and the loading screen.
    pub fn describe(&self) -> String {
        match self {
            Self::Test => "the test sector".into(),
            Self::Generated {
                campaign,
                index,
                attempt,
            } => format!(
                "generated sector {index} of campaign {:#018x} (attempt {attempt})",
                campaign.0
            ),
            Self::Fallback {
                campaign,
                index,
                attempts,
            } => format!(
                "the test sector (fallback: sector {index} of campaign {:#018x} rejected {attempts} times)",
                campaign.0
            ),
        }
    }
}

/// What a dive sets up from its sector. Present during a dive (inserted in
/// `OnEnter(Dive)`, [`SectorSystems::Setup`]); shared and immutable.
#[derive(Resource, Debug, Clone)]
pub struct SectorLayout {
    /// Where it came from.
    pub source: SectorSource,
    /// The stored sector (also the dive's [`CurrentSector`]).
    pub volume: Arc<TrenchSectorVolume>,
    /// Where the sub starts (open water).
    pub spawn: TrenchPos,
    /// The sub's heading there, compass radians.
    pub spawn_heading: f32,
    /// The creatures' nav graph (a generated sector's is the Listener's:
    /// without the tunnels that cross a thermocline, open question Q86).
    pub nav: NavGraph,
    /// The sub's nav graph: every link of the sector, the tunnels across a
    /// thermocline too (the sub may take them). The test sector's is
    /// [`nav`](Self::nav). Oracle data only (`OracleObservation.sub_nav`,
    /// P4-11); derived from the sector, so not hashed apart from it.
    pub sub_nav: NavGraph,
    /// Who spawns where; `None`: `creatures.ron` `spawns` (the test sector's).
    pub creatures: Option<Vec<SpawnPoint>>,
    /// The prey swarms (P6-12); `None`: `creatures.ron` `chatterer.spawns`
    /// (the test sector's).
    pub prey: Option<Vec<SwarmSpawn>>,
    /// The flight recorders (P6-02 places them, `recorders.rs`).
    pub recorders: Vec<TrenchPos>,
    /// The extraction buoy (P6-02 docks at it).
    pub extraction: Option<TrenchPos>,
    /// `GeneratedSector::content_hash` (0 for the test sector).
    pub content_hash: u64,
    /// The sector's chambers as shapes, for playtest telemetry's chamber
    /// attribution (P6-05, [`crate::telemetry`]). Derived from the sector,
    /// so not hashed apart from it; read only by offline summaries.
    pub chambers: Vec<ChamberRegion>,
    /// What the briefing's map charts (Q324): the rooms and main passages,
    /// **without** the side passages (spurs) and the clefts. Derived from the sector, so
    /// not hashed apart from it; no rule reads it.
    pub survey: Survey,
}

impl SectorLayout {
    /// The hand-built `test_sector`: spawn at chamber A's centre facing
    /// north, `test_sector_nav`, the `creatures.ron` spawn list.
    pub fn test() -> Self {
        let s = shared_test_sector();
        let nav = test_sector_nav(s);
        Self {
            source: SectorSource::Test,
            volume: Arc::new(s.volume.clone()),
            spawn: s.spawn,
            spawn_heading: SPAWN_HEADING_RAD,
            sub_nav: nav.clone(),
            nav,
            creatures: None,
            prey: None,
            recorders: Vec::new(),
            extraction: None,
            content_hash: 0,
            chambers: test_sector_chambers(s),
            survey: test_sector_survey(s),
        }
    }

    /// A generated sector of campaign `campaign`, accepted on attempt
    /// `attempt` (so made from [`attempt_seed`]`(campaign, attempt)`).
    pub fn generated(sector: GeneratedSector, campaign: Seed, attempt: u32) -> Self {
        let content_hash = sector.content_hash();
        let chambers = generated_chambers(&sector);
        let survey = generated_survey(&sector);
        let p = &sector.placements;
        let creatures = p
            .creatures
            .iter()
            .filter(|c| c.kind != CreatureKind::Chatterer)
            .map(|c| SpawnPoint {
                species: match c.kind {
                    CreatureKind::Latcher => Species::Latcher,
                    CreatureKind::Siltback => Species::Siltback,
                    _ => Species::Listener,
                },
                at: c.home.at,
                patrol: c.patrol.clone(),
            })
            .collect();
        let prey = p
            .swarms
            .iter()
            .map(|c| SwarmSpawn {
                at: c.home.at,
                route: c.patrol.clone(),
            })
            .collect();
        Self {
            source: SectorSource::Generated {
                campaign,
                index: sector.sector,
                attempt,
            },
            spawn: p.spawn.at,
            spawn_heading: spawn_heading(&sector),
            nav: sector.nav.listener_nav_graph(),
            sub_nav: sector.nav.nav_graph(),
            creatures: Some(creatures),
            prey: Some(prey),
            recorders: p.recorders.iter().map(|r| r.at).collect(),
            extraction: Some(p.extraction.at),
            content_hash,
            chambers,
            survey,
            volume: Arc::new(sector.volume),
        }
    }

    /// Feed the layout into a determinism checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        let pos = |h: &mut StableHasher, p: TrenchPos| {
            h.write_f32(p.x).write_f32(p.y).write_f32(p.z);
        };
        match self.source {
            SectorSource::Test => {
                h.write_u64(0);
            }
            SectorSource::Generated {
                campaign,
                index,
                attempt,
            } => {
                h.write_u64(1)
                    .write_u64(campaign.0)
                    .write_u64(u64::from(index))
                    .write_u64(u64::from(attempt));
            }
            SectorSource::Fallback {
                campaign,
                index,
                attempts,
            } => {
                h.write_u64(2)
                    .write_u64(campaign.0)
                    .write_u64(u64::from(index))
                    .write_u64(u64::from(attempts));
            }
        }
        h.write_u64(self.content_hash);
        pos(h, self.spawn);
        h.write_f32(self.spawn_heading)
            .write_u64(self.nav.nodes().len() as u64)
            .write_u64(self.nav.edges().len() as u64)
            .write_u64(self.recorders.len() as u64);
        for &r in &self.recorders {
            pos(h, r);
        }
        if let Some(e) = self.extraction {
            pos(h, e);
        }
        if let Some(cs) = &self.creatures {
            h.write_u64(cs.len() as u64);
            for c in cs {
                h.write_u64(match c.species {
                    Species::Latcher => 0,
                    Species::Listener => 1,
                    Species::Siltback => 2,
                });
                pos(h, c.at);
                for name in &c.patrol {
                    h.write_str(name);
                }
            }
        }
        if let Some(ps) = &self.prey {
            h.write_u64(ps.len() as u64);
            for p in ps {
                pos(h, p.at);
                for name in &p.route {
                    h.write_str(name);
                }
            }
        }
    }
}

/// The test sector's chambers (vertical cylinders, ceiling to floor).
pub fn test_sector_chambers(s: &TestSector) -> Vec<ChamberRegion> {
    s.chambers
        .iter()
        .enumerate()
        .map(|(i, c)| ChamberRegion {
            id: i as u32,
            name: c.name.to_string(),
            centre: [c.centre.x, c.centre.y, c.centre.z],
            radius_m: c.radius_m,
            top_m: c.ceiling_m,
            bottom_m: c.floor_m,
            shape: ChamberShape::Cylinder,
        })
        .collect()
}

/// A generated sector's chambers (vertical ellipsoids), in graph order.
pub fn generated_chambers(sector: &GeneratedSector) -> Vec<ChamberRegion> {
    sector
        .graph
        .chambers
        .iter()
        .enumerate()
        .map(|(i, c)| ChamberRegion {
            id: i as u32,
            name: if i == sector.graph.entry {
                format!("chamber {i} (entry)")
            } else {
                format!("chamber {i}")
            },
            centre: [c.centre.x, c.centre.y, c.centre.z],
            radius_m: c.radius_m,
            top_m: c.top_m(),
            bottom_m: c.bottom_m(),
            shape: ChamberShape::Ellipsoid,
        })
        .collect()
}

/// The test sector's rooms and passages, all of them.
pub fn test_sector_survey(s: &TestSector) -> Survey {
    Survey {
        rooms: s
            .chambers
            .iter()
            .map(|c| SurveyRoom {
                centre: c.centre,
                radius_m: c.radius_m,
                top_m: c.ceiling_m,
                bottom_m: c.floor_m,
            })
            .collect(),
        passages: s
            .passages()
            .into_iter()
            .map(|p| SurveyPassage {
                from: p.from,
                to: p.to,
                path: vec![p.a, p.b],
                radius_m: p.radius_m,
            })
            .collect(),
    }
}

/// A generated sector's chambers and graph passages, in graph order. Its
/// spurs (Q315) and clefts (Q353) are left out: the chart does not know them
/// (Q324).
pub fn generated_survey(sector: &GeneratedSector) -> Survey {
    let graph = &sector.graph;
    Survey {
        rooms: graph
            .chambers
            .iter()
            .map(|c| SurveyRoom {
                centre: c.centre,
                radius_m: c.radius_m,
                top_m: c.top_m(),
                bottom_m: c.bottom_m(),
            })
            .collect(),
        passages: sector
            .carving
            .paths
            .iter()
            .filter_map(|path| {
                let p = graph.passages.get(path.passage)?;
                Some(SurveyPassage {
                    from: p.from,
                    to: p.to,
                    path: path.points.clone(),
                    radius_m: path.radii_m.iter().sum::<f32>() / path.radii_m.len().max(1) as f32,
                })
            })
            .collect(),
    }
}

/// The sub's heading at a generated spawn: toward the first tunnel (lowest
/// passage index) leaving the spawn's node, else the first passage of any
/// kind, else north (open question Q102). Compass radians.
pub fn spawn_heading(sector: &GeneratedSector) -> f32 {
    let nav = &sector.nav;
    let at = sector.placements.spawn.node;
    let spawn = sector.placements.spawn.at;
    let mut best: Option<(bool, usize, TrenchPos)> = None;
    for l in nav.links.iter().filter(|l| l.kind == LinkKind::Chamber) {
        let other = if l.a == at {
            l.b
        } else if l.b == at {
            l.a
        } else {
            continue;
        };
        let Some(node) = nav.nodes.get(other as usize) else {
            continue;
        };
        let (dx, dy) = (node.pos.x - spawn.x, node.pos.y - spawn.y);
        if dx.hypot(dy) < 1.0 {
            continue;
        }
        let chimney = sector
            .graph
            .passages
            .get(l.passage)
            // A spur (Q315) is no passage: the sub does not start facing one.
            .is_none_or(|p| p.kind == pinger_procgen::PassageKind::Chimney);
        let key = (chimney, l.passage);
        if best.is_none_or(|(c, p, _)| key < (c, p)) {
            best = Some((chimney, l.passage, node.pos));
        }
    }
    best.map_or(SPAWN_HEADING_RAD, |(_, _, p)| {
        (p.x - spawn.x)
            .atan2(p.y - spawn.y)
            .rem_euclid(std::f32::consts::TAU)
    })
}

/// What the generator made of a [`SectorRequest`] ([`find_sector`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoundSector {
    /// The accepted sector and its attempt; `None`: the test sector was
    /// asked for, every attempt was rejected or the config is bad.
    pub sector: Option<(GeneratedSector, u32)>,
    /// Attempts made (1 for a bad config).
    pub attempts: u32,
}

/// Run the generator for `request`, retrying rejected seeds: the slow part
/// of [`resolve`], which a browser runs in a worker. Pure.
pub fn find_sector(request: &SectorRequest) -> FoundSector {
    let SectorRequest::Generated {
        campaign,
        index,
        retries,
        config,
    } = request
    else {
        return FoundSector {
            sector: None,
            attempts: 0,
        };
    };
    // Before it is resolved: a character would hide the bad values it replaces.
    if let Err(err) = config.validate() {
        warn!("procgen: bad procgen.ron ({err}); diving in the test sector");
        return FoundSector {
            sector: None,
            attempts: 1,
        };
    }
    // Once, so a retry keeps the sector's character (Q315).
    let config = &config.for_sector(*campaign, *index);
    let mut attempts = 0;
    for attempt in 0..=*retries {
        attempts += 1;
        let seed = attempt_seed(*campaign, attempt);
        match generate(seed, *index, config) {
            Ok(sector) => {
                return FoundSector {
                    sector: Some((sector, attempt)),
                    attempts,
                };
            }
            Err(err) => info!(
                "procgen: campaign {:#018x} sector {index} attempt {attempt} (seed {:#018x}) rejected: {err}",
                campaign.0, seed.0
            ),
        }
    }
    FoundSector {
        sector: None,
        attempts,
    }
}

/// The layout of `request` from what [`find_sector`] made of it: the
/// generated sector, else `test_sector`.
pub fn layout_of(request: &SectorRequest, found: FoundSector) -> SectorLayout {
    let SectorRequest::Generated {
        campaign, index, ..
    } = request
    else {
        return SectorLayout::test();
    };
    if let Some((sector, attempt)) = found.sector {
        let layout = SectorLayout::generated(sector, *campaign, attempt);
        info!("procgen: {}", layout.source.describe());
        return layout;
    }
    let mut layout = SectorLayout::test();
    layout.source = SectorSource::Fallback {
        campaign: *campaign,
        index: *index,
        attempts: found.attempts,
    };
    warn!("procgen: diving in {}", layout.source.describe());
    layout
}

/// Generate `request`'s sector, retrying rejected seeds, falling back to
/// `test_sector` (see the [module docs](self)). Pure: the same request
/// always gives the same layout.
pub fn resolve(request: &SectorRequest) -> SectorLayout {
    layout_of(request, find_sector(request))
}

/// [`resolve`] for a [`SectorTask`]: on its own thread, or in a browser
/// (where the task pool is the page's only thread) in the page's worker. A
/// worker that fails costs a frozen page, not the dive.
async fn resolve_in_background(request: &SectorRequest) -> SectorLayout {
    #[cfg(target_arch = "wasm32")]
    match crate::web::find_in_worker(request).await {
        Ok(found) => return layout_of(request, found),
        Err(err) => warn!("procgen: no sector from the worker ({err}); generating it here"),
    }
    resolve(request)
}

/// When a generated sector is made. See the [module docs](self).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SectorLoadMode {
    /// In `OnEnter(Briefing)` or `OnEnter(Dive)`, between ticks (headless,
    /// agents, replays).
    #[default]
    Sync,
    /// On the `AsyncComputeTaskPool` (windowed): from the briefing on, and
    /// with the fixed clock held once the dive waits for it.
    Async,
}

/// A sector made ahead of the dive (at the briefing, whose map charts it, or
/// while the dive waited for it), for `request`.
#[derive(Resource, Debug, Clone)]
pub struct PreparedSector {
    /// What it was generated for; used only if the dive asks for the same.
    pub request: SectorRequest,
    /// The result.
    pub layout: SectorLayout,
}

/// What the last async generation measured (diagnostics and tests).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct SectorLoadReport {
    /// The thread that ran the generator.
    pub thread: ThreadId,
    /// Frames the main thread ran while it worked.
    pub frames: u32,
    /// The longest of them, seconds (`Time<Real>`).
    pub longest_frame_s: f32,
    /// Wall time from start to result, seconds (`Time<Real>`).
    pub seconds: f32,
}

/// A generation in flight (async mode). Once the dive waits for it
/// ([`holds_dive`](Self::holds_dive)) the fixed clock is held and the
/// loading screen shows; until then the briefing goes on.
#[derive(Resource)]
pub struct SectorTask {
    request: SectorRequest,
    task: Task<(SectorLayout, ThreadId)>,
    frames: u32,
    longest_frame_s: f32,
    seconds: f32,
    /// `Some` once the dive waits for it: whether the clock was already
    /// paused then.
    hold: Option<bool>,
}

impl SectorTask {
    /// Generate `request` off the main thread.
    fn start(request: SectorRequest) -> Self {
        let job = request.clone();
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let layout = resolve_in_background(&job).await;
            (layout, std::thread::current().id())
        });
        info!("procgen: generating the dive's sector off the main thread");
        Self {
            request,
            task,
            frames: 0,
            longest_frame_s: 0.0,
            seconds: 0.0,
            hold: None,
        }
    }

    /// Whether the dive waits for it (the clock is held).
    pub fn holds_dive(&self) -> bool {
        self.hold.is_some()
    }

    /// What is being generated.
    pub fn request(&self) -> &SectorRequest {
        &self.request
    }

    /// Wall seconds since it started (`Time<Real>`).
    pub fn seconds(&self) -> f32 {
        self.seconds
    }
}

/// `OnEnter(Dive)` systems of the sector, before the sub and the creatures.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SectorSystems {
    /// Insert the [`SectorLayout`] and the [`CurrentSector`].
    Setup,
}

pub(super) fn build(app: &mut App) {
    app.init_resource::<SectorLoadMode>()
        .add_systems(
            OnEnter(AppState::Dive),
            setup_sector.in_set(SectorSystems::Setup),
        )
        .add_systems(OnEnter(AppState::Briefing), prepare_sector)
        .add_systems(OnExit(AppState::Briefing), drop_idle_task)
        .add_systems(OnExit(AppState::Dive), forget_layout)
        .add_systems(
            Update,
            poll_sector_task.run_if(resource_exists::<SectorTask>),
        )
        .add_systems(
            FixedLast,
            hash_layout
                .run_if(resource_exists::<SectorLayout>)
                .in_set(DeterminismSystems::Contribute),
        );
}

/// The request a dive started now would make: `dive.ron` `sector`, or in a
/// campaign ([`crate::campaign`], Q248) the campaign's current sector (with
/// the `retries` of `dive.ron` if it names any).
pub fn current_request(world: &World) -> SectorRequest {
    let mut choice = world
        .get_resource::<Tuned<DiveTuning>>()
        .map_or_else(SectorChoice::default, |d| d.sector);
    if let Some((campaign, index)) = crate::campaign::dive_sector(world) {
        choice = SectorChoice::Generated {
            campaign: Some(campaign.0),
            index,
            retries: match choice {
                SectorChoice::Generated { retries, .. } => retries,
                SectorChoice::Test => DEFAULT_RETRIES,
            },
        };
    }
    let run = world.get_resource::<RunSeed>().map_or(Seed(0), |s| s.0);
    match world.get_resource::<Tuned<GenConfig>>() {
        Some(cfg) => SectorRequest::new(choice, run, cfg),
        None => SectorRequest::new(choice, run, &GenConfig::default()),
    }
}

/// Whether the [`PreparedSector`] is the one `request` asks for.
fn is_prepared(world: &World, request: &SectorRequest) -> bool {
    world
        .get_resource::<PreparedSector>()
        .is_some_and(|p| p.request == *request)
}

/// `OnEnter(Briefing)`: make the coming dive's sector, which the briefing's
/// map charts (Q324): now, or in async mode with a generated sector in a
/// [`SectorTask`] that holds nothing up.
pub fn prepare_sector(world: &mut World) {
    let request = current_request(world);
    if is_prepared(world, &request) {
        return;
    }
    let later = world.get_resource::<SectorLoadMode>() == Some(&SectorLoadMode::Async);
    if later && request.is_generated() {
        world.insert_resource(SectorTask::start(request));
    } else {
        let layout = resolve(&request);
        world.insert_resource(PreparedSector { request, layout });
    }
}

/// `OnExit(Briefing)`: a generation no dive waits for is dropped.
fn drop_idle_task(mut commands: Commands, task: Option<Res<SectorTask>>) {
    if task.is_some_and(|t| !t.holds_dive()) {
        commands.remove_resource::<SectorTask>();
    }
}

/// Called when the title or the briefing selects a dive (fixed tick N). In
/// async mode with a generated sector not yet prepared, start generating
/// (unless the briefing has), hold the fixed clock and return `true`: the
/// dive is entered when the task is done. Else `false`: enter the dive now.
pub fn hold_dive_for_generation(world: &mut World) -> bool {
    if world.get_resource::<SectorLoadMode>() != Some(&SectorLoadMode::Async) {
        return false;
    }
    let request = current_request(world);
    if let Some(task) = world.get_resource::<SectorTask>() {
        if task.holds_dive() {
            return true;
        }
        if task.request != request {
            world.remove_resource::<SectorTask>();
        }
    }
    if !request.is_generated() || is_prepared(world, &request) {
        return false;
    }
    let mut task = world
        .remove_resource::<SectorTask>()
        .unwrap_or_else(|| SectorTask::start(request));
    // Hold the clock: no further tick this frame, none until it is done.
    world
        .resource_mut::<Time<Fixed>>()
        .discard_overstep(Duration::MAX);
    let mut virt = world.resource_mut::<Time<Virtual>>();
    task.hold = Some(virt.is_paused());
    virt.pause();
    world.insert_resource(task);
    true
}

/// `Update` (async mode): poll the task; when it is done, keep the result
/// as the [`PreparedSector`]; if the dive waits for it, enter the dive and
/// let the clock run.
pub fn poll_sector_task(
    mut commands: Commands,
    mut task: ResMut<SectorTask>,
    real: Res<Time<Real>>,
    mut virt: ResMut<Time<Virtual>>,
    state: Res<State<AppState>>,
    mut next: ResMut<NextState<AppState>>,
) {
    let dt = real.delta_secs();
    task.frames += 1;
    task.seconds += dt;
    // The first frame's delta is the one that started the task.
    if task.frames > 1 {
        task.longest_frame_s = task.longest_frame_s.max(dt);
    }
    let Some((layout, thread)) = check_ready(&mut task.task) else {
        return;
    };
    let report = SectorLoadReport {
        thread,
        frames: task.frames,
        longest_frame_s: task.longest_frame_s,
        seconds: task.seconds,
    };
    info!(
        "procgen: {} ready in {:.2} s; {} frames, longest frame {:.1} ms",
        layout.source.describe(),
        report.seconds,
        report.frames,
        1e3 * report.longest_frame_s
    );
    commands.insert_resource(report);
    commands.insert_resource(PreparedSector {
        request: task.request.clone(),
        layout,
    });
    commands.remove_resource::<SectorTask>();
    let Some(clock_was_paused) = task.hold else {
        return;
    };
    if !clock_was_paused {
        virt.unpause();
    }
    if matches!(state.get(), AppState::Title | AppState::Briefing) {
        next.set(AppState::Dive);
    }
}

/// `OnEnter(Dive)` ([`SectorSystems::Setup`]): the prepared sector if it
/// matches the dive's request, else resolve it now; insert it
/// as the [`SectorLayout`] and the [`CurrentSector`].
pub fn setup_sector(world: &mut World) {
    let request = current_request(world);
    let prepared = world.remove_resource::<PreparedSector>();
    let layout = match prepared {
        Some(p) if p.request == request => p.layout,
        _ => resolve(&request),
    };
    world.insert_resource(CurrentSector {
        volume: layout.volume.clone(),
    });
    world.insert_resource(layout);
}

fn forget_layout(mut commands: Commands) {
    commands.remove_resource::<SectorLayout>();
}

/// Checksum contribution of the dive's layout.
fn hash_layout(layout: Res<SectorLayout>, mut hash: ResMut<StateHash>) {
    hash.add("trench.layout", |h| layout.hash_into(h));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_ron_round_trips_with_defaults() {
        let c: SectorChoice = ron::from_str("Generated(index: 2)").expect("ron");
        assert_eq!(
            c,
            SectorChoice::Generated {
                campaign: None,
                index: 2,
                retries: DEFAULT_RETRIES
            }
        );
        let c: SectorChoice = ron::from_str("Generated()").expect("ron");
        assert_eq!(c, SectorChoice::generated(0));
        let c: SectorChoice =
            ron::from_str("Generated(campaign: Some(19), retries: 0)").expect("ron");
        assert_eq!(
            c,
            SectorChoice::Generated {
                campaign: Some(19),
                index: 0,
                retries: 0
            }
        );
        let text = ron::to_string(&c).expect("ser");
        assert_eq!(ron::from_str::<SectorChoice>(&text).expect("de"), c);
        assert_eq!(
            ron::from_str::<SectorChoice>("Test").expect("ron"),
            SectorChoice::Test
        );
    }

    #[test]
    fn the_campaign_is_the_run_seeds_stream_unless_named() {
        let cfg = GenConfig::default();
        let r = SectorRequest::new(SectorChoice::generated(0), Seed(5), &cfg);
        let SectorRequest::Generated { campaign, .. } = r else {
            panic!("generated");
        };
        assert_eq!(campaign, Seed(5).derive(CAMPAIGN_STREAM));
        let named = SectorChoice::Generated {
            campaign: Some(19),
            index: 0,
            retries: 8,
        };
        let SectorRequest::Generated { campaign, .. } = SectorRequest::new(named, Seed(5), &cfg)
        else {
            panic!("generated");
        };
        assert_eq!(campaign, Seed(19));
        assert_eq!(
            SectorRequest::new(SectorChoice::Test, Seed(5), &cfg),
            SectorRequest::Test
        );
    }

    #[test]
    fn retry_seeds_are_derived() {
        let c = Seed(7);
        assert_eq!(attempt_seed(c, 0), c);
        assert_eq!(attempt_seed(c, 3), c.derive("retry/3"));
        assert_ne!(attempt_seed(c, 1), attempt_seed(c, 2));
    }

    /// Campaign seed 19 is rejected on attempt 0 (no recorder chambers far
    /// enough apart, Q84); a retry is accepted.
    /// What a browser's page and worker send each other (Q329, `web`): the
    /// request in RON, the sector in `postcard`. Neither may change a bit, or
    /// a browser would dive in another cave than the same seed elsewhere.
    #[test]
    fn a_sector_survives_the_trip_from_a_browsers_worker() {
        let cfg = GenConfig::default();
        for index in 0..3 {
            let req = SectorRequest::new(SectorChoice::generated(index), Seed(3), &cfg);
            let text = ron::to_string(&req).expect("ron");
            assert_eq!(ron::from_str::<SectorRequest>(&text).expect("ron"), req);
            let found = find_sector(&req);
            assert!(found.sector.is_some(), "sector {index} is generated");
            let bytes = postcard::to_allocvec(&found).expect("postcard");
            let back: FoundSector = postcard::from_bytes(&bytes).expect("postcard");
            assert_eq!(back, found);
        }
    }

    #[test]
    fn a_rejected_seed_is_retried() {
        let req = SectorRequest::new(
            SectorChoice::Generated {
                campaign: Some(19),
                index: 0,
                retries: 8,
            },
            Seed(0),
            &GenConfig::default(),
        );
        let layout = resolve(&req);
        match layout.source {
            SectorSource::Generated {
                campaign, attempt, ..
            } => {
                assert_eq!(campaign, Seed(19));
                assert!(attempt >= 1, "attempt {attempt}");
            }
            other => panic!("{other:?}"),
        }
        // No retries: the fallback.
        let req = SectorRequest::new(
            SectorChoice::Generated {
                campaign: Some(19),
                index: 0,
                retries: 0,
            },
            Seed(0),
            &GenConfig::default(),
        );
        assert!(matches!(
            resolve(&req).source,
            SectorSource::Fallback { attempts: 1, .. }
        ));
    }

    #[test]
    fn the_spawn_faces_a_passage_mouth() {
        let s = generate(Seed(2), 0, &GenConfig::default()).expect("seed 2 generates");
        let h = spawn_heading(&s);
        assert!((0.0..std::f32::consts::TAU).contains(&h), "{h}");
        // Some chamber link leaves the spawn in that direction.
        let spawn = s.placements.spawn.at;
        let dir = Vec2::new(h.sin(), h.cos());
        let hit = s.nav.links.iter().any(|l| {
            let other = if l.a == s.placements.spawn.node {
                l.b
            } else if l.b == s.placements.spawn.node {
                l.a
            } else {
                return false;
            };
            let p = s.nav.nodes[other as usize].pos;
            let v = Vec2::new(p.x - spawn.x, p.y - spawn.y).normalize();
            v.dot(dir) > 0.999
        });
        assert!(hit, "heading {h} points at no passage mouth");
    }
}
