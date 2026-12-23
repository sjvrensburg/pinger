// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use bevy::prelude::*;
use pinger::cli::{LaunchOptions, USAGE};
use pinger::runtime::{build_app, run_headless};

#[cfg(not(target_arch = "wasm32"))]
fn launch_args() -> impl Iterator<Item = String> {
    std::env::args().skip(1)
}

#[cfg(target_arch = "wasm32")]
fn launch_args() -> impl Iterator<Item = String> {
    pinger::web::args().into_iter()
}

fn main() -> AppExit {
    // The page's worker loads the program only to call `pinger_find_sector`.
    #[cfg(target_arch = "wasm32")]
    if pinger::web::in_worker() {
        return AppExit::Success;
    }
    let mut opts = match LaunchOptions::parse(launch_args()) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("pinger: {err}\n\n{USAGE}");
            return AppExit::from_code(2);
        }
    };
    if opts.help {
        print!("{USAGE}");
        return AppExit::Success;
    }
    // The real game keeps the player's settings (P6-04); tests never do.
    opts.user_settings = true;
    if opts.mode.is_headless() {
        run_headless(&opts)
    } else if opts.replay.is_some() {
        pinger::viewer::run_viewer(&opts)
    } else {
        build_app(&opts).run()
    }
}
