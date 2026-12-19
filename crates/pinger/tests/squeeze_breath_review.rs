//! Q288 review aid (not a check): renders the pilot's breathing in the full
//! cabin mix through the offline audio graph, CO2 stepped from the baseline
//! towards failure, for the lead's ear. Ignored; run with
//! `PINGER_BREATH_REVIEW=out/dir cargo test -p pinger --test squeeze_breath_review -- --ignored --nocapture`.
//! Writes `breath_steps.wav` (CO2 0.5, 1, 2, 3, 4, 4.8 %, 12 s each),
//! `breath_none.wav` (the same 72 s with CO2 held at the baseline: no breath)
//! and `breath_o2_steps.wav` (Q289: CO2 at the baseline, oxygen 60, 40, 30,
//! 20, 12, 3 %, 12 s each).

use bevy::prelude::*;
use pinger::audio::{AudioSettings, PingerAudioPlugin};
use pinger::runtime::RuntimeMode;
use pinger::testing::{run_until, step_fixed};
use pinger::vessel::Vessel;
use pinger::{AppState, LaunchOptions};

const HZ: u64 = 60;
const SEGMENT_S: u64 = 12;

fn launch() -> App {
    let mut app = pinger::runtime::build_app(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: 1,
        dive: true,
        tunables: std::env::var_os("PINGER_BREATH_TUNABLES").map(Into::into),
        ..Default::default()
    });
    if !app.is_plugin_added::<AssetPlugin>() {
        app.add_plugins(AssetPlugin::default());
    }
    app.add_plugins(PingerAudioPlugin {
        settings: Some(AudioSettings::default()),
        ..PingerAudioPlugin::offline()
    })
    .insert_resource(bevy_seedling::node::DiffRate(std::time::Duration::ZERO));
    pinger::runtime::prepare_manual(&mut app);
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    app
}

/// Cabin CO2 and the oxygen left, percent.
fn set_air(app: &mut App, (co2_pct, o2_pct): (f64, f64)) {
    let mut q = app.world_mut().query::<&mut Vessel>();
    let mut v = q.single_mut(app.world_mut()).expect("one sub");
    v.resources.co2_pct = co2_pct;
    v.resources.o2_pct = o2_pct;
}

fn render(levels: &[(f64, f64)], path: &std::path::Path) {
    let mut app = launch();
    let rate = app
        .world()
        .resource::<pinger::audio::OfflineAudio>()
        .sample_rate();
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).expect("wav");
    for &air in levels {
        for _ in 0..SEGMENT_S * HZ {
            set_air(&mut app, air);
            step_fixed(&mut app, 1);
            let offline = app.world().resource::<pinger::audio::OfflineAudio>();
            for x in offline.render(rate as usize / HZ as usize) {
                w.write_sample((x.clamp(-1.0, 1.0) * 32767.0) as i16)
                    .expect("sample");
            }
        }
    }
    w.finalize().expect("finalize");
    println!("wrote {}", path.display());
}

#[test]
#[ignore = "review aid: writes WAVs for the lead (PINGER_BREATH_REVIEW=dir)"]
fn render_the_breathing_for_review() {
    let Some(dir) = std::env::var_os("PINGER_BREATH_REVIEW") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("dir");
    // Keep the air clock out of the CO2 steps: O2 full.
    let co2 = [0.5, 1.0, 2.0, 3.0, 4.0, 4.8].map(|c| (c, 100.0));
    render(&co2, &dir.join("breath_steps.wav"));
    render(&[(0.5, 100.0); 6], &dir.join("breath_none.wav"));
    // Q289: the scrubber keeps up, the oxygen runs out.
    let o2 = [60.0, 40.0, 30.0, 20.0, 12.0, 3.0].map(|o| (0.5, o));
    render(&o2, &dir.join("breath_o2_steps.wav"));
}
