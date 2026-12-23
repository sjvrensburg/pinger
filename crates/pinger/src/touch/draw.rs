//! Draws the touch controls over the console (Q332): one node for each
//! button and two for the stick, lit from the cockpit's own gauges
//! ([`look`]). A replay started with `--touch` shows them too.

use bevy::prelude::*;
use bevy::text::{FontSize, LineHeight};
use pinger_agent_protocol::ConsoleView;

use super::{Button, Form, TouchControls, TouchLayout};
use crate::hud::prompt_wants_arm;
use crate::palette::{self, Palette};
use crate::perception::hud::{HudTrim, SwitchLamp};
use crate::perception::{ConsoleFocus, HudState};
use crate::state::AppState;
use crate::tuning::Tuned;

/// Over the console and the view closing in (`console::vignette`): the
/// controls stay visible when the air goes bad. Under the menus.
const TOUCH_Z: i32 = 40;

/// How a button is lit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// It would do nothing now.
    Dim,
    /// Ready to be used.
    Plain,
    /// What it switches is on.
    On,
    /// It has power, as it should.
    Powered,
    /// The game asks for it.
    Asked,
    /// It has no power.
    Fault,
}

/// How `button` is lit and what stands under its label.
pub fn look(
    button: Button,
    hud: &HudState,
    view: ConsoleView,
    controls: &TouchControls,
    form: Form,
) -> (Look, Option<String>) {
    let on = |on: bool| if on { Look::On } else { Look::Plain };
    let asks_arm = hud.cargo.is_some_and(prompt_wants_arm);
    let asks_air = hud.cargo.is_some_and(crate::hud::prompt_offers_air);
    let lamp = |l: SwitchLamp| match l {
        SwitchLamp::On => Look::Powered,
        SwitchLamp::Off => Look::Plain,
        SwitchLamp::NoPower => Look::Fault,
    };
    let ready = |on: Option<bool>| {
        if on == Some(false) {
            Look::Dim
        } else {
            Look::Plain
        }
    };
    let plain = |l: Look| (l, None);
    match button {
        Button::Ping => plain(ready(hud.sonar.map(|s| s.ready.tick))),
        Button::Sweep => plain(ready(hud.sonar.map(|s| s.ready.sweep))),
        Button::Rise => plain(on(hud.trim == HudTrim::Positive)),
        Button::Sink => plain(on(hud.trim == HudTrim::Negative)),
        Button::Quiet => plain(on(hud.silent_running)),
        Button::Range => (Look::Plain, hud.scope_range_m.map(|m| format!("{m} M"))),
        Button::Arm => plain(if asks_arm { Look::Asked } else { Look::Plain }),
        Button::Air => plain(if asks_air { Look::Asked } else { Look::Dim }),
        Button::Decoy => (
            if hud.decoys == Some(0) {
                Look::Dim
            } else {
                Look::Plain
            },
            hud.decoys.map(|n| format!("{n} LEFT")),
        ),
        Button::Scrub => plain(lamp(hud.systems.scrubber)),
        Button::Heat => plain(lamp(hud.systems.heater)),
        Button::Thrust => plain(lamp(hud.systems.thrusters)),
        // The way to the air on a phone.
        Button::More if controls.more => plain(Look::On),
        Button::More if asks_air && form != Form::Tablet => plain(Look::Asked),
        Button::View(v) => plain(on(v == view)),
        Button::Hold
        | Button::Blow
        | Button::Flood
        | Button::Ring
        | Button::More
        | Button::Menu => plain(Look::Plain),
    }
}

/// What the prompt tells a player who touches (`TAP ARM`), in place of a key.
pub fn ask(button: Button, controls: &TouchControls, form: Option<Form>) -> String {
    match button {
        Button::Air if !controls.more && form.is_some_and(|f| f != Form::Tablet) => {
            "TAP MORE, AIR".into()
        }
        b => format!("TAP {}", b.label()),
    }
}

/// A node of the touch controls.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub enum TouchNode {
    /// A button's box.
    Button(Button),
    /// The stick's ring.
    Ring,
    /// The stick's knob.
    Knob,
}

/// A button's text.
#[derive(Component, Debug, Clone, Copy)]
pub struct TouchLabel(Button);

fn place(r: Rect) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: px(r.min.x),
        top: px(r.min.y),
        width: px(r.width()),
        height: px(r.height()),
        ..default()
    }
}

/// `PostUpdate`: the controls as they are now; in a dive only.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn draw_controls(
    mut commands: Commands,
    controls: Option<Res<TouchControls>>,
    state: Res<State<AppState>>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    (hud, focus, tuned): (
        Option<Res<HudState>>,
        Option<Res<ConsoleFocus>>,
        Option<Res<Tuned<Palette>>>,
    ),
    assets: Res<AssetServer>,
    mut nodes: Query<(
        Entity,
        &TouchNode,
        &mut Node,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
    mut labels: Query<(&TouchLabel, &mut Text, &mut TextColor)>,
    mut drawn: Local<Option<TouchLayout>>,
) {
    let size = ui_cameras.iter().find_map(Camera::logical_target_size);
    let want = match (&controls, size) {
        (Some(c), Some(size)) if c.on && *state.get() == AppState::Dive => {
            Some((TouchLayout::new(size, c.more), c))
        }
        _ => None,
    };
    let Some((layout, controls)) = want else {
        for (e, ..) in &nodes {
            commands.entity(e).despawn();
        }
        *drawn = None;
        return;
    };
    let pal = palette::in_force(tuned.as_deref());
    if drawn.as_ref() != Some(&layout) {
        for (e, ..) in &nodes {
            commands.entity(e).despawn();
        }
        spawn(&mut commands, &layout, &assets.load(crate::hud::HUD_FONT));
        *drawn = Some(layout);
        return;
    }
    let hud = hud.map(|h| h.clone()).unwrap_or_default();
    let view = focus.map_or(ConsoleView::Console, |f| f.0);
    let looks = |b: Button| look(b, &hud, view, controls, layout.form);
    let pressed = |b: Button| controls.held.iter().any(|(_, h)| *h == b);
    let (screen, dim, ink) = (
        pal.screen.color(),
        pal.screen_dim.color(),
        pal.console_shadow.color(),
    );
    for (_, node, mut place, mut fill, mut edge) in &mut nodes {
        let (want_fill, want_edge) = match *node {
            TouchNode::Button(b) if pressed(b) => (pal.contact.color(), pal.contact.color()),
            TouchNode::Button(b) => match looks(b).0 {
                Look::Dim => (pal.screen_face.color(), dim.with_alpha(0.4)),
                Look::Plain => (pal.screen_face.color(), dim),
                Look::On => (screen, screen),
                Look::Powered => (pal.screen_face.color(), pal.ok.color()),
                Look::Asked => (pal.ok.color(), pal.ok.color()),
                Look::Fault => (pal.screen_face.color(), pal.danger.color()),
            },
            TouchNode::Ring => (pal.screen_face.color(), dim),
            TouchNode::Knob => {
                let lever = controls.stick.map_or(Vec2::ZERO, |(_, v)| v);
                let r = knob(&layout, lever);
                if place.left != px(r.min.x) || place.top != px(r.min.y) {
                    (place.left, place.top) = (px(r.min.x), px(r.min.y));
                }
                match controls.stick {
                    Some(_) => (pal.contact.color(), pal.contact.color()),
                    None => (dim.with_alpha(0.5), screen),
                }
            }
        };
        if fill.0 != want_fill {
            fill.0 = want_fill;
        }
        let want_edge = BorderColor::all(want_edge);
        if *edge != want_edge {
            *edge = want_edge;
        }
    }
    for (label, mut text, mut colour) in &mut labels {
        let (l, detail) = looks(label.0);
        let words = match detail {
            Some(d) => format!("{}\n{d}", label.0.label()),
            None => label.0.label().to_owned(),
        };
        if text.0 != words {
            text.0 = words;
        }
        let want = match l {
            _ if pressed(label.0) => ink,
            Look::On | Look::Asked => ink,
            Look::Dim => dim.with_alpha(0.6),
            Look::Plain => screen,
            Look::Powered => pal.ok.color(),
            Look::Fault => pal.danger.color(),
        };
        if colour.0 != want {
            colour.0 = want;
        }
    }
}

/// The knob for the levers `v` (`x` yaw, `y` throttle).
fn knob(layout: &TouchLayout, v: Vec2) -> Rect {
    let r = 0.5 * layout.stick.width();
    let to = Vec2::new(v.x, -v.y).clamp_length_max(1.0) * 0.6 * r;
    Rect::from_center_half_size(layout.stick.center() + to, Vec2::splat(0.38 * r))
}

fn spawn(commands: &mut Commands, layout: &TouchLayout, font: &Handle<Font>) {
    let common = |r: Rect, round: bool| {
        (
            Node {
                border: UiRect::all(px(if round { 2.0 } else { 1.5 })),
                border_radius: if round {
                    BorderRadius::MAX
                } else {
                    BorderRadius::all(px(4))
                },
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..place(r)
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
            GlobalZIndex(TOUCH_Z),
            DespawnOnExit(AppState::Dive),
        )
    };
    commands.spawn((
        Name::new("touch stick"),
        TouchNode::Ring,
        common(layout.stick, true),
    ));
    commands.spawn((
        Name::new("touch stick knob"),
        TouchNode::Knob,
        common(knob(layout, Vec2::ZERO), true),
        ZIndex(1),
    ));
    for (button, r) in &layout.buttons {
        commands
            .spawn((
                Name::new(format!("touch {}", button.label())),
                TouchNode::Button(*button),
                common(*r, false),
            ))
            .with_child((
                TouchLabel(*button),
                Text::new(button.label()),
                TextFont {
                    font: font.clone().into(),
                    font_size: FontSize::Px(layout.font_px),
                    ..default()
                },
                LineHeight::Px(layout.font_px.round()),
                TextColor(Color::NONE),
                TextLayout::new(Justify::Center, bevy::text::LineBreak::NoWrap),
            ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perception::hud::{SonarGauge, SonarReady};
    use crate::recorders::{AirLamp, HudCargo};

    fn seen(button: Button, hud: &HudState, more: bool) -> Look {
        let controls = TouchControls {
            more,
            ..TouchControls::shown()
        };
        look(button, hud, ConsoleView::Btr, &controls, Form::PhoneWide).0
    }

    #[test]
    fn buttons_show_what_is_on_ready_and_asked_for() {
        let mut hud = HudState {
            trim: HudTrim::Negative,
            silent_running: true,
            scope_range_m: Some(80),
            decoys: Some(0),
            sonar: Some(SonarGauge {
                segments: 8,
                lit: 3,
                ready: SonarReady {
                    tick: true,
                    sweep: false,
                },
            }),
            ..HudState::default()
        };
        assert_eq!(seen(Button::Ping, &hud, false), Look::Plain);
        assert_eq!(seen(Button::Sweep, &hud, false), Look::Dim);
        assert_eq!(seen(Button::Sink, &hud, false), Look::On);
        assert_eq!(seen(Button::Rise, &hud, false), Look::Plain);
        assert_eq!(seen(Button::Quiet, &hud, false), Look::On);
        assert_eq!(seen(Button::Decoy, &hud, true), Look::Dim);
        assert_eq!(seen(Button::More, &hud, true), Look::On);
        assert_eq!(seen(Button::View(ConsoleView::Btr), &hud, false), Look::On);
        assert_eq!(
            seen(Button::View(ConsoleView::Sonar), &hud, false),
            Look::Plain
        );
        let c = TouchControls::shown();
        let range = look(Button::Range, &hud, ConsoleView::Btr, &c, Form::Tablet);
        assert_eq!(range.1.as_deref(), Some("80 M"));
        // A recorder in reach asks for the arm, thin air for the bottle,
        // which on a phone is behind MORE.
        hud.cargo = Some(HudCargo {
            in_reach: true,
            ..HudCargo::default()
        });
        assert_eq!(seen(Button::Arm, &hud, false), Look::Asked);
        hud.cargo = Some(HudCargo {
            air: AirLamp::Ready,
            air_callable: true,
            ..HudCargo::default()
        });
        assert_eq!(seen(Button::Arm, &hud, false), Look::Plain);
        assert_eq!(seen(Button::Air, &hud, true), Look::Asked);
        assert_eq!(seen(Button::More, &hud, false), Look::Asked);
    }

    #[test]
    fn the_prompt_names_the_button_to_tap() {
        let mut c = TouchControls::shown();
        let phone = Some(Form::PhoneTall);
        assert_eq!(ask(Button::Arm, &c, phone), "TAP ARM");
        assert_eq!(ask(Button::Air, &c, phone), "TAP MORE, AIR");
        assert_eq!(ask(Button::Air, &c, Some(Form::Tablet)), "TAP AIR");
        c.more = true;
        assert_eq!(ask(Button::Air, &c, phone), "TAP AIR");
    }

    #[test]
    fn the_knob_stays_on_the_stick() {
        let l = TouchLayout::new(Vec2::new(844.0, 334.0), false);
        for v in [Vec2::ZERO, Vec2::X, Vec2::NEG_Y, Vec2::ONE, Vec2::NEG_ONE] {
            let k = knob(&l, v);
            assert!(
                l.stick.contains(k.min) && l.stick.contains(k.max),
                "{v}: {k:?}"
            );
        }
        assert!(
            knob(&l, Vec2::Y).center().y < l.stick.center().y,
            "ahead is up"
        );
    }
}
