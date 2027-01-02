//! The text an LLM reads every step (P6-09): a compact, stable rendering of
//! one fair [`Observation`], the cockpit as a human sees it.
//!
//! It takes `&Observation`, the fair part of a message, so it cannot render
//! oracle data even by mistake (ADR 0008 R4). It translates the screen and
//! interprets nothing: gauges as the cockpit shows them, the fathometer
//! strip, what the hydrophone hears, the menus, and the scope reduced to
//! the nearest lit pixel per compass sector (or, on request, a character
//! grid). Same input, same text: no wall clock, no hash-map order.
//!
//! ```text
//! [s1] tick 3720 (62.0 s) | screen dive
//! DEPTH 3040.4 m (rated 3150 m) | HEADING 045 | SPEED 0.9 m/s | THROTTLE 50% | TRIM neutral, pumps idle
//! ...
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use pinger_agent_protocol::{
    AirLamp, ArmLamp, ArmOutcome, BriefingMapFrame, CargoFrame, CueElevation, DiveEndCause,
    EchoSurface, FathometerAhead, FathometerFrame, GameEvent, GameEventKind, GuidanceFrame,
    GuidanceGoal, HeardCue, HearingReadout, HudFrame, HullSide, ImpactSeverity, MacroResult,
    MacroStop, MapPoint, Observation, PassiveReadout, ScopeFrame, SettingRange, SettingValue,
    Severity, SwitchLamp, UiScreen, WarningKind,
};

use super::params::TICKS_PER_S;

/// A green scope byte at least this bright is a strong return (open water
/// glows at about 5–45, rock returns at about 60–130; `pinger_bots::map`).
pub const GREEN_BRIGHT: u8 = 60;
/// A green byte at least this bright is lit at all.
pub const GREEN_LIT: u8 = 5;
/// An amber (ghost) byte at least this bright is drawn.
pub const AMBER_LIT: u8 = 40;
/// Cells across the scope grid.
pub const GRID_CELLS: u32 = 32;
/// Events listed per observation (the newest).
pub const MAX_EVENTS: usize = 12;
/// Ended cues listed per observation (the newest).
pub const MAX_ENDED_CUES: usize = 6;
/// Metres per stretch of the printed look-ahead profile.
pub const AHEAD_STRETCH_M: f32 = 10.0;

/// How to render one observation.
#[derive(Debug, Clone, Default)]
pub struct RenderOpts<'a> {
    /// The session id, for the first line.
    pub session: &'a str,
    /// List only events after this tick (the session's previous
    /// observation); `None`: every event the observation carries.
    pub events_after: Option<u64>,
    /// Add the scope as a character grid.
    pub grid: bool,
}

/// The text of `obs`. See the [module docs](self).
pub fn render(obs: &Observation, opts: &RenderOpts) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "[{}] tick {} ({}) | screen {}",
        opts.session,
        obs.tick,
        secs(obs.tick),
        obs.screen
    );
    if let Some(m) = &obs.macro_result {
        line(&mut out, &macro_line(m, obs.heard.as_ref()));
    }
    if let Some(ui) = &obs.ui
        && (obs.screen != "dive" || !ui.items.is_empty() || !ui.body.is_empty())
    {
        screen_block(&mut out, ui);
    }
    if let Some(m) = &obs.briefing_map {
        map_block(&mut out, m);
    }
    if let Some(d) = &obs.debrief {
        let cause = d
            .cause
            .map(|c| format!(" ({})", dive_over_text(c)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "DEBRIEF {}{cause} | {} s | hull {}% | recorders {}/{} | contract {}",
            name(&d.outcome),
            d.duration_s,
            d.hull_pct.round(),
            d.recorders_recovered,
            d.recorders_total,
            if d.success {
                "fulfilled"
            } else {
                "not fulfilled"
            }
        );
    }
    if let Some(end) = &obs.dive_end {
        let _ = writeln!(
            out,
            "DIVE OVER at {}: {}",
            secs(end.tick),
            dive_over_text(end.cause)
        );
    }
    if let Some(hud) = &obs.hud {
        hud_block(&mut out, obs, hud);
    }
    if let Some(g) = &obs.guidance {
        line(&mut out, &guidance_line(obs.tick, g));
    }
    if let Some(f) = &obs.fathometer {
        line(&mut out, &fathometer_line(f));
    }
    if let Some(h) = &obs.heard {
        let layer = obs.fathometer.as_ref().map(|f| f.water_layer);
        heard_block(&mut out, obs.tick, h, layer);
    }
    // The scope while it shows something: in a dive, or lit (the sandbox).
    if let Some(scope) = obs
        .scope
        .as_ref()
        .filter(|s| obs.hud.is_some() || s.green.iter().chain(&s.amber).any(|&b| b > 0))
    {
        line(&mut out, &scope_line(scope));
        if opts.grid {
            out.push_str(&scope_grid(scope));
        }
    }
    if let Some(p) = &obs.passive {
        line(&mut out, &passive_line(p));
    }
    events_block(&mut out, obs, opts.events_after);
    out
}

fn line(out: &mut String, s: &str) {
    out.push_str(s);
    out.push('\n');
}

/// `62.0 s`.
fn secs(tick: u64) -> String {
    format!("{:.1} s", tick as f64 / TICKS_PER_S as f64)
}

/// A unit enum's wire name (`co2_blackout`).
fn name<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => "?".into(),
    }
}

fn macro_line(m: &MacroResult, heard: Option<&HearingReadout>) -> String {
    let ran = format!("ran {} ticks ({})", m.ticks, secs(m.ticks));
    let trigger = m.trigger.as_ref().map(|e| event_text(e, heard));
    match (m.stop, trigger) {
        (MacroStop::Elapsed, _) => format!("RESULT {ran}, full time"),
        (MacroStop::UntilMet, Some(t)) => format!("RESULT {ran}, until met: {t}"),
        (MacroStop::UntilMet, None) => format!("RESULT {ran}, until met"),
        (MacroStop::Salient, Some(t)) => format!("RESULT {ran}, stopped early: {t}"),
        (MacroStop::Salient, None) => format!("RESULT {ran}, stopped early"),
        (MacroStop::Exited, _) => format!("RESULT {ran}, the game exited"),
    }
}

/// `brg 045, about 220 m`, as Moss calls a place from the last fix; within
/// his rounding there is no direction to give.
fn called_place(bearing_deg: u16, distance_m: u32) -> String {
    if distance_m == 0 {
        "right at that fix".into()
    } else {
        format!("brg {bearing_deg:03}, about {distance_m} m")
    }
}

/// `about 15 m deeper than that fix`: the height against the last fix.
fn called_height(down_m: i32) -> String {
    match down_m {
        0 => "level with that fix".into(),
        d if d > 0 => format!("about {d} m deeper than that fix"),
        d => format!("about {} m shallower than that fix", d.unsigned_abs()),
    }
}

/// Moss's guidance (Q255, Q259, Q301): the leg, and the buoy's mark on the
/// leg that ends there (Q358), as one line. Everything in it is from the sub's **last
/// fix**, never from where the sub is now, and the line says so. While the
/// link is down the cockpit draws no marks, so none are given.
fn guidance_line(tick: u64, g: &GuidanceFrame) -> String {
    if !g.link {
        return "GUIDANCE no link to Moss: no fix, no marks".into();
    }
    let goal = match g.goal {
        GuidanceGoal::Waypoint => "the next point on the way",
        GuidanceGoal::Recorder => "a recorder",
        GuidanceGoal::Buoy => "the buoy",
        GuidanceGoal::Air => "the drone with your air",
    };
    let mut s = format!(
        "GUIDANCE from your last fix, {} ago: waypoint {}, {goal}, {}, ",
        secs(tick.saturating_sub(g.fix_tick)),
        g.leg,
        called_place(g.bearing_deg, g.distance_m)
    );
    match g.down_m {
        Some(d) => s.push_str(&called_height(d)),
        None => {
            let _ = write!(s, "depth {} m", g.depth_m);
        }
    }
    if let Some(b) = &g.buoy_mark {
        let _ = write!(
            s,
            " | buoy {}, {}",
            called_place(b.bearing_deg, b.distance_m),
            called_height(b.down_m)
        );
    }
    if g.turn_back {
        s.push_str(" | Moss has turned you back to the buoy");
    }
    s
}

/// `120 E, 40 S`: metres over the ground from the start.
fn from_start(p: &MapPoint) -> String {
    let side = |v: i32, plus: char, minus: char| {
        format!("{} {}", v.unsigned_abs(), if v < 0 { minus } else { plus })
    };
    format!(
        "{}, {}",
        side(p.east_m, 'E', 'W'),
        side(p.north_m, 'N', 'S')
    )
}

/// The briefing's map (Q324) in words: every place as metres east and north
/// of the start.
fn map_block(out: &mut String, m: &BriefingMapFrame) {
    let _ = writeln!(
        out,
        "MAP (metres from the start; main passages only, side passages are not charted; \
         in the dive it is on the pause screen)"
    );
    let layers: Vec<String> = m.layers_m.iter().map(|z| format!("{z} m")).collect();
    let _ = writeln!(
        out,
        "  start: in room {}, depth {} m, heading {:03} | thermal layers: {}",
        m.start_room,
        m.start_depth_m,
        m.start_heading_deg,
        if layers.is_empty() {
            "none".into()
        } else {
            layers.join(", ")
        }
    );
    for r in &m.rooms {
        let recorders = match r.recorders {
            0 => String::new(),
            1 => " | A RECORDER".into(),
            n => format!(" | {n} RECORDERS"),
        };
        let _ = writeln!(
            out,
            "  room {}: {}, depth {}-{} m, about {} m across{recorders}",
            r.id,
            from_start(&r.at),
            r.top_m,
            r.bottom_m,
            2 * r.radius_m
        );
    }
    for p in &m.passages {
        let way: Vec<String> = p
            .path
            .iter()
            .map(|q| format!("({} at {} m)", from_start(q), q.depth_m))
            .collect();
        let _ = writeln!(
            out,
            "  passage {}-{}: about {} m wide, {}",
            p.from,
            p.to,
            2 * p.radius_m,
            way.join(" ")
        );
    }
    if let Some(b) = &m.buoy {
        let _ = writeln!(out, "  buoy: {}, depth {} m", from_start(b), b.depth_m);
    }
}

fn screen_block(out: &mut String, ui: &UiScreen) {
    let _ = writeln!(out, "SCREEN \"{}\"", ui.title);
    for b in &ui.body {
        if b.is_empty() {
            line(out, "  |");
        } else {
            let _ = writeln!(out, "  | {b}");
        }
    }
    if !ui.items.is_empty() {
        let items: Vec<String> = ui
            .items
            .iter()
            .map(|i| format!("{} \"{}\"", i.id, i.label))
            .collect();
        let _ = writeln!(out, "  items: {}", items.join(", "));
    }
    if ui.back {
        line(out, "  back: yes");
    }
    // Settings show where a player sees them: the settings and controls
    // menus (every screen carries them, for `set_setting` anywhere).
    let menu = matches!(ui.id.as_str(), "settings" | "controls");
    for s in ui.settings.iter().filter(|_| menu) {
        let value = match &s.value {
            SettingValue::Bool(b) => b.to_string(),
            SettingValue::Number(n) => format!("{n}"),
            SettingValue::Text(t) => format!("\"{t}\""),
        };
        let range = match &s.range {
            SettingRange::Toggle => "on/off".to_string(),
            SettingRange::Number { min, max, step } if *step > 0.0 => {
                format!("{min}..{max} step {step}")
            }
            SettingRange::Number { min, max, .. } => format!("{min}..{max}"),
            SettingRange::Choice { options } => options.join("|"),
            SettingRange::Key => "keys".to_string(),
        };
        let _ = writeln!(
            out,
            "  setting {} \"{}\" = {value} ({range})",
            s.key, s.label
        );
    }
}

fn lamp(l: SwitchLamp) -> &'static str {
    match l {
        SwitchLamp::On => "on",
        SwitchLamp::Off => "off",
        SwitchLamp::NoPower => "on, no power",
    }
}

fn hud_block(out: &mut String, obs: &Observation, hud: &HudFrame) {
    let _ = writeln!(
        out,
        "DEPTH {:.1} m (rated {} m) | HEADING {:03} | SPEED {:.1} m/s | THROTTLE {}% | TRIM {}, pumps {}",
        hud.depth_m,
        hud.depth_rating_m.round(),
        hud.heading_deg,
        hud.speed_mps,
        hud.throttle_pct,
        name(&hud.trim),
        name(&hud.pumps)
    );
    let _ = writeln!(
        out,
        "POWER battery {}%, {} W | O2 {}% | CO2 {:.1}% | HULL {}%",
        hud.battery_pct.round(),
        hud.power_w,
        hud.o2_pct.round(),
        hud.co2_pct,
        hud.hull_pct.round()
    );
    let _ = writeln!(
        out,
        "SYSTEMS scrubber {}, thrusters {} | silent running {}{}",
        lamp(hud.systems.scrubber),
        lamp(hud.systems.thrusters),
        if hud.silent_running { "on" } else { "off" },
        if hud.cavitating { " | CAVITATING" } else { "" }
    );
    let mut sonar = match &hud.sonar {
        Some(g) => {
            let ready: Vec<&str> = [(g.ready.tick, "tick"), (g.ready.sweep, "sweep")]
                .into_iter()
                .filter_map(|(r, n)| r.then_some(n))
                .collect();
            format!(
                "SONAR charge {}/{}, ready: {}",
                g.lit,
                g.segments,
                if ready.is_empty() {
                    "none".to_string()
                } else {
                    ready.join(" ")
                }
            )
        }
        None => "SONAR".to_string(),
    };
    if let Some(d) = hud.decoys {
        let _ = write!(sonar, " | decoys {d}");
    }
    if let Some(s) = &obs.sonar
        && s.refused_count > 0
    {
        let _ = write!(sonar, " | refused pings {}", s.refused_count);
        if let Some(last) = &s.last_refused {
            let _ = write!(
                sonar,
                " (last: {} at {})",
                name(&last.kind),
                secs(last.tick)
            );
        }
    }
    line(out, &sonar);
    if let Some(c) = &hud.cargo {
        let mut s = format!("RECORD {}/{}", c.recorders_aboard, c.recorders_total);
        if let Some(p) = cargo_prompt(c) {
            let _ = write!(s, " | {p}");
        }
        line(out, &s);
    }
    let mut alarms: Vec<String> = hud
        .warnings
        .iter()
        .filter(|w| {
            !matches!(
                w.kind,
                WarningKind::SonarFault | WarningKind::ThrusterFault | WarningKind::ScrubberFault
            )
        })
        .map(|w| alarm_text(w.kind, w.severity))
        .collect();
    if !hud.faults.is_empty() {
        let faults: Vec<String> = hud
            .faults
            .iter()
            .map(|f| format!("! {} FAULT {}s", alarm_kind(f.kind), f.seconds))
            .collect();
        alarms.extend(faults);
    }
    if let Some(i) = &hud.impact {
        alarms.push(format!(
            "{} {}",
            match i.severity {
                ImpactSeverity::Damaging => "IMPACT",
                ImpactSeverity::Scrape => "SCRAPE",
            },
            side_text(i.side)
        ));
    }
    let _ = writeln!(
        out,
        "WARNINGS {}",
        if alarms.is_empty() {
            "none".to_string()
        } else {
            alarms.join(", ")
        }
    );
    if let Some(imp) = &obs.impact
        && imp.count > 0
    {
        let mut s = format!("IMPACTS this dive {}", imp.count);
        if let Some(last) = &imp.last {
            let _ = write!(
                s,
                ", last {} {} {:.1} m/s at {}",
                side_text(last.side),
                name(&last.severity),
                last.speed_mps,
                secs(last.tick)
            );
        }
        line(out, &s);
    }
}

/// The cockpit's dive-over alarm (`pinger::hud::layout`).
fn dive_over_text(cause: DiveEndCause) -> &'static str {
    match cause {
        DiveEndCause::HullBreached => "HULL",
        DiveEndCause::Listener => "CONTACT",
        DiveEndCause::O2Exhausted => "O2",
        DiveEndCause::Co2Blackout => "CO2",
        DiveEndCause::BatteryDead => "POWER",
    }
}

/// The cockpit's arm and buoy prompt (P6-02), as `pinger::hud::layout`
/// words it: the most urgent first.
fn cargo_prompt(c: &CargoFrame) -> Option<String> {
    Some(match c.arm {
        ArmLamp::Working => format!("ARM WORKING {}%", c.arm_pct),
        ArmLamp::Recovered => "RECORDER SECURED".into(),
        ArmLamp::Cancelled => "ARM CANCELLED".into(),
        ArmLamp::NothingInReach => "NOTHING IN REACH".into(),
        ArmLamp::AirAboard => "AIR ABOARD".into(),
        ArmLamp::Idle => match (c.docking_pct, c.air) {
            (Some(p), _) => format!("DOCKING {p}%"),
            _ if c.air_in_reach => "AIR IN REACH".into(),
            _ if c.in_reach => "RECORDER IN REACH".into(),
            _ if c.at_buoy && !c.dock_ready => "BUOY: ARM TO DOCK".into(),
            _ if c.at_buoy => "AT BUOY: HOLD STILL".into(),
            (None, AirLamp::Waiting) => "AIR WAITING".into(),
            (None, AirLamp::Coming) => format!("AIR COMING {} S", c.air_eta_s.unwrap_or(0)),
            _ if c.air_flow_s.is_some() => {
                format!("AIR FILLING {} S", c.air_flow_s.unwrap_or(0))
            }
            _ if c.air_callable => "CALL FOR AIR".into(),
            _ => return None,
        },
    })
}

/// A lit alarm as the cockpit words it (`pinger::hud::layout`).
fn alarm_text(kind: WarningKind, severity: Severity) -> String {
    let what = match kind {
        WarningKind::Battery => "BATTERY",
        WarningKind::Oxygen => "OXYGEN",
        WarningKind::Co2 => "CO2",
        WarningKind::Hull => "HULL",
        WarningKind::OverDepth => return "! OVER DEPTH".into(),
        WarningKind::SonarFault => "SONAR",
        WarningKind::ThrusterFault => "THRUSTERS",
        WarningKind::ScrubberFault => "SCRUBBER",
    };
    let level = match (kind, severity) {
        (WarningKind::Co2, Severity::Warning) => "HIGH",
        (WarningKind::Battery, Severity::Failure) => "FLAT",
        (WarningKind::Oxygen, Severity::Failure) => "OUT",
        (WarningKind::Hull, Severity::Failure) => "BREACHED",
        (_, Severity::Warning) => "LOW",
        (_, Severity::Critical) => "CRITICAL",
        (_, Severity::Failure) => "FAILED",
    };
    format!("! {what} {level}")
}

/// The short alarm kind for faults, e.g. `SONAR`.
fn alarm_kind(kind: WarningKind) -> &'static str {
    match kind {
        WarningKind::SonarFault => "SONAR",
        WarningKind::ThrusterFault => "THRUSTERS",
        WarningKind::ScrubberFault => "SCRUBBER",
        _ => "?",
    }
}

fn side_text(side: HullSide) -> &'static str {
    match side {
        HullSide::Bow => "BOW",
        HullSide::Stern => "STERN",
        HullSide::Starboard => "STBD",
        HullSide::Port => "PORT",
        HullSide::Keel => "KEEL",
        HullSide::Top => "TOP",
    }
}

fn fathometer_line(f: &FathometerFrame) -> String {
    let mut s = String::from("FATHOMETER ");
    match f.trace.last() {
        Some(last) => {
            let above = last
                .ceiling_m
                .map_or("none in range".to_string(), |d| format!("{d:.1} m"));
            let below = last
                .floor_m
                .map_or("none in range".to_string(), |d| format!("{d:.1} m"));
            let _ = write!(s, "rock above {above}, below {below}");
            if last.floor_soft {
                s.push_str(" (a soft, blurred floor: silt)");
            }
        }
        None => s.push_str("no soundings"),
    }
    let v = f.v_z_mps;
    if v.abs() < 0.05 {
        s.push_str(" | vertical steady");
    } else {
        let _ = write!(
            s,
            " | {} {:.2} m/s",
            if v > 0.0 { "sinking" } else { "rising" },
            v.abs()
        );
    }
    let _ = write!(
        s,
        " | strip {:.0}-{:.0} m, crush {:.0} m",
        f.range_top_m, f.range_bottom_m, f.crush_depth_m
    );
    if !f.thermoclines_m.is_empty() {
        let t: Vec<String> = f
            .thermoclines_m
            .iter()
            .map(|d| format!("{d:.0} m"))
            .collect();
        let _ = write!(
            s,
            ", amber band at {} (the strip changes tint there)",
            t.join(", ")
        );
    }
    let _ = write!(
        s,
        ", tint at the caret: {}",
        if f.water_layer.is_multiple_of(2) {
            "warm"
        } else {
            "cold, hatched"
        }
    );
    for (edge, layer) in [("top", f.layer_above_m), ("bottom", f.layer_below_m)] {
        if let Some(d) = layer {
            let _ = write!(
                s,
                ", amber marker on the {edge} edge: LAYER {:.0} m",
                (d - f.depth_m).abs()
            );
        }
    }
    let mut echoes = Vec::new();
    for surface in [EchoSurface::Ceiling, EchoSurface::Floor] {
        if let Some(b) = f.blips.iter().rev().find(|b| b.surface == surface) {
            echoes.push(format!(
                "{} {:.1} m ({:.1} s ago)",
                name(&surface),
                b.depth_m,
                (f.now_s - b.heard_t_s).max(0.0)
            ));
        }
    }
    if !echoes.is_empty() {
        let _ = write!(s, " | echoes: {}", echoes.join(", "));
    }
    let clear =
        |m: Option<f32>| m.map_or("-".to_string(), |m| format!("{:.0} m", m.max(0.0).floor()));
    if f.clearance_up_m.is_some() || f.clearance_down_m.is_some() {
        let _ = write!(
            s,
            " | water round the hull: {} above, {} below",
            clear(f.clearance_up_m),
            clear(f.clearance_down_m)
        );
    }
    if let Some(a) = &f.ahead {
        s.push_str(" | ");
        s.push_str(&ahead_text(a, f.now_s));
    }
    if f.ceiling_warning {
        s.push_str(" | CEILING WARNING");
    }
    if f.floor_warning {
        s.push_str(" | FLOOR WARNING");
    }
    s
}

/// The look-ahead in words (Q257): the bearing its ping looked along, how
/// far the way is known from the sub now and what ends it, the lowest ceiling
/// and highest floor still ahead with their ranges, and the profile itself:
/// the two lines the depth strip draws, in stretches of [`AHEAD_STRETCH_M`].
fn ahead_text(a: &FathometerAhead, now_s: f64) -> String {
    let bearing = (a.bearing_deg.round() as i32).rem_euclid(360);
    let mut s = format!(
        "ahead on {bearing:03} (pinged {:.1} s ago): ",
        (now_s - a.ping_t_s).max(0.0)
    );
    let from_here = |range_m: f32| (range_m - a.advanced_m).max(0.0).floor();
    let seen = a.samples.last().map_or(0.0, |x| x.range_m);
    let step = a.samples.first().map_or(0.0, |x| x.range_m);
    match a.blocked_m {
        Some(wall) => {
            let _ = write!(s, "rock closes the way {:.0} m ahead", from_here(wall));
        }
        // The returns from farther out are still on their way.
        None if seen + step < a.reach_m => {
            let _ = write!(s, "seen to {:.0} m so far", from_here(seen));
        }
        None => {
            let _ = write!(s, "open to {:.0} m", from_here(seen));
        }
    }
    let still_ahead = || a.samples.iter().filter(|x| x.range_m >= a.advanced_m);
    let lowest_ceiling = still_ahead()
        .filter_map(|x| x.ceiling_m.map(|c| (c, x.range_m)))
        .max_by(|p, q| p.0.total_cmp(&q.0));
    let highest_floor = still_ahead()
        .filter_map(|x| x.floor_m.map(|c| (c, x.range_m)))
        .min_by(|p, q| p.0.total_cmp(&q.0));
    if let Some((c, r)) = lowest_ceiling {
        let _ = write!(s, ", lowest ceiling {c:.0} m at {:.0} m", from_here(r));
    }
    if let Some((fl, r)) = highest_floor {
        let _ = write!(s, ", highest floor {fl:.0} m at {:.0} m", from_here(r));
    }
    let soft = || still_ahead().filter(|x| x.floor_soft).map(|x| x.range_m);
    if let (Some(from), Some(to)) = (soft().next(), soft().next_back()) {
        let _ = write!(
            s,
            ", soft floor (silt) between {:.0} and {:.0} m",
            from_here(from),
            from_here(to)
        );
    }
    // The narrowest of each stretch, so thinning never hides rock.
    let mut stretches: BTreeMap<u32, (Option<f32>, Option<f32>)> = BTreeMap::new();
    for x in still_ahead() {
        let at = ((x.range_m - a.advanced_m) / AHEAD_STRETCH_M) as u32;
        let (ceiling, floor) = stretches.entry(at).or_default();
        *ceiling = [*ceiling, x.ceiling_m]
            .into_iter()
            .flatten()
            .reduce(f32::max);
        *floor = [*floor, x.floor_m].into_iter().flatten().reduce(f32::min);
    }
    if !stretches.is_empty() {
        s.push_str(", profile (m ahead: ceiling/floor)");
        let wall = a.blocked_m.map(|w| from_here(w) as u32);
        let depth = |d: Option<f32>| d.map_or("open".into(), |d| format!("{d:.0}"));
        for (i, (at, (ceiling, floor))) in stretches.into_iter().enumerate() {
            let from = at * AHEAD_STRETCH_M as u32;
            // The profile ends at the wall, not at the stretch's round end:
            // the last ceiling and floor say nothing of what is beyond.
            let to = wall
                .unwrap_or(u32::MAX)
                .min(from + AHEAD_STRETCH_M as u32)
                .max(from);
            let _ = write!(
                s,
                "{} {from}-{to}: {}/{}",
                if i == 0 { "" } else { "," },
                depth(ceiling),
                depth(floor)
            );
        }
        if let Some(w) = wall {
            let _ = write!(s, ", from {w} solid rock at the depth you pinged from");
        }
    }
    s
}

fn elevation(e: CueElevation) -> &'static str {
    match e {
        CueElevation::Above => "above",
        CueElevation::Level => "level",
        CueElevation::Below => "below",
    }
}

/// How a sound is named in the text (open question Q195): the sub's own
/// sounds by the system that makes them (the pilot knows their own
/// machinery), every other sound by how it sounds, from the signature sheet
/// (`docs/design/signatures.md`), never by what makes it. Unknown
/// signatures by their band.
pub fn sound_name(c: &HeardCue) -> String {
    if c.is_self {
        return c.signature_id.clone();
    }
    known_sound(&c.signature_id).map_or_else(
        || format!("unfamiliar {} sound", name(&c.band)),
        str::to_owned,
    )
}

/// How the signature sheet describes a sound of the water.
fn known_sound(signature_id: &str) -> Option<&'static str> {
    Some(match signature_id {
        "listener.presence" => "low breathing throb",
        "listener.warning" => "slow hollow knocks",
        "listener.kill" => "heavy wet crunch, then scattering clicks",
        "chatterer.click" => "busy chittering patter",
        "latcher.scrape" => "wet scraping over a double knock",
        "clatter.click" => "sharp metallic clicks",
        "recorder.beacon" => "regular high click",
        "buoy.beacon" => "slow, loud high ping",
        "drone.motor" => "slow, heavy motor",
        "siltback.rush" => "low rush of pouring sediment",
        "impact" => "thud",
        "hull_creak" => "groan",
        "ping.tick" | "ping.sweep" => "ping",
        _ => return None,
    })
}

/// [`sound_name`] for a `heard` event (never a self cue). The event carries
/// no band, so an unknown sound takes the band of its cue in `heard` while
/// that is listed, and is named without one after.
fn event_sound_name(signature_id: &str, cue_id: u64, heard: Option<&HearingReadout>) -> String {
    let cue = heard.and_then(|h| {
        h.active
            .iter()
            .chain(&h.recent)
            .find(|c| c.id == cue_id && c.signature_id == signature_id)
    });
    if let Some(c) = cue {
        return sound_name(c);
    }
    known_sound(signature_id)
        .unwrap_or("unfamiliar sound")
        .to_owned()
}

/// `layer`: the sub's water layer (the fathometer's), if known.
fn cue_text(c: &HeardCue, layer: Option<u8>) -> String {
    let mut s = format!("{} #{}:", sound_name(c), c.id);
    if let Some(b) = c.bearing_deg {
        let _ = write!(s, " brg {b:03}");
    }
    let _ = write!(
        s,
        " {}, {} dB (snr {:+}), {}",
        elevation(c.elevation),
        c.level_db,
        c.snr_db,
        name(&c.band)
    );
    if c.muffle_db > 0 {
        let _ = write!(s, ", muffled {} dB", c.muffle_db);
    }
    if c.across_layer {
        // The scope draws it dashed, in the strip's tint of the layers next
        // to the sub's own.
        s.push_str(match layer {
            Some(l) if l.is_multiple_of(2) => ", dashed on the scope in the strip's cold tint",
            Some(_) => ", dashed on the scope in the strip's warm tint",
            None => ", dashed on the scope",
        });
    }
    s
}

fn heard_block(out: &mut String, now: u64, h: &HearingReadout, layer: Option<u8>) {
    line(out, "HEARD");
    let others: Vec<&HeardCue> = h.active.iter().filter(|c| !c.is_self).collect();
    if others.is_empty() {
        line(out, "  nothing but your own sounds");
    }
    for c in others {
        let _ = writeln!(
            out,
            "  {}, for {}",
            cue_text(c, layer),
            secs(u64::from(c.duration_ticks))
        );
    }
    let own: Vec<String> = h
        .active
        .iter()
        .filter(|c| c.is_self)
        .map(|c| format!("{} {} dB", c.signature_id, c.level_db))
        .collect();
    if !own.is_empty() {
        let _ = writeln!(out, "  own: {}", own.join(", "));
    }
    let ended: Vec<&HeardCue> = h.recent.iter().filter(|c| !c.is_self).collect();
    let skip = ended.len().saturating_sub(MAX_ENDED_CUES);
    for c in ended.into_iter().skip(skip) {
        let end = c.onset_tick + u64::from(c.duration_ticks);
        let _ = writeln!(
            out,
            "  ended: {}, {} ago",
            cue_text(c, layer),
            secs(now.saturating_sub(end))
        );
    }
}

/// Compass sectors of the scope summary, clockwise from north.
const SECTORS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];

/// The sector a compass bearing falls in.
fn sector(bearing_deg: f32) -> usize {
    ((bearing_deg.rem_euclid(360.0) + 22.5) / 45.0) as usize % 8
}

/// Nearest distance per sector, as `N 12 NE - ...`.
fn per_sector(nearest: &[Option<f32>; 8]) -> String {
    SECTORS
        .iter()
        .zip(nearest)
        .map(|(n, d)| match d {
            Some(d) => format!("{n} {d:.0}"),
            None => format!("{n} -"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Pixels of a scope plane at or above `min`, as (compass bearing, metres
/// from the sub).
fn scope_points(frame: &ScopeFrame, plane: &[u8], min: u8) -> Vec<(f32, f32)> {
    let n = frame.size as usize;
    let half = frame.size as f32 / 2.0;
    let mut out = Vec::new();
    for (i, &b) in plane.iter().enumerate().take(n * n) {
        if b < min {
            continue;
        }
        let dx = (i % n) as f32 + 0.5 - half;
        let dy = (i / n) as f32 + 0.5 - half;
        let bearing = frame.up_deg + dx.atan2(-dy).to_degrees();
        out.push((bearing, (dx * dx + dy * dy).sqrt() * frame.metres_per_px));
    }
    out
}

fn nearest(points: &[(f32, f32)]) -> [Option<f32>; 8] {
    let mut best = [None::<f32>; 8];
    for &(b, d) in points {
        let s = &mut best[sector(b)];
        if s.is_none_or(|v| d < v) {
            *s = Some(d);
        }
    }
    best
}

/// The scope in one line: the nearest bright green and amber pixel per
/// compass sector, and the nearest pixel of a creature's outline (the
/// contact colour, Q303) while one glows.
pub fn scope_line(frame: &ScopeFrame) -> String {
    let orient = if frame.up_deg == 0.0 {
        "north up".to_string()
    } else {
        format!("{:03.0} up", frame.up_deg)
    };
    let rim = frame.size as f32 / 2.0 * frame.metres_per_px;
    let mut s = format!("SCOPE {orient}, rim {rim:.0} m");
    if !frame.is_consistent() {
        s.push_str(" | unreadable frame");
        return s;
    }
    let bright = scope_points(frame, &frame.green, GREEN_BRIGHT);
    let amber = scope_points(frame, &frame.amber, AMBER_LIT);
    let contact = if frame.contact.is_empty() {
        Vec::new()
    } else {
        scope_points(frame, &frame.contact, GREEN_LIT)
    };
    let lit = frame.green.iter().any(|&b| b >= GREEN_LIT);
    if bright.is_empty() && amber.is_empty() && contact.is_empty() {
        s.push_str(if lit {
            " | dim green glow only"
        } else {
            " | dark"
        });
        return s;
    }
    s.push_str(" | nearest, m: ");
    if bright.is_empty() {
        s.push_str("bright green none");
    } else {
        let _ = write!(s, "bright green {}", per_sector(&nearest(&bright)));
    }
    if !amber.is_empty() {
        let _ = write!(s, " | amber {}", per_sector(&nearest(&amber)));
    }
    if !contact.is_empty() {
        let _ = write!(
            s,
            " | CONTACT (the outline of something alive, in yellow) {}",
            per_sector(&nearest(&contact))
        );
    }
    s
}

/// Bearings of [`ping_line`], degrees apart.
const WALL_STEP_DEG: usize = 10;
/// Nearer than this, metres, the sub's own glow can outshine a wall behind it:
/// green there counts only where there is none further out.
const SUB_GLOW_M: f32 = 6.0;
/// Nearer than this, metres, is the sub's own mark.
const SUB_MARK_M: f32 = 3.0;
/// Dimmest green that reads as a drawn wall while a ping's glow is fresh.
const WALL_LIT: u8 = 12;
/// A wall is a line: outwards from the sub the picture brightens by at least
/// this much where one is drawn. The sub's own glow only fades.
const WALL_RISE: u8 = 8;

/// The outline a ping drew, as a line: along every tenth degree of the
/// compass, how far off the brightest green is (the wall, where the ping
/// reached one), `-` where it drew nothing. Only what is on the picture.
/// `None` when that is nothing at all.
pub fn ping_line(frame: &ScopeFrame) -> Option<String> {
    if !frame.is_consistent() || frame.metres_per_px <= 0.0 {
        return None;
    }
    let half = frame.size as f32 / 2.0;
    let at = |bearing_deg: f32, px: f32| {
        let (sin, cos) = (bearing_deg - frame.up_deg).to_radians().sin_cos();
        let (x, y) = (half + px * sin, half - px * cos);
        (x >= 0.0 && y >= 0.0)
            .then(|| frame.green_at(x as u32, y as u32))
            .flatten()
            .unwrap_or(0)
    };
    let brightest = |bearing_deg: usize, from_m: f32, to_px: f32| {
        let mut best: Option<(u8, f32)> = None;
        let mut darkest = u8::MAX;
        let mut px = from_m / frame.metres_per_px;
        while px < to_px {
            let lit = at(bearing_deg as f32, px);
            darkest = darkest.min(lit);
            if lit >= WALL_LIT.max(darkest.saturating_add(WALL_RISE))
                && best.is_none_or(|(b, _)| lit > b)
            {
                best = Some((lit, px));
            }
            px += 0.5;
        }
        best.map(|(_, px)| px * frame.metres_per_px)
    };
    let wall = |b: usize| {
        brightest(b, SUB_GLOW_M, half)
            .or_else(|| brightest(b, SUB_MARK_M, SUB_GLOW_M / frame.metres_per_px))
    };
    let walls: Vec<Option<f32>> = (0..360).step_by(WALL_STEP_DEG).map(wall).collect();
    walls.iter().any(Option::is_some).then(|| {
        let mut s = String::from("THE PING DREW walls, bearing:m");
        for (i, w) in walls.iter().enumerate() {
            let _ = match w {
                Some(m) => write!(s, " {:03}:{m:.0}", i * WALL_STEP_DEG),
                None => write!(s, " {:03}:-", i * WALL_STEP_DEG),
            };
        }
        s
    })
}

/// The scope as a character grid ([`GRID_CELLS`] across, each cell the
/// brightest of its pixels): `#` bright green, `.` dim green, `a` amber,
/// `C` a creature's outline (only while one glows), `@` the sub, blank dark.
pub fn scope_grid(frame: &ScopeFrame) -> String {
    if !frame.is_consistent() || frame.size == 0 {
        return String::new();
    }
    let n = frame.size;
    let cells = GRID_CELLS.min(n);
    let block = n.div_ceil(cells);
    let mut out = format!(
        "SCOPE GRID {cells}x{cells}, {:.1} m per cell, {}; # bright green, . dim green, a amber, {}@ you\n",
        block as f32 * frame.metres_per_px,
        if frame.up_deg == 0.0 {
            "north up".to_string()
        } else {
            format!("{:03.0} up", frame.up_deg)
        },
        if frame.contact.is_empty() {
            ""
        } else {
            "C the outline of something alive, "
        }
    );
    let centre = cells / 2;
    for cy in 0..cells {
        out.push('|');
        for cx in 0..cells {
            let (mut g, mut a, mut c) = (0u8, 0u8, 0u8);
            for y in cy * block..((cy + 1) * block).min(n) {
                for x in cx * block..((cx + 1) * block).min(n) {
                    g = g.max(frame.green_at(x, y).unwrap_or(0));
                    a = a.max(frame.amber_at(x, y).unwrap_or(0));
                    c = c.max(frame.contact_at(x, y).unwrap_or(0));
                }
            }
            out.push(if cx == centre && cy == centre {
                '@'
            } else if c >= GREEN_LIT {
                'C'
            } else if g >= GREEN_BRIGHT {
                '#'
            } else if a >= AMBER_LIT {
                'a'
            } else if g >= GREEN_LIT {
                '.'
            } else {
                ' '
            });
        }
        out.push_str("|\n");
    }
    out
}

fn passive_line(p: &PassiveReadout) -> String {
    let mut s = format!(
        "PASSIVE beam {:03}, reach {:.0} m",
        p.bearing_deg, p.range_m
    );
    if p.dots.is_empty() {
        s.push_str(" | no dots");
    } else {
        let points: Vec<(f32, f32)> = p
            .dots
            .iter()
            .map(|d| {
                (
                    d.east_m.atan2(d.north_m).to_degrees(),
                    d.east_m.hypot(d.north_m),
                )
            })
            .collect();
        let _ = write!(
            s,
            " | faint dots {}, nearest m: {}",
            p.dots.len(),
            per_sector(&nearest(&points))
        );
    }
    s
}

/// One event, without its time.
pub fn event_text(e: &GameEvent, heard: Option<&HearingReadout>) -> String {
    match &e.kind {
        GameEventKind::ScreenChanged { screen } => format!("screen -> {screen}"),
        GameEventKind::Warning { text, severity, .. } => {
            format!("warning {text} ({})", name(severity))
        }
        GameEventKind::Impact {
            speed_mps,
            severity,
            side,
        } => format!(
            "impact {} {}, {speed_mps:.1} m/s",
            side_text(*side),
            name(severity)
        ),
        GameEventKind::Heard {
            cue_id,
            signature_id,
            bearing_deg,
            elevation: el,
        } => {
            let brg = bearing_deg
                .map(|b| format!(" brg {b:03}"))
                .unwrap_or_default();
            format!(
                "heard {} #{cue_id}{brg} {}",
                event_sound_name(signature_id, *cue_id, heard),
                elevation(*el)
            )
        }
        GameEventKind::ThermoclineCrossed { direction, depth_m } => format!(
            "passed the amber band at {depth_m:.0} m going {}: static on the scope, the hydrophone dulled",
            name(direction)
        ),
        GameEventKind::MossSaid { text, .. } => format!("Moss on comms: \"{text}\""),
        GameEventKind::Arm { outcome } => match outcome {
            ArmOutcome::Recovered => "RECORDER SECURED: it is aboard".into(),
            ArmOutcome::Cancelled => "ARM CANCELLED: the recorder is not aboard".into(),
            ArmOutcome::NothingInReach => "NOTHING IN REACH: the arm found no recorder".into(),
            ArmOutcome::AirAboard => "AIR ABOARD: the bottle is used".into(),
        },
        GameEventKind::DiveEnded { cause } => format!("DIVE OVER: {}", dive_over_text(*cause)),
    }
}

fn events_block(out: &mut String, obs: &Observation, after: Option<u64>) {
    let new: Vec<&GameEvent> = obs
        .events
        .iter()
        .filter(|e| after.is_none_or(|t| e.tick > t))
        .collect();
    if new.is_empty() {
        return;
    }
    let skip = new.len().saturating_sub(MAX_EVENTS);
    if skip > 0 {
        let _ = writeln!(out, "EVENTS ({skip} earlier not shown)");
    } else {
        line(out, "EVENTS");
    }
    for e in new.into_iter().skip(skip) {
        let _ = writeln!(
            out,
            "  [{}] {}",
            secs(e.tick),
            event_text(e, obs.heard.as_ref())
        );
    }
}

/// The observation's image as a PNG and a caption: the GPU screenshot (the
/// whole CRT screen) if there is one, else the scope raster scaled up
/// `scale` times (nearest neighbour, so pixels stay sharp). `None` if the
/// observation has neither.
pub fn image_png(obs: &Observation, scale: u32) -> Option<(Vec<u8>, String)> {
    if let Some(shot) = &obs.screenshot {
        return Some((
            shot.png.clone(),
            format!(
                "screen {}x{} at tick {}",
                shot.width, shot.height, shot.tick
            ),
        ));
    }
    let scope = obs.scope.as_ref()?;
    let png = scope.png.as_ref()?;
    let caption = format!(
        "scope at tick {}, {} m across, {}",
        obs.tick,
        (scope.size as f32 * scope.metres_per_px).round(),
        if scope.up_deg == 0.0 {
            "north up".to_string()
        } else {
            format!("{:03.0} up", scope.up_deg)
        }
    );
    Some((
        upscale_png(png, scale).unwrap_or_else(|| png.clone()),
        caption,
    ))
}

/// `png` scaled up `scale` times, nearest neighbour; `None` if it does not
/// decode (the original is used then).
fn upscale_png(png: &[u8], scale: u32) -> Option<Vec<u8>> {
    if scale <= 1 {
        return None;
    }
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?;
    let big = img.resize(
        img.width() * scale,
        img.height() * scale,
        image::imageops::FilterType::Nearest,
    );
    let mut out = std::io::Cursor::new(Vec::new());
    big.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests;
