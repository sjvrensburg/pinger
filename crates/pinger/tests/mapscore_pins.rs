//! Q241: the map scorer (`pinger_procgen::mapscore`, a pure crate) carries
//! copies of a few constants that live in this crate. They must stay equal
//! to what the game ships.

use pinger::ai::{CreatureTuning, Species, TEST_SECTOR_LISTENER_PATROL};
use pinger::perception::HydrophoneTuning;
use pinger::recorders::RecorderTuning;
use pinger_procgen::mapscore::{ScoreConfig, test_sector};

#[test]
fn the_scorer_uses_the_shipped_beacons_and_hydrophone() {
    let cfg = ScoreConfig::default();
    let recorders = RecorderTuning::default();
    assert_eq!(
        cfg.recorder_beacon.level_db,
        recorders.recorder_beacon.level_db
    );
    assert_eq!(cfg.recorder_beacon.band, recorders.recorder_beacon.band);
    assert_eq!(cfg.buoy_beacon.level_db, recorders.buoy_beacon.level_db);
    assert_eq!(cfg.buoy_beacon.band, recorders.buoy_beacon.band);
    let hydrophone = HydrophoneTuning::default();
    assert_eq!(cfg.hydrophone.threshold_db, hydrophone.threshold_db);
    assert_eq!(cfg.hydrophone.snr_min_db, hydrophone.snr_min_db);
}

#[test]
fn the_scorer_knows_the_test_sector_as_shipped() {
    let recorders = RecorderTuning::default();
    assert_eq!(
        recorders.test_sector.recorders,
        test_sector::RECORDERS.to_vec()
    );
    assert_eq!(recorders.test_sector.buoy, Some(test_sector::BUOY));
    assert_eq!(TEST_SECTOR_LISTENER_PATROL, test_sector::PATROL);
    let listener = CreatureTuning::default()
        .spawns
        .into_iter()
        .find(|s| s.species == Species::Listener)
        .expect("a Listener spawns in the test sector");
    assert_eq!(listener.patrol, test_sector::PATROL);
}
