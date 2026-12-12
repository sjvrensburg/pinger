//! Every shipped tuning file owned by this crate parses (P0-05).

use pinger_core::MaterialPalette;

#[test]
fn materials_ron_parses_and_matches_defaults() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/tuning/materials.ron"
    );
    let text = std::fs::read_to_string(path).expect("read materials.ron");
    let pal: MaterialPalette = ron::from_str(&text).expect("parse materials.ron");
    // The shipped file starts as the documented defaults; retuning changes both.
    assert_eq!(pal, MaterialPalette::default());
}
