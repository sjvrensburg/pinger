//! Where the HUD panels sit and what each row says: pure functions of the
//! screen layout, the tunables and the [`HudState`], so they are tested
//! without rendering.
//!
//! # Placement
//! Five fixed-size panels of [`PANEL_COLS`] monospace columns, in the scope
//! tube's corners and side margins ([`CrtLayout::scope_rect`]):
//!
//! ```text
//! +-------------------------------------------+------+
//! | NAV                                  LIFE |      |
//! | ALERTS          ( PPI scope )             | FATH |
//! |                                           | OMET |
//! | TRIM/CARGO                        SYSTEMS |  ER  |
//! +-------------------------------------------+------+
//! ```
//!
//! On a 16:9 screen every panel lies outside the round PPI; on narrower
//! screens the PPI reaches the edges and the panels may overlap its rim, but
//! never the centre region ([`CENTRE_KEEPOUT`] of the PPI radius) and never
//! the fathometer strip (tested).

use std::fmt::Write;

use bevy::math::{Rect, Vec2};
use pinger_agent_protocol::DiveEndCause;
use pinger_vessel::Severity;

use super::tuning::HudTuning;
use crate::crt::CrtLayout;
use crate::perception::hud::{
    HudState, HudTrim, PumpActivity, SonarGauge, SwitchLamp, WarningKind,
};
use crate::perception::{ImpactSeverity, ImpactSide};
use crate::recorders::{AirLamp, ArmLamp, HudCargo};
use crate::settings::KeyBindings;
use crate::touch::{self, Button, Form, TouchControls};

/// Advance width of one glyph of the HUD font (VT323: 400 of 1000 units per
/// em), as a fraction of the font size.
pub const GLYPH_ADVANCE_EM: f32 = 0.4;
/// Columns of every panel (labels are [`LABEL_COLS`] wide).
pub const PANEL_COLS: usize = 20;
/// Label column width, characters.
pub const LABEL_COLS: usize = 7;
/// The panels never cover the disc of this fraction of the PPI radius
/// around the scope centre, at any aspect ratio.
pub const CENTRE_KEEPOUT: f32 = 0.5;

/// One HUD panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HudPanel {
    /// Top left: depth, rating, heading, speed, throttle, propeller lamp.
    Nav,
    /// Left, under [`HudPanel::Nav`]: lit alarms and the impact lamp.
    Alerts,
    /// Bottom left: trim lever and pumps, then the recorders aboard and the
    /// arm / buoy prompt (P6-02).
    Trim,
    /// Top right of the tube: battery, load, O2, CO2, hull.
    Life,
    /// Bottom right of the tube: system switches, the sonar gauge (P2-17)
    /// and the clatter charges left (P3-07).
    Systems,
}

impl HudPanel {
    /// Every panel.
    pub const ALL: [HudPanel; 5] = [
        HudPanel::Nav,
        HudPanel::Alerts,
        HudPanel::Trim,
        HudPanel::Life,
        HudPanel::Systems,
    ];

    /// Rows of the panel (fixed, so the layout does not jump).
    pub fn rows(self) -> usize {
        match self {
            HudPanel::Nav => 6,
            // Dive over, eight warning kinds (five resources + three faults) and the impact lamp.
            HudPanel::Alerts => 10,
            HudPanel::Trim => 4,
            HudPanel::Life => 5,
            HudPanel::Systems => 4,
        }
    }
}

/// How a row's value is lit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Phosphor green.
    Normal,
    /// Dim green: secondary, idle or off.
    Dim,
    /// Amber: a warning.
    Warning,
    /// Red: critical or failed.
    Danger,
}

impl Tone {
    /// The tone of an alarm level.
    pub fn of(severity: Option<Severity>) -> Self {
        match severity {
            None => Tone::Normal,
            Some(Severity::Warning) => Tone::Warning,
            Some(Severity::Critical | Severity::Failure) => Tone::Danger,
        }
    }
}

/// One row: a dim label and a value lit by its tone. An empty row is dark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudLine {
    /// Label, padded to [`LABEL_COLS`] (may be empty).
    pub label: String,
    /// Value.
    pub value: String,
    /// How the value is lit.
    pub tone: Tone,
}

impl HudLine {
    fn new(label: &str, value: impl Into<String>, tone: Tone) -> Self {
        Self {
            label: if label.is_empty() {
                String::new()
            } else {
                format!("{label:<LABEL_COLS$}")
            },
            value: value.into(),
            tone,
        }
    }

    /// A dark row.
    pub fn blank() -> Self {
        Self {
            label: String::new(),
            value: String::new(),
            tone: Tone::Dim,
        }
    }

    /// Characters on the row.
    pub fn width(&self) -> usize {
        self.label.chars().count() + self.value.chars().count()
    }
}

/// The rows of `panel` for `hud`: exactly [`HudPanel::rows`] of them.
pub fn panel_lines(panel: HudPanel, hud: &HudState) -> Vec<HudLine> {
    let tone = |kind| Tone::of(hud.warning(kind));
    let mut lines = match panel {
        HudPanel::Nav => {
            let prop = if hud.cavitating {
                HudLine::new("PROP", "CAVITATING", Tone::Warning)
            } else if hud.silent_running {
                HudLine::new("PROP", "SILENT", Tone::Normal)
            } else {
                HudLine::blank()
            };
            vec![
                HudLine::new(
                    "DEPTH",
                    format!("{:.1} m", hud.depth_m),
                    tone(WarningKind::OverDepth),
                ),
                HudLine::new("RATED", format!("{:.0} m", hud.depth_rating_m), Tone::Dim),
                HudLine::new("HDG", format!("{:03}°", hud.heading_deg), Tone::Normal),
                HudLine::new("SPD", format!("{:+.1} m/s", hud.speed_mps), Tone::Normal),
                HudLine::new("THROT", format!("{:+}%", hud.throttle_pct), Tone::Normal),
                prop,
            ]
        }
        HudPanel::Alerts => {
            // A dive that is over says so first (never pushed off the panel).
            let over = hud.dive_over.map(|cause| {
                let text = match cause {
                    DiveEndCause::HullBreached => "DIVE OVER: HULL",
                    DiveEndCause::Listener => "DIVE OVER: CONTACT",
                    DiveEndCause::O2Exhausted => "DIVE OVER: O2",
                    DiveEndCause::Co2Blackout => "DIVE OVER: CO2",
                    DiveEndCause::BatteryDead => "DIVE OVER: POWER",
                };
                HudLine::new("", text, Tone::Danger)
            });
            let mut lines: Vec<HudLine> = over
                .into_iter()
                .chain(hud.warnings.iter().map(|w| {
                    let mut value = alarm_text(w.kind, w.severity);
                    // Append seconds for fault warnings.
                    if let Some(f) = hud.faults.iter().find(|f| f.kind == w.kind) {
                        let _ = write!(value, " {}s", f.seconds);
                    }
                    HudLine::new("", value, Tone::of(Some(w.severity)))
                }))
                .collect();
            if let Some(hit) = hud.impact {
                let (what, tone) = match hit.severity {
                    ImpactSeverity::Damaging => ("IMPACT", Tone::Danger),
                    ImpactSeverity::Scrape => ("SCRAPE", Tone::Normal),
                };
                lines.push(HudLine::new(
                    "",
                    format!("{what} {}", side_text(hit.side)),
                    tone,
                ));
            }
            lines
        }
        HudPanel::Trim => {
            let trim = match hud.trim {
                HudTrim::Positive => "POSITIVE",
                HudTrim::Neutral => "NEUTRAL",
                HudTrim::Negative => "NEGATIVE",
            };
            let pumps = match hud.pumps {
                PumpActivity::Idle => HudLine::new("PUMPS", "IDLE", Tone::Dim),
                PumpActivity::Filling => HudLine::new("PUMPS", "FILLING", Tone::Normal),
                PumpActivity::Emptying => HudLine::new("PUMPS", "EMPTYING", Tone::Normal),
            };
            let mut lines = vec![HudLine::new("TRIM", trim, Tone::Normal), pumps];
            if let Some(c) = hud.cargo {
                lines.extend([cargo_line(c), prompt_line(c)]);
            }
            lines
        }
        HudPanel::Life => vec![
            HudLine::new(
                "BATT",
                format!("{:.0}%", hud.battery_pct),
                tone(WarningKind::Battery),
            ),
            HudLine::new("LOAD", format!("{} W", hud.power_w), Tone::Dim),
            HudLine::new(
                "O2",
                format!("{:.0}%", hud.o2_pct),
                tone(WarningKind::Oxygen),
            ),
            HudLine::new(
                "CO2",
                format!("{:.1}%", hud.co2_pct),
                tone(WarningKind::Co2),
            ),
            HudLine::new(
                "HULL",
                format!("{:.0}%", hud.hull_pct),
                tone(WarningKind::Hull),
            ),
        ],
        HudPanel::Systems => vec![
            switch_line("SCRUB", hud.systems.scrubber),
            switch_line("THRUST", hud.systems.thrusters),
            hud.sonar.map_or_else(HudLine::blank, sonar_line),
            hud.decoys.map_or_else(HudLine::blank, decoy_line),
        ],
    };
    lines.resize_with(panel.rows(), HudLine::blank);
    lines.truncate(panel.rows());
    lines
}

fn switch_line(label: &str, lamp: SwitchLamp) -> HudLine {
    match lamp {
        SwitchLamp::On => HudLine::new(label, "ON", Tone::Normal),
        SwitchLamp::Off => HudLine::new(label, "OFF", Tone::Dim),
        SwitchLamp::NoPower => HudLine::new(label, "NO POWER", Tone::Danger),
    }
}

/// The P2-17 capacitor gauge: `|||..  T S .` (lit segments, then a letter
/// per ready lamp, `.` when dark).
fn sonar_line(g: SonarGauge) -> HudLine {
    let lit = usize::from(g.lit.min(g.segments));
    let bar = format!(
        "{}{}",
        "|".repeat(lit),
        ".".repeat(usize::from(g.segments) - lit)
    );
    let lamp = |on: bool, c: char| if on { c } else { '.' };
    let lamps = format!("{} {}", lamp(g.ready.tick, 'T'), lamp(g.ready.sweep, 'S'));
    let tone = if g.ready.tick {
        Tone::Normal
    } else {
        Tone::Dim
    };
    HudLine::new("SONAR", format!("{bar} {lamps}"), tone)
}

/// The recorders aboard (P6-02): `RECORD 1/3`, dim with none.
fn cargo_line(c: HudCargo) -> HudLine {
    let tone = if c.recorders > 0 {
        Tone::Normal
    } else {
        Tone::Dim
    };
    HudLine::new(
        "RECORD",
        format!("{}/{}", c.recorders, c.recorders_total),
        tone,
    )
}

/// The arm / buoy / air prompt (P6-02), the most urgent first: the arm
/// working or its last result, docking, something in the arm's reach (the
/// bottle of air before a recorder, Q326), at the buoy ready to dock or
/// (under the rules before Q326) to hook its line (Q242, Q302), then the
/// bottle: waiting, on its way, feeding the cabin (Q355), or to be called.
fn prompt_line(c: HudCargo) -> HudLine {
    let (text, tone) = match c.arm {
        ArmLamp::Working => (format!("ARM WORKING {:>3}%", c.arm_pct), Tone::Normal),
        ArmLamp::Recovered => ("RECORDER SECURED".into(), Tone::Normal),
        ArmLamp::AirAboard => ("AIR ABOARD".into(), Tone::Normal),
        ArmLamp::Cancelled => ("ARM CANCELLED".into(), Tone::Warning),
        ArmLamp::NothingInReach => ("NOTHING IN REACH".into(), Tone::Dim),
        ArmLamp::Idle => match (c.docking_pct, c.air) {
            (Some(p), _) => (format!("DOCKING {p:>3}%"), Tone::Normal),
            _ if c.air_in_reach => ("AIR IN REACH".into(), Tone::Normal),
            _ if c.in_reach => ("RECORDER IN REACH".into(), Tone::Normal),
            _ if c.at_buoy && !c.dock_ready => ("BUOY: ARM TO DOCK".into(), Tone::Normal),
            _ if c.at_buoy => ("AT BUOY: HOLD STILL".into(), Tone::Normal),
            (None, AirLamp::Waiting) => ("AIR WAITING".into(), Tone::Normal),
            (None, AirLamp::Coming) => (
                format!("AIR COMING {:>3} S", c.air_eta_s.unwrap_or(0)),
                Tone::Normal,
            ),
            _ if c.air_flow_s.is_some() => (
                format!("AIR FILLING {:>3} S", c.air_flow_s.unwrap_or(0)),
                Tone::Normal,
            ),
            _ if c.air_callable => ("CALL FOR AIR".into(), Tone::Dim),
            _ => return HudLine::blank(),
        },
    };
    HudLine::new("", text, tone)
}

/// Whether the prompt asks for the arm (Q290): the bottle of air (Q326) or a
/// recorder in reach, or the buoy's line to hook with less than the contract
/// aboard (Q242, Q302; not since Q326).
pub fn prompt_wants_arm(c: HudCargo) -> bool {
    c.arm == ArmLamp::Idle
        && c.docking_pct.is_none()
        && (c.air_in_reach || c.in_reach || (c.at_buoy && !c.dock_ready))
}

/// Whether the prompt offers the call for the bottle of air (Q326).
pub fn prompt_offers_air(c: HudCargo) -> bool {
    c.air_callable
        && c.arm == ArmLamp::Idle
        && c.docking_pct.is_none()
        && c.air == AirLamp::Ready
        && !(c.air_in_reach || c.in_reach || c.at_buoy)
}

/// The arm / buoy prompt as the cockpit shows it to a human (Q290: on the
/// lead's second dive `RECORDER IN REACH` was lit for 75 s, unseen and
/// unanswered). `None` with nothing to say. The flag is
/// [`prompt_wants_arm`]: the cockpit then lights the prompt up, and with
/// `arm_ask` (`PRESS E`, the key the arm is bound to, or on glass `TAP ARM`,
/// Q332: [`ask`]) it says how: `RECORDER IN REACH - PRESS E`. The offer of
/// air says `air_ask` the same way, unlit (Q326). The words before the key are the fair
/// prompt's own ([`panel_lines`]); the key is the player's binding, which
/// an agent has no use for.
pub fn cargo_prompt(
    hud: &HudState,
    arm_ask: Option<&str>,
    air_ask: Option<&str>,
) -> Option<(HudLine, bool)> {
    // Nobody is left to answer it (Q351).
    let c = hud.cargo.filter(|_| hud.dive_over.is_none())?;
    let mut line = prompt_line(c);
    if line.value.is_empty() {
        return None;
    }
    let wants_arm = prompt_wants_arm(c);
    let ask = if wants_arm {
        arm_ask
    } else {
        air_ask.filter(|_| prompt_offers_air(c))
    };
    if let Some(ask) = ask.filter(|k| !k.is_empty()) {
        line.value = format!("{} - {ask}", line.value);
    }
    Some((line, wants_arm))
}

/// How the player does the action bound as `action`: its key (`PRESS E`), or
/// with the touch controls on show the `button` to tap.
pub fn ask(
    bindings: Option<&KeyBindings>,
    controls: Option<&TouchControls>,
    form: Option<Form>,
    (action, button): (&str, Button),
) -> Option<String> {
    match controls.filter(|c| c.on) {
        Some(c) => Some(touch::draw::ask(button, c, form)),
        None => Some(format!("PRESS {}", bindings?.label(action)?)),
    }
}

/// The clatter charge rack (P3-07): `DECOYS 3`, dim when empty.
fn decoy_line(left: u8) -> HudLine {
    let tone = if left > 0 { Tone::Normal } else { Tone::Dim };
    HudLine::new("DECOYS", left.to_string(), tone)
}

fn alarm_text(kind: WarningKind, severity: Severity) -> String {
    let what = match kind {
        WarningKind::Battery => "BATTERY",
        WarningKind::Oxygen => "OXYGEN",
        WarningKind::Co2 => "CO2",
        WarningKind::Hull => "HULL",
        WarningKind::OverDepth => return "! OVER DEPTH".into(),
        WarningKind::SonarFault => return "! SONAR FAULT".into(),
        WarningKind::ThrusterFault => return "! THRUSTER FAULT".into(),
        WarningKind::ScrubberFault => return "! SCRUBBER FAULT".into(),
    };
    let level = match severity {
        Severity::Warning => "LOW",
        Severity::Critical => "CRITICAL",
        Severity::Failure => "FAILED",
    };
    let level = match (kind, severity) {
        (WarningKind::Co2, Severity::Warning) => "HIGH",
        (WarningKind::Battery, Severity::Failure) => "FLAT",
        (WarningKind::Oxygen, Severity::Failure) => "OUT",
        (WarningKind::Hull, Severity::Failure) => "BREACHED",
        _ => level,
    };
    format!("! {what} {level}")
}

fn side_text(side: ImpactSide) -> &'static str {
    match side {
        ImpactSide::Bow => "BOW",
        ImpactSide::Stern => "STERN",
        ImpactSide::Starboard => "STBD",
        ImpactSide::Port => "PORT",
        ImpactSide::Keel => "KEEL",
        ImpactSide::Top => "TOP",
    }
}

/// The HUD's geometry for one screen, in the unit of the [`CrtLayout`]'s
/// viewport (logical pixels in game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudLayout {
    /// Font size.
    pub font_px: f32,
    /// Line pitch.
    pub line_px: f32,
    /// Each panel's rect (`y` down, origin top-left), in [`HudPanel::ALL`] order.
    pub panels: [(HudPanel, Rect); 5],
}

impl HudLayout {
    /// The layout for the screen `crt` describes. See the [module docs](self).
    pub fn new(tuning: &HudTuning, crt: &CrtLayout) -> Self {
        let h = crt.viewport.y;
        let font_px = (tuning.font_height * h).max(tuning.min_font_px);
        let line_px = font_px * tuning.line_spacing;
        let pad = tuning.margin * h;
        // One column of slack for glyph-size rounding.
        let width = (PANEL_COLS + 1) as f32 * GLYPH_ADVANCE_EM * font_px;
        let height = |p: HudPanel| p.rows() as f32 * line_px;
        let scope = crt.scope_rect();
        let left = scope.min.x + pad;
        let right = scope.max.x - pad - width;
        let top = scope.min.y + pad;
        let bottom = |p: HudPanel| scope.max.y - pad - height(p);
        let at = |x: f32, y: f32, p: HudPanel| {
            (
                p,
                Rect::from_corners(Vec2::new(x, y), Vec2::new(x + width, y + height(p))),
            )
        };
        let alerts_top = top + height(HudPanel::Nav) + line_px;
        Self {
            font_px,
            line_px,
            panels: [
                at(left, top, HudPanel::Nav),
                at(left, alerts_top, HudPanel::Alerts),
                at(left, bottom(HudPanel::Trim), HudPanel::Trim),
                at(right, top, HudPanel::Life),
                at(right, bottom(HudPanel::Systems), HudPanel::Systems),
            ],
        }
    }

    /// The rect of `panel`.
    pub fn rect(&self, panel: HudPanel) -> Rect {
        self.panels
            .iter()
            .find(|(p, _)| *p == panel)
            .map(|(_, r)| *r)
            .expect("every panel is laid out")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crt::CrtTuning;
    use crate::perception::hud::{HudImpact, HudSystems, HudWarning, SonarReady};
    use pinger_core::CellCoord;

    fn crt(w: f32, h: f32) -> CrtLayout {
        CrtLayout::new(
            &CrtTuning::default(),
            Vec2::new(w, h),
            CellCoord::new(0, 0),
            Vec2::splat(256.0),
            0.0,
        )
    }

    /// Whether `rect` reaches into the disc at `c` of radius `r`.
    fn hits_disc(rect: Rect, c: Vec2, r: f32) -> bool {
        let nearest = c.clamp(rect.min, rect.max);
        nearest.distance(c) < r
    }

    fn overlaps(a: Rect, b: Rect) -> bool {
        !a.intersect(b).is_empty()
    }

    #[test]
    fn panels_keep_off_the_scope_centre_and_the_fathometer_strip() {
        let sixteen_nine = [
            (1280.0, 720.0),
            (1600.0, 900.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
        ];
        let others = [
            (1280.0, 800.0),
            (1200.0, 900.0),
            (1280.0, 1024.0),
            (2560.0, 1080.0),
            (800.0, 600.0),
        ];
        for (w, h) in sixteen_nine.into_iter().chain(others) {
            let c = crt(w, h);
            let hud = HudLayout::new(&HudTuning::default(), &c);
            let screen = Rect::new(0.0, 0.0, w, h);
            let strip = c.fathometer_rect();
            let centre = c.ppi_centre_px();
            let keepout = CENTRE_KEEPOUT * c.ppi_radius_px();
            for (i, (p, r)) in hud.panels.iter().enumerate() {
                assert!(r.width() > 0.0 && r.height() > 0.0);
                assert_eq!(screen.union(*r), screen, "{w}x{h} {p:?} {r:?} off screen");
                assert!(
                    !overlaps(*r, strip),
                    "{w}x{h} {p:?} {r:?} in the fathometer strip"
                );
                assert!(
                    !hits_disc(*r, centre, keepout),
                    "{w}x{h} {p:?} {r:?} covers the scope centre"
                );
                for (q, s) in &hud.panels[i + 1..] {
                    assert!(!overlaps(*r, *s), "{w}x{h} {p:?} overlaps {q:?}");
                }
            }
            // On 16:9 screens the readouts stay clear of the whole PPI.
            if (w / h - 16.0 / 9.0).abs() < 1e-3 {
                for (p, r) in &hud.panels {
                    assert!(
                        !hits_disc(*r, centre, c.ppi_radius_px()),
                        "{w}x{h} {p:?} {r:?} covers the PPI"
                    );
                }
            }
        }
    }

    #[test]
    fn layout_scales_with_the_screen_height() {
        let t = HudTuning::default();
        let a = HudLayout::new(&t, &crt(1600.0, 900.0));
        let b = HudLayout::new(&t, &crt(3200.0, 1800.0));
        assert!((a.font_px - 21.6).abs() < 1e-3);
        assert!((b.font_px - 2.0 * a.font_px).abs() < 1e-3);
        assert!((b.rect(HudPanel::Life).min - 2.0 * a.rect(HudPanel::Life).min).length() < 1e-2);
        // Tiny windows keep a legible floor.
        let tiny = HudLayout::new(&t, &crt(320.0, 180.0));
        assert_eq!(tiny.font_px, t.min_font_px);
    }

    fn busy_state() -> HudState {
        let warnings = [
            WarningKind::Battery,
            WarningKind::Oxygen,
            WarningKind::Co2,
            WarningKind::Hull,
            WarningKind::OverDepth,
        ]
        .into_iter()
        .map(|kind| HudWarning {
            kind,
            severity: Severity::Critical,
        })
        .collect();
        HudState {
            depth_m: 3199.9,
            depth_rating_m: 3150.0,
            heading_deg: 7,
            speed_mps: -1.2,
            throttle_pct: -100,
            cavitating: true,
            silent_running: true,
            trim: HudTrim::Negative,
            pumps: PumpActivity::Emptying,
            battery_pct: 100.0,
            power_w: 3480,
            o2_pct: 100.0,
            co2_pct: 12.5,
            hull_pct: 100.0,
            systems: HudSystems {
                scrubber: SwitchLamp::NoPower,
                thrusters: SwitchLamp::NoPower,
            },
            warnings,
            impact: Some(HudImpact {
                side: ImpactSide::Starboard,
                severity: ImpactSeverity::Damaging,
            }),
            sonar: Some(SonarGauge {
                segments: 5,
                lit: 2,
                ready: SonarReady {
                    tick: true,
                    sweep: true,
                },
            }),
            dive_over: Some(DiveEndCause::HullBreached),
            decoys: Some(3),
            scope_range_m: Some(220),
            cargo: Some(HudCargo {
                recorders: 2,
                recorders_total: 3,
                in_reach: true,
                arm: ArmLamp::Working,
                arm_pct: 100,
                at_buoy: true,
                dock_ready: true,
                docking_pct: Some(100),
                air: AirLamp::Coming,
                air_callable: true,
                air_in_reach: true,
                air_eta_s: Some(600),
                air_flow_s: Some(600),
            }),
            view: Default::default(),
            faults: Vec::new(),
        }
    }

    #[test]
    fn every_row_fits_its_panel() {
        for hud in [HudState::default(), busy_state()] {
            for p in HudPanel::ALL {
                let lines = panel_lines(p, &hud);
                assert_eq!(lines.len(), p.rows(), "{p:?}");
                for l in &lines {
                    assert!(l.width() <= PANEL_COLS, "{p:?}: {l:?} too wide");
                }
            }
        }
    }

    #[test]
    fn rows_show_the_values_and_their_alarm_tones() {
        let mut hud = busy_state();
        let nav = panel_lines(HudPanel::Nav, &hud);
        assert_eq!(nav[0].value, "3199.9 m");
        assert_eq!(nav[0].tone, Tone::Danger, "over depth is red");
        assert_eq!(nav[2].value, "007°");
        assert_eq!(nav[3].value, "-1.2 m/s");
        assert_eq!(nav[4].value, "-100%");
        assert_eq!(nav[5].value, "CAVITATING");
        let alerts = panel_lines(HudPanel::Alerts, &hud);
        assert_eq!(alerts[0].value, "DIVE OVER: HULL");
        assert_eq!(alerts[3].value, "! CO2 CRITICAL");
        assert_eq!(alerts[5].value, "! OVER DEPTH");
        assert_eq!(alerts[6].value, "IMPACT STBD");
        assert!(
            alerts
                .iter()
                .filter(|l| !l.value.is_empty())
                .all(|l| l.tone == Tone::Danger)
        );
        let sys = panel_lines(HudPanel::Systems, &hud);
        assert_eq!(sys[0].value, "NO POWER");
        assert_eq!(sys[2].value, "||... T S");
        assert_eq!(
            (sys[3].label.trim(), sys[3].value.as_str()),
            ("DECOYS", "3")
        );
        assert_eq!(sys[3].tone, Tone::Normal);

        // A CO2 warning is amber, on both the gauge and the alarm panel.
        hud.warnings = vec![HudWarning {
            kind: WarningKind::Co2,
            severity: Severity::Warning,
        }];
        hud.impact = None;
        hud.sonar = None;
        hud.dive_over = None;
        hud.decoys = Some(0);
        let life = panel_lines(HudPanel::Life, &hud);
        assert_eq!(life[3].value, "12.5%");
        assert_eq!(life[3].tone, Tone::Warning);
        assert_eq!(life[0].tone, Tone::Normal);
        let alerts = panel_lines(HudPanel::Alerts, &hud);
        assert_eq!(alerts[0].value, "! CO2 HIGH");
        assert_eq!(alerts[0].tone, Tone::Warning);
        assert!(alerts[1..].iter().all(|l| l.value.is_empty()));
        // No capacitor yet: its row stays dark. An empty rack is dim.
        let sys = panel_lines(HudPanel::Systems, &hud);
        assert_eq!(sys[2], HudLine::blank());
        assert_eq!((sys[3].value.as_str(), sys[3].tone), ("0", Tone::Dim));
        hud.decoys = None;
        assert_eq!(panel_lines(HudPanel::Systems, &hud)[3], HudLine::blank());
    }

    #[test]
    fn the_cargo_rows_prompt_the_pilot() {
        let mut hud = busy_state();
        let rows = |hud: &HudState| {
            let t = panel_lines(HudPanel::Trim, hud);
            (t[2].clone(), t[3].clone())
        };
        let (cargo, prompt) = rows(&hud);
        assert_eq!(
            (cargo.label.trim(), cargo.value.as_str()),
            ("RECORD", "2/3")
        );
        assert_eq!(prompt.value, "ARM WORKING 100%");
        let mut c = hud.cargo.expect("cargo");
        let prompt_of = |hud: &mut HudState, c: HudCargo| {
            hud.cargo = Some(c);
            let (_, p) = rows(hud);
            (p.value, p.tone)
        };
        c.arm = ArmLamp::Idle;
        assert_eq!(
            prompt_of(&mut hud, c),
            ("DOCKING 100%".into(), Tone::Normal)
        );
        c.docking_pct = None;
        assert_eq!(
            prompt_of(&mut hud, c),
            ("AIR IN REACH".into(), Tone::Normal)
        );
        (c.air, c.air_callable) = (AirLamp::None, false);
        (c.air_in_reach, c.air_eta_s, c.air_flow_s) = (false, None, None);
        assert_eq!(
            prompt_of(&mut hud, c),
            ("RECORDER IN REACH".into(), Tone::Normal)
        );
        c.in_reach = false;
        assert_eq!(prompt_of(&mut hud, c).0, "AT BUOY: HOLD STILL");
        c.dock_ready = false;
        assert_eq!(prompt_of(&mut hud, c).0, "BUOY: ARM TO DOCK");
        // Q302: with nothing aboard the arm hooks the line all the same.
        c.recorders = 0;
        assert_eq!(prompt_of(&mut hud, c).0, "BUOY: ARM TO DOCK");
        assert!(prompt_wants_arm(c));
        c.at_buoy = false;
        assert_eq!(prompt_of(&mut hud, c).0, "");
        c.arm = ArmLamp::Cancelled;
        assert_eq!(
            prompt_of(&mut hud, c),
            ("ARM CANCELLED".into(), Tone::Warning)
        );
        c.arm = ArmLamp::Recovered;
        assert_eq!(prompt_of(&mut hud, c).0, "RECORDER SECURED");
        c.arm = ArmLamp::NothingInReach;
        assert_eq!(prompt_of(&mut hud, c).0, "NOTHING IN REACH");
        // Outside a dive the rows are dark.
        hud.cargo = None;
        let (cargo, prompt) = rows(&hud);
        assert_eq!((cargo, prompt), (HudLine::blank(), HudLine::blank()));
    }

    /// Q290: the prompts that ask for the arm name its key and are flagged
    /// to be lit; the others stay as they are.
    #[test]
    fn the_prompts_that_want_the_arm_name_its_key() {
        let mut hud = busy_state();
        // Q351: a dead pilot is asked for nothing.
        assert!(hud.dive_over.is_some());
        assert_eq!(cargo_prompt(&hud, Some("PRESS E"), None), None);
        hud.dive_over = None;
        let mut c = HudCargo {
            arm: ArmLamp::Idle,
            docking_pct: None,
            air: AirLamp::None,
            air_callable: false,
            air_in_reach: false,
            air_eta_s: None,
            air_flow_s: None,
            ..hud.cargo.expect("cargo")
        };
        let mut prompt = |c: HudCargo, key: Option<&str>| {
            hud.cargo = Some(c);
            cargo_prompt(&hud, key, key.map(|_| "PRESS O")).map(|(line, lit)| (line.value, lit))
        };
        assert!(c.in_reach && prompt_wants_arm(c));
        assert_eq!(
            prompt(c, Some("PRESS E")),
            Some(("RECORDER IN REACH - PRESS E".into(), true))
        );
        // No key known (no bindings): lit all the same, the fair words.
        assert_eq!(prompt(c, None), Some(("RECORDER IN REACH".into(), true)));
        assert_eq!(
            prompt(c, Some("")),
            Some(("RECORDER IN REACH".into(), true))
        );
        // The buoy's line wants the arm too; holding still does not.
        c.in_reach = false;
        assert_eq!(
            prompt(c, Some("PRESS E")),
            Some(("AT BUOY: HOLD STILL".into(), false))
        );
        c.dock_ready = false;
        assert_eq!(
            prompt(c, Some("PRESS E")),
            Some(("BUOY: ARM TO DOCK - PRESS E".into(), true))
        );
        // Q326: the bottle of air. In reach it wants the arm, before a
        // recorder; the rest only tells.
        c.at_buoy = false;
        c.air = AirLamp::Ready;
        assert_eq!(prompt(c, Some("PRESS E")), None);
        c.air_callable = true;
        let call = Some(("CALL FOR AIR - PRESS O".into(), false));
        assert_eq!(prompt(c, Some("PRESS E")), call);
        assert_eq!(prompt(c, None), Some(("CALL FOR AIR".into(), false)));
        c.air_callable = false;
        c.air = AirLamp::Coming;
        c.air_eta_s = Some(90);
        let coming = Some(("AIR COMING  90 S".into(), false));
        assert_eq!(prompt(c, Some("PRESS E")), coming);
        c.air = AirLamp::Waiting;
        c.air_eta_s = None;
        let waiting = Some(("AIR WAITING".into(), false));
        assert_eq!(prompt(c, Some("PRESS E")), waiting);
        c.air_in_reach = true;
        c.in_reach = true;
        let take = Some(("AIR IN REACH - PRESS E".into(), true));
        assert_eq!(prompt(c, Some("PRESS E")), take);
        c.air_in_reach = false;
        // Q355: aboard, it feeds the cabin for a while.
        c.in_reach = false;
        c.air = AirLamp::Spent;
        c.air_flow_s = Some(42);
        let filling = Some(("AIR FILLING  42 S".into(), false));
        assert_eq!(prompt(c, Some("PRESS E")), filling);
        c.air_flow_s = None;
        assert_eq!(prompt(c, Some("PRESS E")), None);
        // The arm already working, or nothing to say.
        c.in_reach = true;
        c.arm = ArmLamp::Working;
        c.arm_pct = 40;
        assert_eq!(
            prompt(c, Some("PRESS E")),
            Some(("ARM WORKING  40%".into(), false))
        );
        c = HudCargo::default();
        assert_eq!(prompt(c, Some("PRESS E")), None);
    }
}
