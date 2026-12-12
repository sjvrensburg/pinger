//! The shipped tuning file owned by this crate parses to the defaults.

use pinger_fauna::FaunaTuning;

#[test]
fn fauna_ron_parses_and_matches_defaults() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/tuning/fauna.ron");
    let text = std::fs::read_to_string(path).expect("read fauna.ron");
    let tuning: FaunaTuning = ron::from_str(&text).expect("parse fauna.ron");
    tuning.validate().expect("valid");
    assert_eq!(tuning, FaunaTuning::default());
}

#[test]
fn defaults_round_trip_and_reject_nonsense() {
    let d = FaunaTuning::default();
    d.validate().expect("defaults are valid");
    let text = ron::to_string(&d).expect("serialise");
    let back: FaunaTuning = ron::from_str(&text).expect("parse");
    assert_eq!(back, d);
    // Missing sections take the defaults.
    let empty: FaunaTuning = ron::from_str("()").expect("parse");
    assert_eq!(empty, d);
    let mut bad = d.clone();
    bad.listener.brain.hunt_interest = 0.0;
    let err = bad.validate().expect_err("hunt below investigate");
    assert!(err.starts_with("listener.brain:"), "{err}");
    let mut bad = d;
    bad.latcher.perception.sigma_min_m = -1.0;
    let err = bad.validate().expect_err("negative sigma");
    assert!(err.starts_with("latcher.perception:"), "{err}");
}
