// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use bevy::prelude::*;
use pinger::cli::{LaunchOptions, USAGE};
use pinger::runtime::{build_app, run_headless};

fn main() -> AppExit {
    let mut opts = match LaunchOptions::parse(std::env::args().skip(1)) {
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
