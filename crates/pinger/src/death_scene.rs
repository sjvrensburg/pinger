//! The death scenes (Q351): the cockpit dies around the pilot.
//!
//! The flow's [`DeathSequence`] says that the pilot is dying, why, and how
//! far along it is. This module says what that looks and sounds like, as
//! data: a [`Script`] per kind of death (`assets/tuning/death_scene.ron`)
//! and the [`Moment`] of it that is on now.
//!
//! | Cause | Script | What happens |
//! |---|---|---|
//! | the hull | `hull` | a blow; the sea bursts in through the hull and fills the cabin with white water in seconds; the screens go out one by one under red light, the sonar last, alone in the dark water |
//! | the Listener | `listener` | the same, bitten three times, a new hole with every bite |
//! | O2, CO2 | `air` | nothing breaks: the pilot fights for breath under the red light, the eyes close |
//! | the battery | `power` | the screens and the lamp go out; the pilot breathes in the dark |
//!
//! Each ends in darkness and silence before the debrief, which comes up out
//! of the dark. Moss has one short line (`moss_lines.ron`, `HullLost` and
//! `AirLost`); with the battery gone there is no link to say it over.
//!
//! # Before it
//! The red light comes up while there is still time: as soon as the air (O2 or
//! CO2) is critical ([`AlarmLight`], the lamps of the HUD's own warnings), and
//! it goes again when the air does better.
//!
//! # Who plays it
//! * `console::wrap`: everything seen, in the last pass over the picture
//!   (`assets/shaders/console_wrap.wgsl`).
//! * `console`: Moss's picture when the carrier is lost ([`Moment::carrier`]).
//! * `audio::death`: the scene's own take, and the fading of the rest.
//! * [`debrief_from_black`]: the debrief's fade.
//!
//! Presentation only: nothing here is hashed and nothing reads it back. No
//! light flickers in any scene (photosensitivity, review B6): a screen goes
//! out once, and the red light only comes up and goes.

use bevy::prelude::*;
use pinger_agent_protocol::{DebriefReport, DiveEndCause, DiveOutcome};
use serde::{Deserialize, Serialize};

use crate::flow::{DeathSequence, DiveReport};
use crate::state::AppState;
use crate::tuning::Tuned;

/// The length the scripts are written for, seconds (`flow.ron`
/// `death_sequence_s`). A sequence of another length, as in a recording made
/// before Q351, plays the same scene faster or slower.
pub const SCENE_S: f32 = 10.0;
/// Instruments of the console, in `console::Instrument::ALL`'s order.
pub const INSTRUMENTS: usize = 5;
/// Places where the sea can break in.
pub const JETS: usize = 3;
/// How long a jet takes to cross the cabin, seconds.
const JET_S: f32 = 0.35;
/// Above every dive screen (90), below the loading card (100).
const FADE_Z: i32 = 95;

/// One kind of death. Times are seconds from the end of the dive; a pair is
/// where something begins and where it is complete.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Script {
    /// The scene's sound, `assets/audio/death/<take>.wav`.
    pub take: String,
    /// When each screen goes out (`None`: it stays on).
    pub comms_out_s: Option<f32>,
    /// The life support display.
    pub systems_out_s: Option<f32>,
    /// The bearing-time record.
    pub btr_out_s: Option<f32>,
    /// The sonar and its readouts.
    pub sonar_out_s: Option<f32>,
    /// The fathometer and its readouts.
    pub fathometer_out_s: Option<f32>,
    /// The strip of warning lamps across the top.
    pub strip_out_s: Option<f32>,
    /// How long a screen takes to go out: to a line, to a dot, to nothing.
    pub tube_s: f32,
    /// When Moss's picture loses its carrier (`None`: it does not).
    pub carrier_lost_s: Option<f32>,
    /// The cabin lamp going down ...
    pub lamp_s: Option<(f32, f32)>,
    /// ... to this share of its light.
    pub lamp_left: f32,
    /// The red light coming up ...
    pub red_s: (f32, f32),
    /// ... to this strength (0: there is none).
    pub red: f32,
    /// The water climbing from the bottom of the view to its top.
    pub water_s: Option<(f32, f32)>,
    /// When the sea breaks through the hull: to the right, to the left, from
    /// above (at most [`JETS`]).
    pub jets_s: Vec<f32>,
    /// The white water clearing, once it has filled the view.
    pub foam_s: (f32, f32),
    /// How far the torrent shakes the view, share of its height.
    pub rumble: f32,
    /// The blows that shake the view.
    pub blows_s: Vec<f32>,
    /// How far a blow moves the view, share of its height.
    pub shake: f32,
    /// How far the pilot sees double, share of the view's width ...
    pub daze: f32,
    /// ... and the eyes closing, the view double the more they have.
    pub close_s: Option<(f32, f32)>,
    /// The world outside going silent (the hydrophone).
    pub outside_s: (f32, f32),
    /// The sounds of the cabin going silent (the pilot's breath, the creaks;
    /// not the scene's take).
    pub cabin_s: (f32, f32),
    /// The last of the picture going.
    pub black_s: (f32, f32),
}

impl Default for Script {
    /// A plain fade to black.
    fn default() -> Self {
        Self {
            take: String::new(),
            comms_out_s: None,
            systems_out_s: None,
            btr_out_s: None,
            sonar_out_s: None,
            fathometer_out_s: None,
            strip_out_s: None,
            tube_s: 0.5,
            carrier_lost_s: None,
            lamp_s: None,
            lamp_left: 1.0,
            red_s: (0.0, 0.0),
            red: 0.0,
            water_s: None,
            jets_s: Vec::new(),
            foam_s: (0.0, 0.0),
            rumble: 0.0,
            blows_s: Vec::new(),
            shake: 0.0,
            daze: 0.0,
            close_s: None,
            outside_s: (0.0, 8.0),
            cabin_s: (0.0, 8.0),
            black_s: (6.0, 8.0),
        }
    }
}

/// The red light of air that is critical, before anybody dies of it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlarmLight {
    /// Its strength, 0-1.
    pub red: f32,
    /// The share of the cabin lamp's light that is left beside it.
    pub lamp_left: f32,
    /// Seconds it takes to come up, or to go.
    pub rise_s: f32,
}

impl Default for AlarmLight {
    fn default() -> Self {
        Self {
            red: 1.0,
            lamp_left: 0.25,
            rise_s: 1.2,
        }
    }
}

impl AlarmLight {
    /// The cockpit as it is, in this light, `up` (0-1) of the way.
    pub fn at(&self, up: f32) -> Moment {
        let up = span((0.0, 1.0), up);
        Moment {
            lamp: 1.0 - (1.0 - self.lamp_left) * up,
            red: self.red * up,
            ..Moment::ALIVE
        }
    }
}

/// The scripts, and the debrief's fade (`assets/tuning/death_scene.ron`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeathSceneTuning {
    /// Rock or depth broke the hull.
    pub hull: Script,
    /// The Listener did.
    pub listener: Script,
    /// O2 or CO2.
    pub air: Script,
    /// The battery.
    pub power: Script,
    /// The red light before a death by bad air.
    pub alarm: AlarmLight,
    /// Seconds the debrief takes to come up out of the dark after a death.
    pub debrief_fade_s: f32,
}

impl Default for DeathSceneTuning {
    fn default() -> Self {
        let alarm = AlarmLight::default();
        let hull = Script {
            take: "hull".into(),
            fathometer_out_s: Some(0.2),
            systems_out_s: Some(0.9),
            btr_out_s: Some(1.5),
            strip_out_s: Some(2.2),
            comms_out_s: Some(2.9),
            sonar_out_s: Some(6.9),
            tube_s: 0.5,
            carrier_lost_s: Some(2.0),
            lamp_s: Some((0.1, 0.9)),
            lamp_left: 0.1,
            red_s: (0.1, 0.8),
            red: 1.0,
            water_s: Some((0.3, 2.7)),
            jets_s: vec![0.1, 1.0, 1.6],
            foam_s: (2.8, 5.4),
            rumble: 0.003,
            blows_s: vec![0.0, 1.0],
            shake: 0.014,
            outside_s: (0.1, 1.5),
            cabin_s: (1.2, 2.7),
            black_s: (7.2, 8.2),
            ..Script::default()
        };
        Self {
            listener: Script {
                take: "listener".into(),
                btr_out_s: Some(1.8),
                blows_s: vec![0.0, 0.9, 1.7],
                jets_s: vec![0.1, 0.95, 1.75],
                shake: 0.02,
                ..hull.clone()
            },
            hull,
            air: Script {
                take: "air".into(),
                lamp_s: Some((0.0, 0.0)),
                lamp_left: alarm.lamp_left,
                red: alarm.red,
                daze: 0.011,
                close_s: Some((0.3, 7.0)),
                outside_s: (0.0, 4.0),
                cabin_s: (0.0, 1.5),
                black_s: (5.8, 7.2),
                ..Script::default()
            },
            power: Script {
                take: "power".into(),
                comms_out_s: Some(0.4),
                btr_out_s: Some(1.3),
                fathometer_out_s: Some(2.0),
                systems_out_s: Some(2.9),
                strip_out_s: Some(3.4),
                sonar_out_s: Some(4.8),
                tube_s: 0.9,
                lamp_s: Some((0.2, 4.0)),
                lamp_left: 0.0,
                outside_s: (3.5, 5.0),
                cabin_s: (0.0, 1.5),
                black_s: (5.2, 6.0),
                ..Script::default()
            },
            alarm,
            debrief_fade_s: 1.6,
        }
    }
}

impl DeathSceneTuning {
    /// The script of `cause`.
    pub fn script(&self, cause: DiveEndCause) -> &Script {
        match cause {
            DiveEndCause::HullBreached => &self.hull,
            DiveEndCause::Listener => &self.listener,
            DiveEndCause::O2Exhausted | DiveEndCause::Co2Blackout => &self.air,
            DiveEndCause::BatteryDead => &self.power,
        }
    }

    /// Every script with its name.
    pub fn scripts(&self) -> [(&'static str, &Script); 4] {
        [
            ("hull", &self.hull),
            ("listener", &self.listener),
            ("air", &self.air),
            ("power", &self.power),
        ]
    }

    /// Reject what cannot be played.
    pub fn validate(&self) -> Result<(), String> {
        for (name, s) in self.scripts() {
            s.validate().map_err(|e| format!("{name}: {e}"))?;
        }
        let a = self.alarm;
        if !((0.0..=1.0).contains(&a.red) && (0.0..=1.0).contains(&a.lamp_left) && a.rise_s > 0.0) {
            return Err("alarm: red and lamp_left must be 0 to 1, rise_s > 0".into());
        }
        if !(0.0..=10.0).contains(&self.debrief_fade_s) {
            return Err("debrief_fade_s must be 0 to 10".into());
        }
        Ok(())
    }
}

impl Script {
    /// When each instrument's screen goes out, in the console's order.
    pub fn instruments_out_s(&self) -> [Option<f32>; INSTRUMENTS] {
        [
            self.comms_out_s,
            self.systems_out_s,
            self.btr_out_s,
            self.sonar_out_s,
            self.fathometer_out_s,
        ]
    }

    fn validate(&self) -> Result<(), String> {
        let spans = [
            Some(self.red_s),
            Some(self.foam_s),
            Some(self.outside_s),
            Some(self.cabin_s),
            Some(self.black_s),
            self.lamp_s,
            self.water_s,
            self.close_s,
        ];
        for (a, b) in spans.into_iter().flatten() {
            if !(a >= 0.0 && b >= a && b <= SCENE_S) {
                return Err(format!("({a}, {b}) must rise within 0 to {SCENE_S} s"));
            }
        }
        let times = self
            .instruments_out_s()
            .into_iter()
            .chain([self.strip_out_s, self.carrier_lost_s])
            .flatten()
            .chain(self.blows_s.iter().copied())
            .chain(self.jets_s.iter().copied());
        for t in times {
            if !(0.0..=SCENE_S).contains(&t) {
                return Err(format!("{t} is not within 0 to {SCENE_S} s"));
            }
        }
        for v in [self.lamp_left, self.red] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{v} is not within 0 to 1"));
            }
        }
        for v in [self.shake, self.daze, self.rumble] {
            if !(0.0..=0.1).contains(&v) {
                return Err(format!("shake, daze and rumble must be 0 to 0.1, not {v}"));
            }
        }
        if self.jets_s.len() > JETS {
            return Err(format!("at most {JETS} jets_s"));
        }
        if !(self.tube_s > 0.0 && self.tube_s <= SCENE_S) {
            return Err("tube_s must be > 0".into());
        }
        Ok(())
    }

    /// The scene `s` seconds in.
    pub fn at(&self, s: f32) -> Moment {
        let out = |t: Option<f32>| t.map_or(1.0, |t| 1.0 - ((s - t) / self.tube_s).clamp(0.0, 1.0));
        let closed = self.close_s.map_or(0.0, |c| span(c, s));
        let mut jets = [0.0; JETS];
        for (jet, t) in jets.iter_mut().zip(&self.jets_s) {
            *jet = ((s - t) / JET_S).clamp(0.0, 1.0);
        }
        let foam = if self.water_s.is_some_and(|(a, _)| s >= a) {
            1.0 - span(self.foam_s, s)
        } else {
            0.0
        };
        Moment {
            seconds: s,
            instruments: self.instruments_out_s().map(out),
            strip: out(self.strip_out_s),
            carrier: self.carrier_lost_s.is_none_or(|t| s < t),
            lamp: 1.0 - (1.0 - self.lamp_left) * self.lamp_s.map_or(0.0, |l| span(l, s)),
            red: self.red * span(self.red_s, s),
            water: self.water_s.map_or(0.0, |(a, b)| {
                // It climbs fast at first: the air it drives together holds it.
                let t = ((s - a) / (b - a).max(f32::EPSILON)).clamp(0.0, 1.0);
                t * (1.3 - 0.3 * t)
            }),
            jets,
            foam,
            shake: self.shake * self.blows_s.iter().map(|b| swing(s - b)).sum::<Vec2>()
                + self.rumble * foam * tremble(s),
            daze: self.daze * closed,
            closed,
            outside: 1.0 - span(self.outside_s, s),
            cabin: 1.0 - span(self.cabin_s, s),
            black: span(self.black_s, s),
        }
    }
}

/// What is to be seen and heard at one moment of a scene.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    /// Seconds into the scene.
    pub seconds: f32,
    /// How far each screen is on, 0-1 (`console::Instrument::ALL`'s order).
    pub instruments: [f32; INSTRUMENTS],
    /// The same of the strip of lamps.
    pub strip: f32,
    /// Moss's picture still has its carrier.
    pub carrier: bool,
    /// The cabin lamp's light, 0-1.
    pub lamp: f32,
    /// The red light, 0-1.
    pub red: f32,
    /// How much of the view is under water, 0-1 from the bottom.
    pub water: f32,
    /// How far each jet of water has come in, 0-1 (right, left, above).
    pub jets: [f32; JETS],
    /// How white the water is, 0-1.
    pub foam: f32,
    /// How far the view is thrown, shares of its height.
    pub shake: Vec2,
    /// How far apart the pilot sees double, share of the view's width.
    pub daze: f32,
    /// How far the eyes have closed, 0-1.
    pub closed: f32,
    /// Gain of the world outside, 0-1.
    pub outside: f32,
    /// Gain of the cabin's own sounds, 0-1.
    pub cabin: f32,
    /// How far everything has gone dark, 0-1.
    pub black: f32,
}

impl Moment {
    /// Nobody is dying: everything on, and nothing to be seen of a scene.
    pub const ALIVE: Self = Self {
        seconds: 0.0,
        instruments: [1.0; INSTRUMENTS],
        strip: 1.0,
        carrier: true,
        lamp: 1.0,
        red: 0.0,
        water: 0.0,
        jets: [0.0; JETS],
        foam: 0.0,
        shake: Vec2::ZERO,
        daze: 0.0,
        closed: 0.0,
        outside: 1.0,
        cabin: 1.0,
        black: 0.0,
    };

    /// This moment in a cockpit that `alarm` lights already: a scene that
    /// starts under the red light does not begin by putting it out. It goes
    /// down with the scene's own lamp.
    pub fn under(mut self, alarm: &Self) -> Self {
        self.red = self.red.max(alarm.red * self.lamp);
        self.lamp = self.lamp.min(alarm.lamp);
        self
    }
}

/// The moment that `seq` is at.
pub fn moment(seq: &DeathSequence, tuning: &DeathSceneTuning) -> Moment {
    tuning.script(seq.cause).at(seq.progress() * SCENE_S)
}

/// The moment of a dive that may have ended, with or without the tunables.
pub fn moment_of(
    seq: Option<&DeathSequence>,
    tuning: Option<&Tuned<DeathSceneTuning>>,
) -> Option<Moment> {
    seq.map(|seq| match tuning {
        Some(t) => moment(seq, &t.0),
        None => moment(seq, &DeathSceneTuning::default()),
    })
}

/// How far into `span` the time `s` is, eased, 0-1.
fn span((from, to): (f32, f32), s: f32) -> f32 {
    let x = if to > from {
        ((s - from) / (to - from)).clamp(0.0, 1.0)
    } else {
        f32::from(u8::from(s >= from))
    };
    x * x * (3.0 - 2.0 * x)
}

/// The view thrown by a blow `s` seconds ago: a few swings that die away.
fn swing(s: f32) -> Vec2 {
    if s < 0.0 {
        return Vec2::ZERO;
    }
    let turn = std::f32::consts::TAU * s;
    (-3.2 * s).exp() * Vec2::new(0.6 * (5.3 * turn).sin(), (8.1 * turn).sin())
}

/// The torrent's shaking of the view, each axis within -1 to 1.
fn tremble(s: f32) -> Vec2 {
    let turn = std::f32::consts::TAU * s;
    Vec2::new(
        0.3 * (6.7 * turn).sin() + 0.2 * (10.3 * turn).sin(),
        0.6 * (7.9 * turn).sin() + 0.4 * (12.1 * turn).sin(),
    )
}

/// The dark that the debrief comes up out of.
#[derive(Component, Debug, Clone, Copy)]
pub struct DebriefDark;

/// Fades the debrief in after a death, where the console is drawn.
pub struct DeathScenePlugin;

impl Plugin for DeathScenePlugin {
    fn build(&self, app: &mut App) {
        if !crate::console::console_wanted(app) {
            return;
        }
        app.add_systems(OnEnter(AppState::Debrief), debrief_from_black)
            .add_systems(Update, lift_the_dark.run_if(in_state(AppState::Debrief)));
    }
}

/// Whether the dive of `report` ended in a death scene.
fn died(report: Option<&DebriefReport>) -> bool {
    report.is_some_and(|r| r.outcome == DiveOutcome::Lost)
}

/// `OnEnter(Debrief)`: after a death, all is still dark.
fn debrief_from_black(mut commands: Commands, report: Option<Res<DiveReport>>) {
    if !died(report.as_deref().map(|r| &r.0)) {
        return;
    }
    commands.spawn((
        Name::new("debrief dark"),
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        BackgroundColor(Color::BLACK),
        GlobalZIndex(FADE_Z),
        Pickable::IGNORE,
        DebriefDark,
        DespawnOnExit(AppState::Debrief),
    ));
}

/// `Update` (debrief): the dark lifts.
fn lift_the_dark(
    mut commands: Commands,
    time: Res<Time>,
    tuning: Option<Res<Tuned<DeathSceneTuning>>>,
    mut dark: Query<(Entity, &mut BackgroundColor), With<DebriefDark>>,
) {
    let fade = tuning.map_or_else(
        || DeathSceneTuning::default().debrief_fade_s,
        |t| t.debrief_fade_s,
    );
    for (entity, mut colour) in &mut dark {
        let left = colour.0.alpha() - time.delta_secs() / fade.max(1e-3);
        if left > 0.0 {
            colour.0.set_alpha(left);
        } else {
            commands.entity(entity).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAUSES: [DiveEndCause; 5] = [
        DiveEndCause::HullBreached,
        DiveEndCause::Listener,
        DiveEndCause::O2Exhausted,
        DiveEndCause::Co2Blackout,
        DiveEndCause::BatteryDead,
    ];

    fn steps() -> impl Iterator<Item = f32> {
        (0..=600).map(|i| i as f32 / 60.0)
    }

    #[test]
    fn a_scene_starts_as_the_dive_and_ends_dark_and_silent() {
        let t = DeathSceneTuning::default();
        t.validate().expect("the shipped scripts");
        for cause in CAUSES {
            let s = t.script(cause);
            let first = s.at(0.0);
            assert_eq!(first.instruments, [1.0; INSTRUMENTS], "{cause:?}");
            assert_eq!(
                (first.strip, first.water, first.foam, first.black),
                (1.0, 0.0, 0.0, 0.0),
                "{cause:?}"
            );
            // Bad air has had the red light on for a while.
            let air = matches!(cause, DiveEndCause::O2Exhausted | DiveEndCause::Co2Blackout);
            let light = if air { t.alarm.at(1.0) } else { Moment::ALIVE };
            assert_eq!(
                (first.lamp, first.red),
                (light.lamp, light.red),
                "{cause:?}"
            );
            assert!(first.carrier);
            // The dark holds for a while before the debrief.
            let last = s.at(SCENE_S - 1.0);
            assert_eq!(last.black, 1.0, "{cause:?}");
            assert_eq!((last.outside, last.cabin), (0.0, 0.0), "{cause:?}");
        }
    }

    /// Photosensitivity (review B6): a screen goes out once, a light comes
    /// up once, and nothing gets brighter again.
    #[test]
    fn nothing_flickers() {
        let t = DeathSceneTuning::default();
        for cause in CAUSES {
            let s = t.script(cause);
            let all: Vec<Moment> = steps().map(|x| s.at(x)).collect();
            for w in all.windows(2) {
                let (a, b) = (w[0], w[1]);
                for k in 0..INSTRUMENTS {
                    assert!(b.instruments[k] <= a.instruments[k], "{cause:?}");
                }
                assert!(b.strip <= a.strip && b.lamp <= a.lamp, "{cause:?}");
                assert!(b.red >= a.red && b.black >= a.black, "{cause:?}");
                assert!(b.water >= a.water && b.closed >= a.closed, "{cause:?}");
                assert!(b.red - a.red < 0.05, "{cause:?}: the red light jumps");
                for k in 0..JETS {
                    assert!(b.jets[k] >= a.jets[k], "{cause:?}: a jet stops");
                }
                // White once, from the first drop, and then only clearing.
                assert!(b.foam <= a.foam || a.water == 0.0, "{cause:?}");
            }
        }
    }

    /// The sonar is what the pilot lives by: it is the last thing to go.
    #[test]
    fn the_sonar_goes_last() {
        let t = DeathSceneTuning::default();
        for (name, s) in t.scripts() {
            let Some(sonar) = s.sonar_out_s else {
                continue;
            };
            for other in [
                s.comms_out_s,
                s.systems_out_s,
                s.btr_out_s,
                s.fathometer_out_s,
                s.strip_out_s,
            ] {
                assert!(other.expect("goes out") < sonar, "{name}");
            }
        }
    }

    #[test]
    fn only_a_broken_hull_lets_the_sea_in() {
        let t = DeathSceneTuning::default();
        let wet = |c| t.script(c).at(7.5).water;
        assert!((wet(DiveEndCause::HullBreached) - 1.0).abs() < 1e-5);
        assert!((wet(DiveEndCause::Listener) - 1.0).abs() < 1e-5);
        assert_eq!(wet(DiveEndCause::O2Exhausted), 0.0);
        assert_eq!(wet(DiveEndCause::BatteryDead), 0.0);
    }

    /// The lead (2027-01-01): a breach bursts in, it does not fill up.
    #[test]
    fn the_sea_fills_the_cabin_in_three_seconds_and_then_clears() {
        let t = DeathSceneTuning::default();
        for s in [&t.hull, &t.listener] {
            assert!(s.at(0.3).jets[0] > 0.5, "a jet at once");
            let full = s.at(2.8);
            assert!(full.water > 0.999 && full.foam > 0.99, "{full:?}");
            // The sonar is seen once more, in clear dark water.
            let clear = s.at(6.0);
            assert_eq!((clear.foam, clear.instruments[3]), (0.0, 1.0));
        }
    }

    /// The red light comes up with the alarm, and the scene takes it over
    /// without a step; a battery that dies under it takes it down.
    #[test]
    fn the_alarm_light_runs_into_the_scene() {
        let t = DeathSceneTuning::default();
        let on = t.alarm.at(1.0);
        assert_eq!(t.alarm.at(0.0), Moment::ALIVE);
        assert!((on.red - t.alarm.red).abs() < 1e-6);
        assert!((on.lamp - t.alarm.lamp_left).abs() < 1e-6);
        let air = t.air.at(0.0).under(&on);
        assert_eq!((air.red, air.lamp), (on.red, on.lamp));
        let power = |s| t.power.at(s).under(&on);
        assert_eq!(power(0.0).red, on.red);
        assert_eq!(power(4.0).red, 0.0);
        // Without the alarm a scene is as it was.
        assert_eq!(
            t.hull.at(1.0).under(&Moment::ALIVE).lamp,
            t.hull.at(1.0).lamp
        );
    }

    #[test]
    fn a_shorter_sequence_plays_the_whole_scene() {
        let t = DeathSceneTuning::default();
        let seq = |elapsed_ticks, duration_ticks| DeathSequence {
            cause: DiveEndCause::HullBreached,
            style: crate::flow::DeathStyle::Static,
            started_tick: 100,
            elapsed_ticks,
            duration_ticks,
        };
        assert_eq!(moment(&seq(120, 240), &t), moment(&seq(300, 600), &t));
        assert_eq!(moment(&seq(240, 240), &t).black, 1.0);
    }

    #[test]
    fn scripts_that_cannot_be_played_are_refused() {
        let bad = |f: fn(&mut Script)| {
            let mut t = DeathSceneTuning::default();
            f(&mut t.hull);
            t.validate().is_err()
        };
        assert!(bad(|s| s.black_s = (5.0, 4.0)));
        assert!(bad(|s| s.sonar_out_s = Some(11.0)));
        assert!(bad(|s| s.red = 1.5));
        assert!(bad(|s| s.tube_s = 0.0));
        assert!(bad(|s| s.blows_s = vec![-1.0]));
        assert!(bad(|s| s.jets_s = vec![0.1; JETS + 1]));
    }
}
