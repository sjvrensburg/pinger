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
