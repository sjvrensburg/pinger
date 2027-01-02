//! Where the Siltbacks lie (Q356): in silt, near what the pilot came for, in
//! the later sectors only, and without moving anything else.

use pinger_core::{DensityField, MaterialId, Seed, TrenchPos};
use pinger_procgen::{
    CreatureKind, CreaturePlacement, GenConfig, GeneratedSector, generate, material_at, open_band,
};
use rayon::prelude::*;

/// The accepted sectors of index `sector` among the campaigns `0..n`.
fn sectors(sector: u32, n: u64, cfg: &GenConfig) -> Vec<GeneratedSector> {
    (0..n)
        .into_par_iter()
        .filter_map(|s| generate(Seed(s), sector, cfg).ok())
        .collect()
}

fn siltbacks(s: &GeneratedSector) -> Vec<&CreaturePlacement> {
    s.placements
        .creatures
        .iter()
        .filter(|c| c.kind == CreatureKind::Siltback)
        .collect()
}

#[test]
fn a_siltback_lies_in_silt_near_a_recorder() {
    let cfg = GenConfig::default();
    let pc = &cfg.placement;
    let (mut all, mut with, mut by_recorder) = (0, 0, 0);
    for sector in [1, 2] {
        for s in sectors(sector, 24, &cfg) {
            all += 1;
            let lying = siltbacks(&s);
            assert!(lying.len() <= pc.siltbacks as usize);
            let latcher = s.placements.creature(CreatureKind::Latcher).expect("one");
            for c in &lying {
                let (at, chamber) = (c.home.at, c.home.chamber.expect("in a chamber"));
                let what = format!("campaign {:?} sector {sector}: {at:?}", s.campaign);
                assert_ne!(chamber, s.graph.entry, "{what}");
                assert!(!latcher.territory.contains(&chamber), "{what}");
                let r = pc.siltback_bed_m;
                for (dx, dy) in [(0.0, 0.0), (r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r)] {
                    let p = TrenchPos::new(at.x + dx, at.y + dy, at.z);
                    assert!(!s.volume.is_solid(p), "{what}: in rock");
                    let floor = open_band(&s.volume, p).1;
                    let under = material_at(&s.volume, TrenchPos::new(p.x, p.y, floor + 0.5));
                    assert_eq!(under, MaterialId::Silt, "{what}");
                }
                let floor = open_band(&s.volume, at).1;
                assert!(
                    (floor - at.z - pc.siltback_above_silt_m).abs() < 0.3,
                    "{what}"
                );
                let near = s.placements.recorders.iter().any(|rec| {
                    pc.siltback_recorder_m
                        .contains((rec.at.x - at.x).hypot(rec.at.y - at.y))
                });
                by_recorder += u32::from(near);
            }
            with += u32::from(!lying.is_empty());
        }
    }
    eprintln!("{all} sectors, {with} with a Siltback, {by_recorder} beside a recorder");
    assert!(all >= 12, "{all} sectors");
    assert!(with * 10 >= all * 8, "{with} of {all} have one");
    assert!(by_recorder * 10 >= with * 7, "{by_recorder} of {with}");
}

/// A campaign's first sector has none, and where there is one the rest of the
/// sector is as it would be without.
#[test]
fn a_siltback_moves_nothing_else() {
    let cfg = GenConfig::default();
    for s in sectors(0, 8, &cfg) {
        assert!(siltbacks(&s).is_empty());
    }
    let mut none = GenConfig::default();
    none.placement.siltbacks = 0;
    let (with, without) = (sectors(1, 8, &cfg), sectors(1, 8, &none));
    assert!(!with.is_empty() && with.len() == without.len());
    for (mut a, b) in with.into_iter().zip(without) {
        a.placements
            .creatures
            .retain(|c| c.kind != CreatureKind::Siltback);
        assert_eq!(a.placements, b.placements);
        assert_eq!(a.content_hash(), b.content_hash());
    }
}
