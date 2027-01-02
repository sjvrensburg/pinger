//! Observation assembly (P2-14): the game's perception data as a protocol
//! [`Observation`], read from a `&World` (so building one never changes the
//! game).
//!
//! # Fair
//! * `scope`: [`ScopeObservation::from_field`] built on demand from the
//!   displayed phosphor (identical to what `capture_scope` would build this
//!   tick); absent on the GPU backend, which has no CPU phosphor field.
//! * `screenshot`: the newest [`LatestScreenshot`] (`headless-gpu`; it lags
//!   [`SCREENSHOT_LAG_TICKS`](crate::perception::SCREENSHOT_LAG_TICKS)).
//! * `hud`: [`HudState`] (P2-12): the cockpit gauges and lit alarms at the
//!   gauges' precision, in a dive. No position, no ballast fill, no hidden
//!   model state.
//! * `fathometer`: [`FathometerState`](crate::perception::FathometerState) as is.
//! * `impact`: [`ImpactObservation`] as is.
//! * `sonar`: [`SonarObservation`] (P2-17): refused pings only; the gauge is in `hud`.
//! * `passive`: [`PassiveObservation`] (P2-18): the ambient sweep's beam
//!   bearing, range and visible dots relative to the sub, quantised (dots
//!   only with `ObsConfig.passive_dots`). The scope's PNG raster draws the
//!   same dots and beam line ([`ScopeObservation::with_sweep`]).
//! * `heard`: [`HearingState`] (P3-10): the hydrophone's active and recent
//!   [`HeardCue`](crate::perception::HeardCue)s as they are (signature,
//!   band, whole-dB level and SNR, quantised and jittered bearing, coarse
//!   elevation, onset, duration, `is_self`). Never the origin or the range.
//! * `events`: the recent [`AgentEvents`](super::events::AgentEvents).
//! * `ui`: the [`screen_model`] (P6-01): the screen's title, body, items and
//!   settings, as drawn.
//! * `dive_end`: [`DiveEnded`](crate::vessel::DiveEnded), from the tick the
//!   dive ended through the debrief.
//! * `debrief`: the [`DiveReport`](crate::flow::DiveReport) on the
//!   extraction and debrief screens.
//! * `briefing_map`: the [`BriefingMap`](crate::perception::BriefingMap)
//!   (Q324), on the briefing only: rooms, main passages, recorder rooms,
//!   start and buoy, relative to the start and rounded. Never the side
//!   passages, the recorders' spots or anything that lives there.
//! * `guidance`: Moss's directions ([`crate::perception::guidance`], Q255,
//!   Q259): the current leg as called from the last fix of the sub (compass
//!   point, rough distance, charted depth), the tick of that fix and the
//!   last call. In a dive only. Fair: it is what the comms readout and the
//!   scope's mark show.
//! * `campaign`: where the campaign stands ([`crate::campaign`], Q248), as
//!   the briefing and debrief print it; never its seed.
//!
//! # Oracle
//! Only with [`Channel::Oracle`], beside the fair [`Observation`] in an
//! [`ObservationMsg`] (never in it): the true sub, sector, sonar, creatures
//! and nav graph ([`super::oracle`], P3-11).

use bevy::prelude::*;
use pinger_acoustics::passive::PassiveTuning;
use pinger_agent_protocol::{
    AirLamp, ArmLamp, CargoFrame, Channel, CueElevation, EchoSurface, FathometerBlip,
    FathometerFrame, FathometerSample, FaultReadout, HearingReadout, HudFrame, HudImpact,
    HudSystems, HudWarning, HullSide, ImpactFelt, ImpactReadout, ImpactSeverity, ObsConfig,
    Observation, ObservationMsg, PassiveDot, PassiveReadout, PingRefusal, PumpLamp, Severity,
    SonarGauge, SonarReadout, SonarReady, SoundBand, SwitchLamp, TrimSetting, WarningKind,
};
use pinger_core::Band;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_vessel::ResourceKind;

use super::events::AgentEvents;
use super::oracle::oracle;
use crate::crt::CrtTuning;
use crate::perception::hud;
use crate::perception::passive::{DOT_QUANTUM_M, RANGE_QUANTUM_M};
use crate::perception::{
    AmbientSweep, BearingRingTuning, Elevation, Fathometer, FathometerState, HeardCue,
    HearingState, HudState, ImpactObservation, LatestScreenshot, PassiveObservation,
    ScopeObservation, ScopeTuning, SonarObservation, SweepSmear,
};
use crate::perception::{ImpactFeel, ImpactSide, screen_model};
use crate::sim::SimTick;
use crate::state::AppState;
use crate::tuning::Tuned;
use crate::vessel::Vessel;
use crate::wave::{PhosphorField, WaveFocus};

/// The protocol's screen id of an [`AppState`].
pub fn screen_id(state: AppState) -> &'static str {
    match state {
        AppState::Boot => "boot",
        AppState::Title => "title",
        AppState::Briefing => "briefing",
        AppState::Surface => "surface",
        AppState::Dive => "dive",
        AppState::Extraction => "extraction",
        AppState::Debrief => "debrief",
        AppState::Sandbox => "sandbox",
    }
}

/// A resource alarm's kind as the protocol names it.
pub fn warning_kind(kind: ResourceKind) -> WarningKind {
    match kind {
        ResourceKind::Battery => WarningKind::Battery,
        ResourceKind::Oxygen => WarningKind::Oxygen,
        ResourceKind::Co2 => WarningKind::Co2,
        ResourceKind::Hull => WarningKind::Hull,
    }
}

/// An alarm level as the protocol names it.
pub fn severity(s: pinger_vessel::Severity) -> Severity {
    match s {
        pinger_vessel::Severity::Warning => Severity::Warning,
        pinger_vessel::Severity::Critical => Severity::Critical,
        pinger_vessel::Severity::Failure => Severity::Failure,
    }
}

/// An impact's severity as the protocol names it.
pub fn impact_severity(s: crate::perception::ImpactSeverity) -> ImpactSeverity {
    match s {
        crate::perception::ImpactSeverity::Scrape => ImpactSeverity::Scrape,
        crate::perception::ImpactSeverity::Damaging => ImpactSeverity::Damaging,
    }
}

/// A hull side as the protocol names it.
pub fn hull_side(s: ImpactSide) -> HullSide {
    match s {
        ImpactSide::Bow => HullSide::Bow,
        ImpactSide::Stern => HullSide::Stern,
        ImpactSide::Starboard => HullSide::Starboard,
        ImpactSide::Port => HullSide::Port,
        ImpactSide::Keel => HullSide::Keel,
        ImpactSide::Top => HullSide::Top,
    }
}

/// The cockpit gauges on the wire (values already at gauge precision).
pub fn hud_frame(h: &HudState) -> HudFrame {
    let lamp = |l: hud::SwitchLamp| match l {
        hud::SwitchLamp::Off => SwitchLamp::Off,
        hud::SwitchLamp::On => SwitchLamp::On,
        hud::SwitchLamp::NoPower => SwitchLamp::NoPower,
    };
    HudFrame {
        depth_m: h.depth_m,
        depth_rating_m: h.depth_rating_m,
        heading_deg: h.heading_deg,
        speed_mps: h.speed_mps,
        throttle_pct: h.throttle_pct,
        cavitating: h.cavitating,
        silent_running: h.silent_running,
        trim: match h.trim {
            hud::HudTrim::Positive => TrimSetting::Positive,
            hud::HudTrim::Neutral => TrimSetting::Neutral,
            hud::HudTrim::Negative => TrimSetting::Negative,
        },
        pumps: match h.pumps {
            hud::PumpActivity::Idle => PumpLamp::Idle,
            hud::PumpActivity::Filling => PumpLamp::Filling,
            hud::PumpActivity::Emptying => PumpLamp::Emptying,
        },
        battery_pct: h.battery_pct,
        power_w: h.power_w,
        o2_pct: h.o2_pct,
        co2_pct: h.co2_pct,
        hull_pct: h.hull_pct,
        systems: HudSystems {
            scrubber: lamp(h.systems.scrubber),
            thrusters: lamp(h.systems.thrusters),
        },
        warnings: h
            .warnings
            .iter()
            .map(|w| HudWarning {
                kind: match w.kind {
                    hud::WarningKind::Battery => WarningKind::Battery,
                    hud::WarningKind::Oxygen => WarningKind::Oxygen,
                    hud::WarningKind::Co2 => WarningKind::Co2,
                    hud::WarningKind::Hull => WarningKind::Hull,
                    hud::WarningKind::OverDepth => WarningKind::OverDepth,
                    hud::WarningKind::SonarFault => WarningKind::SonarFault,
                    hud::WarningKind::ThrusterFault => WarningKind::ThrusterFault,
                    hud::WarningKind::ScrubberFault => WarningKind::ScrubberFault,
                },
                severity: severity(w.severity),
            })
            .collect(),
        impact: h.impact.map(|i| HudImpact {
            side: hull_side(i.side),
            severity: impact_severity(i.severity),
        }),
        sonar: h.sonar.map(|g| SonarGauge {
            segments: g.segments,
            lit: g.lit,
            ready: SonarReady {
                tick: g.ready.tick,
                sweep: g.ready.sweep,
            },
        }),
        decoys: h.decoys,
        scope_range_m: h.scope_range_m,
        cargo: h.cargo.map(cargo_frame),
        view: h.view,
        faults: h
            .faults
            .iter()
            .map(|f| FaultReadout {
                kind: match f.kind {
                    hud::WarningKind::SonarFault => WarningKind::SonarFault,
                    hud::WarningKind::ThrusterFault => WarningKind::ThrusterFault,
                    hud::WarningKind::ScrubberFault => WarningKind::ScrubberFault,
                    _ => unreachable!("only fault kinds in the faults vec"),
                },
                seconds: f.seconds,
            })
            .collect(),
    }
}

/// The cargo panel on the wire (P6-02).
pub fn cargo_frame(c: crate::recorders::HudCargo) -> CargoFrame {
    use crate::recorders::{AirLamp as L, ArmLamp as A};
    CargoFrame {
        recorders_aboard: c.recorders,
        recorders_total: c.recorders_total,
        in_reach: c.in_reach,
        arm: match c.arm {
            A::Idle => ArmLamp::Idle,
            A::Working => ArmLamp::Working,
            A::Recovered => ArmLamp::Recovered,
            A::Cancelled => ArmLamp::Cancelled,
            A::NothingInReach => ArmLamp::NothingInReach,
            A::AirAboard => ArmLamp::AirAboard,
        },
        arm_pct: c.arm_pct,
        at_buoy: c.at_buoy,
        dock_ready: c.dock_ready,
        docking_pct: c.docking_pct,
        air: match c.air {
            L::None => AirLamp::None,
            L::Ready => AirLamp::Ready,
            L::Coming => AirLamp::Coming,
            L::Waiting => AirLamp::Waiting,
            L::Spent => AirLamp::Spent,
        },
        air_callable: c.air_callable,
        air_in_reach: c.air_in_reach,
        air_eta_s: c.air_eta_s,
        air_flow_s: c.air_flow_s,
    }
}

/// The fathometer strip on the wire (the trace only if `trace`).
pub fn fathometer_frame(f: &FathometerState, trace: bool) -> FathometerFrame {
    FathometerFrame {
        now_s: f.now_s,
        sample_period_s: f.sample_period_s,
        history_s: f.history_s,
        trace: if trace {
            f.trace
                .iter()
                .map(|t| FathometerSample {
                    t_s: t.t_s,
                    depth_m: t.depth_m,
                    ceiling_m: t.ceiling_m,
                    floor_m: t.floor_m,
                    floor_soft: t.floor_soft,
                })
                .collect()
        } else {
            Vec::new()
        },
        depth_m: f.depth_m,
        v_z_mps: f.v_z_mps,
        range_top_m: f.range.top_m,
        range_bottom_m: f.range.bottom_m,
        crush_depth_m: f.crush_depth_m,
        thermoclines_m: f.thermoclines_m.clone(),
        water_layer: f.water_layer,
        layer_above_m: f.layer_above_m,
        layer_below_m: f.layer_below_m,
        blips: f
            .blips
            .iter()
            .map(|b| FathometerBlip {
                surface: match b.surface {
                    crate::perception::EchoSurface::Ceiling => EchoSurface::Ceiling,
                    crate::perception::EchoSurface::Floor => EchoSurface::Floor,
                },
                depth_m: b.depth_m,
                soft: b.soft,
                ping_t_s: b.ping_t_s,
                heard_t_s: b.heard_t_s,
            })
            .collect(),
        ceiling_warning: f.ceiling_warning,
        floor_warning: f.floor_warning,
        clearance_up_m: f.clearance_up_m,
        clearance_down_m: f.clearance_down_m,
        ahead: f
            .ahead
            .as_ref()
            .map(|a| pinger_agent_protocol::FathometerAhead {
                ping_t_s: a.ping_t_s,
                bearing_deg: a.bearing_deg,
                reach_m: a.reach_m,
                advanced_m: a.advanced_m,
                blocked_m: a.blocked_m,
                samples: a
                    .samples
                    .iter()
                    .map(|s| pinger_agent_protocol::FathometerAheadSample {
                        range_m: s.range_m,
                        ceiling_m: s.ceiling_m,
                        floor_m: s.floor_m,
                        floor_soft: s.floor_soft,
                    })
                    .collect(),
            }),
    }
}

/// A felt impact on the wire.
pub fn impact_felt(f: &ImpactFeel) -> ImpactFelt {
    ImpactFelt {
        tick: f.tick,
        speed_mps: f.speed_mps,
        severity: impact_severity(f.severity),
        side: hull_side(f.side),
    }
}

/// The sub, if a dive is on.
pub fn the_sub(world: &World) -> Option<&Vessel> {
    let mut q = world.try_query::<&Vessel>()?;
    q.iter(world).next()
}

fn the_focus(world: &World) -> Option<WaveFocus> {
    let mut q = world.try_query::<&WaveFocus>()?;
    q.iter(world).next().copied()
}

/// The whole message for `channel`: the fair [`observation`] and, on the
/// oracle channel only, the oracle part (see the [module docs](self)).
pub fn message(world: &World, channel: Channel, cfg: &ObsConfig) -> ObservationMsg {
    ObservationMsg {
        fair: observation(world, channel, cfg),
        oracle: (channel == Channel::Oracle).then(|| oracle(world, cfg)),
    }
}

/// The fair observation of `world`, stamped with `channel` (see the
/// [module docs](self)). Never oracle data, on either channel.
pub fn observation(world: &World, channel: Channel, cfg: &ObsConfig) -> Observation {
    let tick = world.resource::<SimTick>().0;
    let state = *world.resource::<State<AppState>>().get();
    let events = world
        .get_resource::<AgentEvents>()
        .map_or_else(Vec::new, |ev| {
            let window = (f64::from(cfg.recent_events_s.max(0.0)) * FIXED_TICK_HZ).round() as u64;
            ev.recent(tick, window, cfg.max_events as usize).to_vec()
        });

    let scope = cfg
        .scope
        .then(|| {
            let field = world.get_resource::<PhosphorField>()?;
            let crt = world.get_resource::<Tuned<CrtTuning>>()?;
            let tuning = world.get_resource::<Tuned<ScopeTuning>>()?;
            let focus = the_focus(world);
            let crt = world
                .get_resource::<crate::perception::ScopeRange>()
                .map_or(crt.0, |r| r.of(crt));
            let crt = &crt;
            let mut obs =
                ScopeObservation::from_field(field, focus.as_ref(), crt.view_cells, tuning)?;
            if let (Some(sweep), Some(f), Some(passive)) = (
                world.get_resource::<AmbientSweep>(),
                focus.as_ref(),
                world.get_resource::<Tuned<PassiveTuning>>(),
            ) {
                obs = obs.with_sweep(sweep, f.pos, passive, crt.green_gain);
                if let (Some(smear), Some(t)) = (
                    world.get_resource::<SweepSmear>(),
                    world.get_resource::<Tuned<BearingRingTuning>>(),
                ) {
                    obs = obs.with_smear(smear, f.pos, t, crt.green_gain);
                }
            }
            match obs.to_frame(cfg.scope_png.then_some(crt)) {
                Ok(frame) => Some(frame),
                Err(err) => {
                    warn!("agent: scope PNG failed ({err}); sending the planes only");
                    obs.to_frame(None).ok()
                }
            }
        })
        .flatten();

    let screenshot = cfg
        .screenshot
        .then(|| world.get_resource::<LatestScreenshot>()?.0.as_ref())
        .flatten()
        .and_then(|shot| match shot.to_frame() {
            Ok(frame) => Some(frame),
            Err(err) => {
                warn!("agent: screenshot PNG failed: {err}");
                None
            }
        });

    let sub = the_sub(world);
    let hud = sub
        .and_then(|_| world.get_resource::<HudState>())
        .map(hud_frame);
    let fathometer = world
        .get_resource::<Fathometer>()
        .map(|f| fathometer_frame(f.state(), cfg.fathometer_trace));
    let impact = sub
        .and_then(|_| world.get_resource::<ImpactObservation>())
        .map(|i| ImpactReadout {
            last: i.last.as_ref().map(impact_felt),
            count: i.count,
        });
    let sonar = sub
        .and_then(|_| world.get_resource::<SonarObservation>())
        .map(|s| SonarReadout {
            last_refused: s.last_refused.map(|r| PingRefusal {
                tick: r.tick,
                kind: r.kind,
            }),
            refused_count: s.refused_count,
        });

    let passive = sub.and_then(|v| {
        let sweep = world.get_resource::<AmbientSweep>()?;
        let tuning = world.get_resource::<Tuned<PassiveTuning>>()?;
        let crt = world.get_resource::<Tuned<CrtTuning>>()?;
        let pos = Vec2::new(v.state.pos.x, v.state.pos.y);
        let seen = PassiveObservation::new(sweep, pos, tick, tuning, crt.green_gain);
        Some(passive_readout(&seen, cfg.passive_dots))
    });

    let heard = sub
        .and_then(|_| world.get_resource::<HearingState>())
        .map(hearing_readout);
    let dive_end = world
        .get_resource::<crate::vessel::DiveEnded>()
        .map(crate::vessel::DiveEnded::observation);
    let debrief = matches!(state, AppState::Extraction | AppState::Debrief)
        .then(|| world.get_resource::<crate::flow::DiveReport>().map(|r| r.0))
        .flatten();

    // A menu over the game (P6-04) is the screen while it is open.
    let ui = screen_model(world);
    // Behind the settings the pause screen's map is not in view.
    let map_on_show = matches!(ui.id.as_str(), "briefing" | "paused");
    Observation {
        tick,
        time_s: tick as f64 / FIXED_TICK_HZ,
        channel,
        screen: ui.id.clone(),
        ui: Some(ui),
        debrief,
        campaign: crate::perception::screen::campaign_status(world),
        briefing_map: map_on_show
            .then(|| world.get_resource::<crate::perception::BriefingMap>())
            .flatten()
            .map(crate::perception::BriefingMap::frame),
        guidance: world
            .get_resource::<crate::perception::Guidance>()
            .and_then(crate::perception::Guidance::frame),
        events,
        macro_result: None,
        scope,
        screenshot,
        hud,
        fathometer,
        impact,
        sonar,
        passive,
        heard,
        dive_end,
    }
}

/// The passive ambient sweep on the wire (`dots`: include the dots).
pub fn passive_readout(seen: &PassiveObservation, dots: bool) -> PassiveReadout {
    PassiveReadout {
        bearing_deg: seen.bearing_deg,
        range_m: seen.range_q as f32 * RANGE_QUANTUM_M,
        dots: if dots {
            seen.dots
                .iter()
                .map(|d| PassiveDot {
                    east_m: d.east_q as f32 * DOT_QUANTUM_M,
                    north_m: d.north_q as f32 * DOT_QUANTUM_M,
                    intensity: d.intensity,
                })
                .collect()
        } else {
            Vec::new()
        },
    }
}

/// A band as the protocol names it.
pub fn sound_band(b: Band) -> SoundBand {
    match b {
        Band::Low => SoundBand::Low,
        Band::Mid => SoundBand::Mid,
        Band::High => SoundBand::High,
    }
}

/// An elevation as the protocol names it.
pub fn cue_elevation(e: Elevation) -> CueElevation {
    match e {
        Elevation::Above => CueElevation::Above,
        Elevation::Level => CueElevation::Level,
        Elevation::Below => CueElevation::Below,
    }
}

/// One heard cue on the wire.
pub fn heard_cue(c: &HeardCue) -> pinger_agent_protocol::HeardCue {
    pinger_agent_protocol::HeardCue {
        id: c.id,
        signature_id: c.signature_id.into(),
        band: sound_band(c.band),
        level_db: c.level_db,
        snr_db: c.snr_db,
        bearing_deg: c.bearing_deg,
        elevation: cue_elevation(c.elevation),
        muffle_db: c.muffle_db,
        across_layer: c.across_layer,
        onset_tick: c.onset_tick,
        duration_ticks: c.duration_ticks,
        is_self: c.is_self,
    }
}

/// The hydrophone on the wire.
pub fn hearing_readout(h: &HearingState) -> HearingReadout {
    HearingReadout {
        active: h.active().map(heard_cue).collect(),
        recent: h.recent().map(heard_cue).collect(),
    }
}
