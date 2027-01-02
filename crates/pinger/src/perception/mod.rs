//! Everything the player can perceive, as data (ADR 0008 R3).
//!
//! Renderers and audio draw these; agents get them serialised in their
//! observations. Perception systems run late in `FixedUpdate`, after the
//! systems whose output they read ([`PerceptionSystems`]: the wave backend,
//! the vessel step), and read only what the player could see, hear or feel:
//! never materials, hidden pending state or other world truth.
//!
//! | Module | Data | Since |
//! |---|---|---|
//! | [`scope`] | [`ScopeObservation`]: the phosphor persistence of the wave window, downsampled and quantised | P1-13 |
//! | [`screenshot`] | [`ScreenshotObservation`]: the whole CRT screen read back from the GPU (`headless-gpu`), as PNG on the wire | P1-14 |
//! | [`impact`] | [`ImpactObservation`]: the last hull impact as felt (when, how hard, which side, whether it hurt) and a count | P2-13 |
//! | [`fathometer`] | [`FathometerState`]: the vertical echo sounder's trace, caret, crush line, thermoclines and echo blips, in a dive | P2-11 |
//! | [`hud`] | [`HudState`]: the cockpit gauges and lit alarms, at gauge precision (the sonar capacitor gauge since P2-17) | P2-12 |
//! | [`sonar`] | [`SonarObservation`]: pings refused for lack of charge (the "dry click"): the last one and a count | P2-17 |
//! | [`passive`] | [`AmbientSweep`] / [`PassiveObservation`]: the passive ambient sweep, a slow silent beam that faintly paints nearby walls, masked by the sub's own noise; [`PassiveRaster`] is how the scope shows it | P2-18 |
//! | [`hearing`] | [`HearingState`]: what the sub's hydrophone hears, as [`HeardCue`]s (signature, band, level, SNR, quantised bearing and elevation, onset, duration; own sounds as `self` cues), delayed by the travel time and masked by the sub's own noise | P3-10 |
//! | [`waterfall`] | [`BearingWaterfall`]: the passive sonar's bearing-time record, every heard contact at its bearing with time running down | Q254 |
//! | [`bearing`] | [`BearingRing`]: the optional accessibility bearing ring, heard contacts as fading 30° arcs; [`SweepSmear`]: heard bearings smeared faintly on the passive sweep, out to its masked range | P5-06 |
//! | [`screen`] | [`ScreenModel`] / [`screen_model`]: the screen as a `UiScreen` (title, body, items with ids, settings with ranges); [`MenuCursor`] is the human menu highlight | P6-01 |
//! | [`console`] | [`ConsoleFocus`]: which view of the cockpit console is up (the whole console or one instrument), from `PilotAction::Focus` | Q270 |
//! | [`thermocline`] | [`ThermoclineObservation`] / [`ThermoclineCrossed`]: thermocline crossings as felt (tick, direction, the layer's depth) and a count; [`CommsDropout`], the comms dropout hook after one | P5-04 |
//! | [`briefing_map`] | [`BriefingMap`]: the wireframe map of the dive's sector, on the briefing and the pause screen (Q357): rooms, main passages, recorder rooms, start, buoy, thermal layers | Q324 |
//! | [`moss`] | [`MossComms`]: the voiced line Moss is saying (id, text, start), from perceived triggers and `moss_lines.ron` | 2026-12-18 |

pub mod amber;
pub mod bearing;
pub mod briefing_map;
pub mod console;
pub mod fathometer;
pub mod guidance;
pub mod hearing;
pub mod hud;
pub mod impact;
pub mod moss;
pub mod passive;
pub mod scope;
pub mod screen;
pub mod screenshot;
pub mod sonar;
pub mod thermocline;
pub mod waterfall;

use bevy::prelude::*;

pub use bearing::{BearingRing, BearingRingTuning, RingArc, Streak, SweepSmear};
pub use briefing_map::{BriefingMap, BriefingMapTuning};
pub use console::ConsoleFocus;
pub use fathometer::{
    DepthRange, EchoBlip, EchoSurface, Fathometer, FathometerInput, FathometerState,
    FathometerTuning, TraceSample,
};
pub use guidance::{BuoyMark, Guidance, GuidanceFix, GuidanceTuning, Leg};
pub use hearing::{Elevation, HeardCue, HearingState, HydrophoneTuning};
pub use hud::HudState;
pub use impact::{ImpactFeel, ImpactObservation, ImpactSeverity, ImpactSide};
pub use moss::{MossComms, MossIdle, MossIdleClip, MossLine, MossLines, MossTrigger, Speaking};
pub use passive::{AmbientSweep, DotSeen, PassiveObservation, PassiveRaster, SweepLine};
pub use scope::{
    LatestScope, ScopeCapture, ScopeObservation, ScopeQuantisation, ScopeRange, ScopeTuning,
};
pub use screen::{MenuCursor, ScreenModel, screen_model};
pub use screenshot::{
    LatestScreenshot, SCREENSHOT_LAG_TICKS, ScreenshotCapture, ScreenshotObservation,
};
pub use sonar::{PingRefused, SonarObservation};
pub use thermocline::{
    CommsDropout, CrossingDirection, ThermoclineCrossed, ThermoclineFxTuning,
    ThermoclineObservation,
};
pub use waterfall::{BearingWaterfall, WaterfallRow, WaterfallTuning};

use crate::acoustics::AcousticsSystems;
use crate::determinism::DeterminismSystems;
use crate::settings::SettingsSystems;
use crate::state::AppState;
use crate::trench::{CurrentSector, PreparedSector, SliceStream, TrenchSystems};
use crate::vessel::VesselSystems;
use crate::wave::WaveSystems;

/// Perception systems in `FixedUpdate`, after [`WaveSystems::Backend`].
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum PerceptionSystems {
    /// [`scope::capture_scope`]: builds the [`ScopeObservation`] on request.
    Scope,
    /// [`scope::switch_range`]: the [`ScopeRange`] switch, before
    /// [`PerceptionSystems::Scope`] and [`PerceptionSystems::Hud`], so
    /// both show the range this tick's command chose.
    Range,
    /// [`ImpactObservation`] from this tick's hull impacts, right after
    /// [`VesselSystems::Step`].
    Impact,
    /// [`fathometer::update_fathometer`]: the [`Fathometer`], in a dive,
    /// after [`VesselSystems::Step`] (the sub has moved, its pings are out).
    Fathometer,
    /// [`HudState`] from the vessel, this tick's levers and the impacts,
    /// after [`PerceptionSystems::Impact`].
    Hud,
    /// [`SonarObservation`] from this tick's refused pings, right after
    /// [`VesselSystems::Step`].
    Sonar,
    /// [`passive::sweep_passive`]: the [`AmbientSweep`], in a dive, after
    /// [`VesselSystems::Step`] (the sub has moved and made this tick's
    /// sounds) and [`TrenchSystems::Stream`] (the active slice is this
    /// tick's). Before [`PerceptionSystems::Scope`], so the scope raster
    /// shows this tick's dots.
    Passive,
    /// [`hearing::hear_hydrophone`]: the [`HearingState`], in a dive, after
    /// [`AcousticsSystems::Record`] (so after [`VesselSystems::Step`] and
    /// every other producer of sounds: this tick's sounds are in flight).
    Hearing,
    /// [`bearing::derive_bearings`]: the [`BearingRing`] and [`SweepSmear`],
    /// in a dive, after [`PerceptionSystems::Hearing`] and
    /// [`PerceptionSystems::Passive`] (this tick's cues and sweep range) and
    /// after the settings are applied.
    Bearings,
    /// [`thermocline::detect_crossings`]: the [`ThermoclineObservation`]
    /// and [`CommsDropout`], in a dive, after [`VesselSystems::Step`] (the
    /// sub's depth of this tick).
    Thermocline,
    /// [`guidance::derive_guidance`]: Moss's [`Guidance`], in a dive, after
    /// [`VesselSystems::Step`], the recorders' step and
    /// [`PerceptionSystems::Thermocline`] (this tick's position, pings,
    /// recoveries and comms dropout).
    Guidance,
    /// [`moss::derive_moss`]: what Moss says ([`MossComms`]), in a dive,
    /// after [`PerceptionSystems::Guidance`] and
    /// [`PerceptionSystems::Hearing`] and [`PerceptionSystems::Hud`] (this
    /// tick's cues, impacts, gauges, cargo and dropout), and
    /// [`WaveSystems::Emit`] (the ping fronts, for the amber contours).
    Moss,
}

/// Perception data. Part of [`PingerCorePlugin`](crate::PingerCorePlugin);
/// headless-safe. Its tunables ([`ScopeTuning`]) are registered by
/// [`GameTunablesPlugin`](crate::tuning::GameTunablesPlugin).
///
/// Screenshots need a render target ([`OffscreenTarget`](crate::runtime::OffscreenTarget),
/// `headless-gpu`); elsewhere [`ScreenshotCapture`] does nothing and
/// [`LatestScreenshot`] stays empty.
///
/// The scope and screenshots are derived from hashed state and add nothing to
/// the determinism checksum. The [`Fathometer`] carries history (its trace and
/// the echoes in flight), so it is hashed, and so is the [`AmbientSweep`]
/// (its dots, beam and the own impulses still sounding), and the
/// [`HearingState`] (active and recent cues, the ear, own impulses). The
/// [`BearingRing`], [`SweepSmear`] and [`BearingWaterfall`] are presentation
/// derived from the cues and the sweep, and are not hashed; nor is Moss's
/// [`Guidance`], which follows from the sub's track, the recorders and the dropout,
/// nor the [`BriefingMap`], which follows from the sector. The [`ThermoclineObservation`] and
/// [`CommsDropout`] carry history (which side of each layer the sub is on),
/// so they are hashed.
pub struct PerceptionPlugin;

impl Plugin for PerceptionPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ScopeCapture>()
            .init_resource::<LatestScope>()
            .init_resource::<ScopeRange>()
            .configure_sets(
                FixedUpdate,
                (
                    PerceptionSystems::Scope.after(PerceptionSystems::Range),
                    PerceptionSystems::Hud.after(PerceptionSystems::Range),
                ),
            )
            .init_resource::<ConsoleFocus>()
            .add_systems(
                OnEnter(AppState::Dive),
                (scope::reset_range, console::reset_focus),
            )
            .add_systems(
                FixedUpdate,
                (scope::switch_range, console::switch_focus).in_set(PerceptionSystems::Range),
            )
            .add_systems(
                FixedLast,
                (scope::hash_range, console::hash_focus).in_set(DeterminismSystems::Contribute),
            )
            .init_resource::<ScreenshotCapture>()
            .init_resource::<LatestScreenshot>()
            .init_resource::<ImpactObservation>()
            .init_resource::<HudState>()
            .init_resource::<SonarObservation>()
            .init_resource::<ScreenModel>()
            .init_resource::<MenuCursor>()
            .add_systems(Update, screen::refresh_screen_model)
            .add_systems(
                Last,
                screenshot::request_screenshot.run_if(screenshot::screenshot_requested),
            )
            .add_observer(screenshot::receive_screenshot)
            .configure_sets(
                FixedUpdate,
                (
                    PerceptionSystems::Scope.after(WaveSystems::Backend),
                    PerceptionSystems::Impact.after(VesselSystems::Step),
                    PerceptionSystems::Hud.after(PerceptionSystems::Impact),
                    PerceptionSystems::Sonar.after(VesselSystems::Step),
                ),
            )
            .add_systems(
                OnEnter(AppState::Dive),
                (impact::reset_impacts, hud::reset_gauges, sonar::reset_sonar),
            )
            .add_systems(
                FixedUpdate,
                (
                    impact::feel_impacts.in_set(PerceptionSystems::Impact),
                    sonar::hear_dry_clicks.in_set(PerceptionSystems::Sonar),
                    hud::read_gauges
                        .in_set(PerceptionSystems::Hud)
                        .run_if(in_state(AppState::Dive)),
                ),
            )
            .add_systems(
                FixedUpdate,
                scope::capture_scope
                    .in_set(PerceptionSystems::Scope)
                    .run_if(scope::capture_requested),
            )
            .configure_sets(
                FixedUpdate,
                PerceptionSystems::Fathometer.after(VesselSystems::Step),
            )
            .add_systems(OnEnter(AppState::Dive), fathometer::start_fathometer)
            .add_systems(OnExit(AppState::Dive), fathometer::stop_fathometer)
            .add_systems(
                FixedUpdate,
                fathometer::update_fathometer
                    .in_set(PerceptionSystems::Fathometer)
                    .run_if(in_state(AppState::Dive))
                    .run_if(resource_exists::<Fathometer>)
                    .run_if(resource_exists::<CurrentSector>),
            )
            .add_systems(
                FixedLast,
                fathometer::hash_fathometer.in_set(DeterminismSystems::Contribute),
            )
            .configure_sets(
                FixedUpdate,
                (
                    PerceptionSystems::Passive
                        .after(VesselSystems::Step)
                        .after(TrenchSystems::Stream),
                    PerceptionSystems::Scope.after(PerceptionSystems::Passive),
                    PerceptionSystems::Scope.after(PerceptionSystems::Bearings),
                ),
            )
            .add_systems(OnEnter(AppState::Dive), passive::start_sweep)
            .add_systems(OnExit(AppState::Dive), passive::stop_sweep)
            .add_systems(
                FixedUpdate,
                passive::sweep_passive
                    .in_set(PerceptionSystems::Passive)
                    .run_if(in_state(AppState::Dive))
                    .run_if(resource_exists::<AmbientSweep>)
                    .run_if(resource_exists::<SliceStream>),
            )
            .add_systems(
                FixedLast,
                passive::hash_passive.in_set(DeterminismSystems::Contribute),
            )
            .configure_sets(
                FixedUpdate,
                PerceptionSystems::Hearing.after(AcousticsSystems::Record),
            )
            .add_systems(OnEnter(AppState::Dive), hearing::start_hearing)
            .add_systems(OnExit(AppState::Dive), hearing::stop_hearing)
            .add_systems(
                FixedUpdate,
                hearing::hear_hydrophone
                    .in_set(PerceptionSystems::Hearing)
                    .run_if(in_state(AppState::Dive))
                    .run_if(resource_exists::<HearingState>),
            )
            .add_systems(
                FixedLast,
                hearing::hash_hearing.in_set(DeterminismSystems::Contribute),
            )
            .init_resource::<BearingRing>()
            .init_resource::<SweepSmear>()
            .configure_sets(
                FixedUpdate,
                PerceptionSystems::Bearings
                    .after(PerceptionSystems::Hearing)
                    .after(PerceptionSystems::Passive)
                    .after(SettingsSystems::Apply),
            )
            .add_systems(OnExit(AppState::Dive), bearing::clear_bearings)
            .add_systems(
                FixedUpdate,
                bearing::derive_bearings
                    .in_set(PerceptionSystems::Bearings)
                    .run_if(in_state(AppState::Dive)),
            )
            .init_resource::<BearingWaterfall>()
            .add_systems(OnExit(AppState::Dive), waterfall::clear_waterfall)
            .add_systems(
                FixedUpdate,
                waterfall::derive_waterfall
                    .in_set(PerceptionSystems::Bearings)
                    .run_if(in_state(AppState::Dive)),
            )
            .init_resource::<ThermoclineObservation>()
            .init_resource::<CommsDropout>()
            .add_message::<ThermoclineCrossed>()
            .configure_sets(
                FixedUpdate,
                PerceptionSystems::Thermocline.after(VesselSystems::Step),
            )
            .add_systems(OnEnter(AppState::Dive), thermocline::reset_thermocline)
            .add_systems(
                FixedUpdate,
                thermocline::detect_crossings
                    .in_set(PerceptionSystems::Thermocline)
                    .run_if(in_state(AppState::Dive))
                    .run_if(resource_exists::<CurrentSector>),
            )
            .add_systems(
                FixedLast,
                thermocline::hash_thermocline.in_set(DeterminismSystems::Contribute),
            )
            .add_systems(
                FixedUpdate,
                briefing_map::chart_sector
                    // The rules prepare the sector it charts.
                    .after(crate::flow::FlowSystems::Rules)
                    .run_if(in_state(AppState::Briefing))
                    .run_if(resource_exists::<PreparedSector>),
            )
            .add_systems(OnExit(AppState::Briefing), briefing_map::put_map_away)
            .add_systems(
                PreUpdate,
                briefing_map::unfold_on_pause
                    .after(crate::flow::menu::MenuSystems::Layer)
                    .run_if(in_state(AppState::Dive))
                    .run_if(resource_exists::<crate::flow::MenuOverlay>)
                    .run_if(resource_exists::<crate::trench::SectorLayout>),
            )
            .init_resource::<Guidance>()
            .configure_sets(
                FixedUpdate,
                PerceptionSystems::Guidance
                    .after(VesselSystems::Step)
                    .after(crate::recorders::RecorderSystems::Step)
                    .after(PerceptionSystems::Thermocline),
            )
            .add_systems(OnExit(AppState::Dive), guidance::clear_guidance)
            .add_systems(
                FixedUpdate,
                guidance::derive_guidance
                    .in_set(PerceptionSystems::Guidance)
                    .run_if(in_state(AppState::Dive)),
            )
            .init_resource::<MossComms>()
            .configure_sets(
                FixedUpdate,
                PerceptionSystems::Moss
                    .after(PerceptionSystems::Guidance)
                    .after(PerceptionSystems::Hearing)
                    .after(PerceptionSystems::Impact)
                    .after(PerceptionSystems::Hud)
                    .after(WaveSystems::Emit),
            )
            .add_systems(OnEnter(AppState::Dive), moss::reset_moss)
            .add_systems(OnExit(AppState::Dive), moss::clear_moss)
            .add_systems(
                FixedUpdate,
                moss::derive_moss
                    .in_set(PerceptionSystems::Moss)
                    .run_if(in_state(AppState::Dive)),
            );
    }
}
