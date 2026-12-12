//! Every shipped tuning file owned by this crate parses (P0-05).

use pinger_acoustics::timing::{PLAYTEST_RANGE_MPS, WaveTiming};

#[test]
fn wave_ron_parses_and_is_playable() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/tuning/wave.ron");
    let text = std::fs::read_to_string(path).expect("read wave.ron");
    let timing: WaveTiming = ron::from_str(&text).expect("parse wave.ron");
    assert!(timing.is_stable());
    assert!(PLAYTEST_RANGE_MPS.contains(&timing.sound_speed_mps));
}

#[test]
fn pings_ron_parses_and_matches_defaults() {
    use pinger_acoustics::waveform::PingTuning;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/tuning/pings.ron");
    let text = std::fs::read_to_string(path).expect("read pings.ron");
    let tuning: PingTuning = ron::from_str(&text).expect("parse pings.ron");
    tuning.validate().expect("valid");
    assert_eq!(tuning, PingTuning::default());
}
