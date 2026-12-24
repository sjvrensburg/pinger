//! The game's window on a desktop (Q338): its first size, full screen, its icon. Presentation only.
//!
//! * **Size:** [`WINDOW_SIZE`] logical pixels, or the same shape smaller where that does not fit
//!   on the screen ([`fitting`]). A laptop with display scaling often has fewer: 1920×1080 at
//!   150 % is 1280×720 logical pixels. `--screen-size` is left alone.
//! * **Full screen:** the player setting [`FULLSCREEN_KEY`](crate::settings::FULLSCREEN_KEY)
//!   (`F11`), without a border and without changing the screen's resolution.
//! * **Icon:** Windows shows it in the title bar and the taskbar, X11 in the window list. Wayland
//!   has no window icons: there the desktop finds the icon through the window's name and the
//!   `.desktop` file of the package ([`APP_ID`]).
//!
//! In a browser the page decides all three.

use bevy::prelude::*;
use bevy::window::{Monitor, MonitorSelection, PrimaryMonitor, PrimaryWindow, WindowMode};

use crate::runtime::WINDOW_SIZE;
use crate::settings::Settings;

/// The window's name for the desktop: the stem of `packaging/linux/pinger.desktop`.
pub const APP_ID: &str = "pinger";

/// Share of the screen a new window may take, so that its title bar and the taskbar fit too.
const ROOM: Vec2 = Vec2::new(0.94, 0.86);

/// Drawn by `scripts/make-icon.py`.
#[cfg(not(target_arch = "wasm32"))]
static ICON_PNG: &[u8] = include_bytes!("../../../packaging/icon/pinger.png");

/// The windowed game's window; see the [module docs](self).
pub struct GameWindowPlugin {
    /// The size was asked for (`--screen-size`): do not fit it to the screen.
    pub fixed_size: bool,
}

impl Plugin for GameWindowPlugin {
    #[cfg(target_arch = "wasm32")]
    fn build(&self, _app: &mut App) {}

    #[cfg(not(target_arch = "wasm32"))]
    fn build(&self, app: &mut App) {
        app.add_systems(Update, set_icon);
        if !self.fixed_size {
            app.add_systems(Update, fit_to_screen);
        }
        // A replay changes the settings it recorded, but not the viewer's window.
        app.add_systems(
            Update,
            follow_setting.run_if(not(resource_exists::<crate::runtime::ReplayRun>)),
        );
    }
}

/// The size of a new window on a screen of `screen` logical pixels: [`WINDOW_SIZE`], or as much of
/// it as fits, in the same shape.
pub fn fitting(screen: Vec2) -> Vec2 {
    let wanted = WINDOW_SIZE.as_vec2();
    let share = (screen * ROOM / wanted).min_element().min(1.0);
    (wanted * share).floor()
}

/// Once, as soon as the screen is known.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn fit_to_screen(
    mut window: Query<&mut Window, With<PrimaryWindow>>,
    primary: Query<&Monitor, With<PrimaryMonitor>>,
    any: Query<&Monitor>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    // Wayland does not say which screen is the primary one.
    let (Ok(mut window), Some(screen)) = (window.single_mut(), primary.iter().chain(&any).next())
    else {
        return;
    };
    *done = true;
    let logical = UVec2::new(screen.physical_width, screen.physical_height).as_vec2()
        / screen.scale_factor as f32;
    let size = fitting(logical);
    if size.x > 0.0 && size.x < window.width() && window.mode == WindowMode::Windowed {
        window.resolution.set(size.x, size.y);
        window.position = WindowPosition::Centered(MonitorSelection::Primary);
    }
}

/// The window follows the player's setting.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn follow_setting(mut window: Query<&mut Window, With<PrimaryWindow>>, settings: Res<Settings>) {
    let mode = if settings.fullscreen {
        WindowMode::BorderlessFullscreen(MonitorSelection::Current)
    } else {
        WindowMode::Windowed
    };
    if let Ok(mut window) = window.single_mut()
        && window.mode != mode
    {
        window.mode = mode;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn set_icon(
    window: Query<Entity, With<PrimaryWindow>>,
    mut done: Local<bool>,
    // Window calls belong on the main thread.
    _main_thread: bevy::ecs::system::NonSendMarker,
) {
    if *done {
        return;
    }
    let Ok(entity) = window.single() else {
        return;
    };
    bevy::winit::WINIT_WINDOWS.with_borrow(|windows| {
        let Some(window) = windows.get_window(entity) else {
            return;
        };
        *done = true;
        match decode() {
            Ok(icon) => window.set_window_icon(Some(icon)),
            Err(err) => warn!("window icon: {err}"),
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn decode() -> Result<winit::window::Icon, String> {
    let picture = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png)
        .map_err(|err| err.to_string())?
        .into_rgba8();
    let (width, height) = picture.dimensions();
    winit::window::Icon::from_rgba(picture.into_raw(), width, height).map_err(|err| err.to_string())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_a_picture_a_window_accepts() {
        decode().expect("packaging/icon/pinger.png");
    }

    #[test]
    fn a_new_window_fits_the_screen_in_its_own_shape() {
        // A desk monitor has room for the whole size.
        assert_eq!(fitting(Vec2::new(1920.0, 1080.0)), WINDOW_SIZE.as_vec2());
        // Laptops with display scaling: 1920×1080 at 150 %, 1920×1440 at 200 %.
        for screen in [Vec2::new(1280.0, 720.0), Vec2::new(960.0, 720.0)] {
            let size = fitting(screen);
            assert!(size.cmple(screen * ROOM).all(), "{size} on {screen}");
            assert!((size.x / size.y - 16.0 / 9.0).abs() < 0.01, "{size}");
            assert!(size.x > screen.x * 0.8, "{size} on {screen}");
        }
    }

    #[test]
    fn the_window_follows_the_setting() {
        let mut app = App::new();
        app.init_resource::<Settings>()
            .add_systems(Update, follow_setting);
        let window = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let mode = |app: &App| app.world().get::<Window>(window).expect("window").mode;
        app.update();
        assert_eq!(mode(&app), WindowMode::Windowed);
        app.world_mut().resource_mut::<Settings>().fullscreen = true;
        app.update();
        assert_eq!(
            mode(&app),
            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
        );
        app.world_mut().resource_mut::<Settings>().fullscreen = false;
        app.update();
        assert_eq!(mode(&app), WindowMode::Windowed);
    }

    #[test]
    fn the_desktop_file_carries_the_windows_name() {
        let desktop = include_str!("../../../packaging/linux/pinger.desktop");
        for line in [
            format!("Exec={APP_ID}"),
            format!("Icon={APP_ID}"),
            format!("StartupWMClass={APP_ID}"),
        ] {
            assert!(desktop.lines().any(|l| l == line), "{line}");
        }
    }
}
