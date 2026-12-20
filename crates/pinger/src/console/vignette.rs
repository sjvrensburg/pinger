//! The cockpit's closing-in vignette (Q297): as the air goes bad the
//! pilot's whole view closes in, not only the sonar's glass.
//!
//! The CRT's own vignette (Q288, Q289) darkens the corners of the scope.
//! In the cockpit the scope is one screen among five, so on the lead's
//! third watch (a dive lost to oxygen, 2026-12-20) the effect went
//! unnoticed: at 1 % oxygen the edges of the picture were as bright as at
//! 92 %. This is the same closing drawn over the whole console: one UI
//! image, black with a clear middle, above every instrument.
//!
//! * How far it has closed is [`SqueezeTuning::closing`]: 0 below the first
//!   trace (CO2 under `co2_start_pct`, oxygen above `o2_start_pct`), 1 at
//!   the failure level, the worse of the two.
//! * [`overlay`] turns that into the image's size and darkness. The image
//!   starts `cockpit_vignette_open` times the size of the view (only its
//!   faint inner slope reaches the corners) and shrinks to the view itself,
//!   while its darkness rises to `cockpit_vignette`. So it both darkens and
//!   moves in: tunnel vision, not a tint.
//!
//! Presentation only, like the rest of the squeeze: it reads the gauges
//! and nothing reads it. The player's CRT-effects setting does not remove
//! it (nor the scope's closing vignette): it tells the pilot something.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::IsDefaultUiCamera;

use crate::perception::HudState;
use crate::squeeze::SqueezeTuning;
use crate::state::AppState;
use crate::tuning::Tuned;

/// Side of the vignette image, pixels (it is stretched over the view).
pub const VIGNETTE_PX: u32 = 256;
/// The clear middle: the image is fully clear within this share of its
/// half-size ...
pub const CLEAR_WITHIN: f32 = 0.35;
/// ... and fully dark from this share on (1: the middle of an edge).
pub const DARK_FROM: f32 = 1.0;
/// Above the console's boxes and text (5, 6) and the creature overlay (20),
/// below the dive's screens (90) and the loading card (100).
pub const VIGNETTE_Z: i32 = 30;

/// The vignette's image node.
#[derive(Component, Debug, Clone, Copy)]
pub struct CockpitVignette;

/// The image's handle (built once).
#[derive(Resource, Debug, Clone)]
pub struct VignetteImage(pub Handle<Image>);

/// How dark the image is at `r`, the distance from its centre as a share
/// of its half-size (1: the middle of an edge, about 1.41: a corner).
pub fn rim_alpha(r: f32) -> f32 {
    let t = ((r - CLEAR_WITHIN) / (DARK_FROM - CLEAR_WITHIN)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The image's pixels: black, with [`rim_alpha`] as its alpha (RGBA8).
pub fn vignette_pixels(side: u32) -> Vec<u8> {
    let half = side as f32 / 2.0;
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (
                (x as f32 + 0.5 - half) / half,
                (y as f32 + 0.5 - half) / half,
            );
            let a = rim_alpha(dx.hypot(dy));
            out.extend_from_slice(&[0, 0, 0, (a * 255.0).round() as u8]);
        }
    }
    out
}

/// The image's size as a multiple of the view, and its darkness `[0, 1]`,
/// when the view has closed by `closing` (`[0, 1]`). `None`: not drawn.
pub fn overlay(closing: f32, tuning: &SqueezeTuning) -> Option<(f32, f32)> {
    let c = if closing.is_finite() {
        closing.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dark = tuning.cockpit_vignette.clamp(0.0, 1.0);
    if c <= 0.0 || dark <= 0.0 {
        return None;
    }
    let open = tuning.cockpit_vignette_open.max(1.0);
    Some((open + (1.0 - open) * c, dark * c))
}

/// How dark the view is at `r` (as in [`rim_alpha`], of the view) when it
/// has closed by `closing`: what the pilot sees there.
pub fn darkness_at(r: f32, closing: f32, tuning: &SqueezeTuning) -> f32 {
    overlay(closing, tuning).map_or(0.0, |(scale, dark)| dark * rim_alpha(r / scale))
}

/// `Startup`: build the image.
pub fn load_vignette(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let image = Image::new(
        Extent3d {
            width: VIGNETTE_PX,
            height: VIGNETTE_PX,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vignette_pixels(VIGNETTE_PX),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    commands.insert_resource(VignetteImage(images.add(image)));
}

/// `OnEnter(Dive)`: the node, hidden until the air goes bad.
pub fn spawn_vignette(mut commands: Commands, image: Res<VignetteImage>) {
    commands.spawn((
        Name::new("cockpit vignette"),
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            ..default()
        },
        // Stretched over the node: left to itself an image node keeps its
        // picture square, which on a wide view is a dark box with the sides
        // of the cockpit left bright.
        ImageNode::new(image.0.clone())
            .with_color(Color::NONE)
            .with_mode(NodeImageMode::Stretch),
        GlobalZIndex(VIGNETTE_Z),
        CockpitVignette,
        DespawnOnExit(AppState::Dive),
    ));
}

/// `PostUpdate` (dive): size and darken the node from the air gauges.
pub fn update_vignette(
    hud: Option<Res<HudState>>,
    squeeze: Option<Res<Tuned<SqueezeTuning>>>,
    resources: Option<Res<Tuned<pinger_vessel::ResourceTuning>>>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    mut nodes: Query<(&mut Node, &mut ImageNode), With<CockpitVignette>>,
) {
    let size = ui_cameras.iter().find_map(Camera::logical_target_size);
    let shown = match (
        hud.as_deref(),
        squeeze.as_deref(),
        resources.as_deref(),
        size,
    ) {
        (Some(h), Some(st), Some(rt), Some(size)) => {
            overlay(st.0.closing(h, &rt.0), &st.0).map(|(scale, dark)| (size, scale, dark))
        }
        _ => None,
    };
    for (mut node, mut image) in &mut nodes {
        let (want, color) = match shown {
            Some((size, scale, dark)) => (
                Node {
                    position_type: PositionType::Absolute,
                    display: Display::Flex,
                    left: Val::Px(size.x * (1.0 - scale) / 2.0),
                    top: Val::Px(size.y * (1.0 - scale) / 2.0),
                    width: Val::Px(size.x * scale),
                    height: Val::Px(size.y * scale),
                    ..default()
                },
                Color::srgba(1.0, 1.0, 1.0, dark),
            ),
            None => (
                Node {
                    position_type: PositionType::Absolute,
                    display: Display::None,
                    ..default()
                },
                Color::NONE,
            ),
        };
        if *node != want {
            *node = want;
        }
        if image.color != color {
            image.color = color;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_image_is_clear_in_the_middle_and_black_at_the_rim() {
        assert_eq!(rim_alpha(0.0), 0.0);
        assert_eq!(rim_alpha(CLEAR_WITHIN), 0.0);
        assert_eq!(rim_alpha(DARK_FROM), 1.0);
        assert_eq!(rim_alpha(1.41), 1.0);
        let mut last = 0.0;
        for i in 0..=100 {
            let a = rim_alpha(i as f32 / 100.0);
            assert!(a >= last, "it only darkens outward");
            last = a;
        }
        let px = vignette_pixels(64);
        assert_eq!(px.len(), 64 * 64 * 4);
        let at = |x: usize, y: usize| px[(y * 64 + x) * 4 + 3];
        assert_eq!(at(32, 32), 0, "the centre");
        assert_eq!(at(0, 0), 255, "a corner");
        assert!(at(0, 32) > 240, "the middle of an edge: {}", at(0, 32));
        assert!(px.chunks(4).all(|p| p[..3] == [0, 0, 0]), "black");
    }

    #[test]
    fn it_is_not_drawn_until_the_air_goes_bad_and_then_moves_in_and_darkens() {
        let t = SqueezeTuning::default();
        assert_eq!(overlay(0.0, &t), None);
        assert_eq!(overlay(-1.0, &t), None);
        assert_eq!(overlay(f32::NAN, &t), None);
        let (scale, dark) = overlay(1.0, &t).expect("closed");
        assert_eq!(scale, 1.0, "closed: the image is the view");
        assert_eq!(dark, t.cockpit_vignette);
        let mut last = (f32::INFINITY, 0.0);
        for i in 1..=20 {
            let (scale, dark) = overlay(i as f32 / 20.0, &t).expect("drawn");
            assert!(scale < last.0 && dark > last.1, "step {i}");
            assert!(scale <= t.cockpit_vignette_open);
            last = (scale, dark);
        }
        // Switched off in the file: never drawn.
        let off = SqueezeTuning {
            cockpit_vignette: 0.0,
            ..t
        };
        assert_eq!(overlay(1.0, &off), None);
    }

    /// Seen in the first export: the square picture drawn square, as a box
    /// in the middle of a 16:9 view.
    #[test]
    fn the_image_is_stretched_over_the_whole_view() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.insert_resource(VignetteImage(Handle::default()));
        world
            .run_system_once(spawn_vignette)
            .expect("the system runs");
        let mut nodes = world.query_filtered::<&ImageNode, With<CockpitVignette>>();
        let image = nodes.single(&world).expect("one vignette");
        assert!(matches!(image.image_mode, NodeImageMode::Stretch));
    }

    /// The point of Q297: it must be plain to see well before the end, and
    /// must leave the middle of the view readable to the end.
    #[test]
    fn the_shipped_look_is_plain_at_the_critical_alarm_and_leaves_the_middle_clear() {
        let t = SqueezeTuning::default();
        // Oxygen at the critical alarm (15 % of 30 % -> 0 %): half closed.
        let corner = darkness_at(1.41, 0.5, &t);
        let edge = darkness_at(1.0, 0.5, &t);
        assert!(corner >= 0.4, "corners at half closed: {corner}");
        assert!(edge >= 0.2, "edges at half closed: {edge}");
        // Just before the end the edges are nearly black ...
        assert!(darkness_at(1.0, 0.95, &t) >= 0.75);
        // ... and the middle third stays clear throughout.
        for i in 0..=20 {
            assert_eq!(darkness_at(0.3, i as f32 / 20.0, &t), 0.0, "step {i}");
        }
    }
}
