//! P4-09: determinism and snapshots.
//!
//! Five fixed seeds are generated on a one-thread rayon pool and on the
//! default pool; the two must be identical (every field, and the content
//! hash). Their hashes ([`GeneratedSector::content_hash`]: FNV-1a over the
//! volume's cells, graph, carving, placements, nav graph, thermoclines and
//! metrics, readability included) and a few numbers are pinned by an `insta`
//! snapshot, together with the verdicts on seeds the generator rejects (for
//! recorder spacing, for the depth rating and for the Listener's patrol
//! against the objectives, P4-12). No seed of 0–199 fails readability under
//! the shipped thresholds any more (seed 49, pinned here for that until
//! P4-12, is now rejected for the depth rating).
//!
//! A deliberate change to the generator changes the snapshot: review the
//! diff (`cargo insta review`, or accept `snapshots/*.snap.new` by hand)
//! and commit the new snapshot with the change.

use std::fmt::Write as _;

use pinger_core::Seed;
use pinger_procgen::{GenConfig, GenError, GeneratedSector, generate};

/// Accepted under the shipped config.
const SEEDS: [u64; 6] = [2, 6, 7, 10, 12, 15];
/// Rejected: 19 for recorder spacing (P4-06), 1 for the depth rating, 4
/// for the patrol against the objectives (P4-12), and 3 by the threat dial
/// (Q245: no placement brings its fast exposure inside the first span).
const REJECTED: [u64; 4] = [1, 3, 4, 19];

fn on_pool(
    threads: Option<usize>,
    seed: u64,
    cfg: &GenConfig,
) -> Result<GeneratedSector, GenError> {
    match threads {
        Some(n) => rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .expect("thread pool")
            .install(|| generate(Seed(seed), 0, cfg)),
        None => generate(Seed(seed), 0, cfg),
    }
}

fn line(seed: u64, s: &GeneratedSector) -> String {
    let m = &s.metrics;
    let worst = m
        .readability
        .chambers
        .iter()
        .map(|c| c.coverage)
        .fold(f32::INFINITY, f32::min);
    format!(
        "seed {seed}: content {:016x} volume {:016x}; {} chambers, {} passages, {} open cells, \
         worst coverage {worst:.4}",
        s.content_hash(),
        s.volume_hash(),
        m.graph.chambers,
        s.graph.passages.len(),
        m.carve.open_cells,
    )
}

#[test]
fn snapshots_are_stable_across_runs_and_thread_counts() {
    let cfg = GenConfig::default();
    // The one-thread runs are slow; run the seeds side by side, each on its
    // own one-thread pool.
    let single: Vec<Result<GeneratedSector, GenError>> = std::thread::scope(|scope| {
        let handles: Vec<_> = SEEDS
            .iter()
            .chain(&REJECTED)
            .map(|&seed| {
                let cfg = &cfg;
                scope.spawn(move || on_pool(Some(1), seed, cfg))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("generation thread"))
            .collect()
    });
    let mut text = String::new();
    for (k, &seed) in SEEDS.iter().chain(&REJECTED).enumerate() {
        let default = on_pool(None, seed, &cfg);
        assert_eq!(
            single[k], default,
            "seed {seed}: one thread and the default pool differ"
        );
        match default {
            Ok(s) => {
                assert!(SEEDS.contains(&seed), "seed {seed} should be rejected");
                let again = generate(Seed(seed), 0, &cfg).expect("accepted once");
                assert_eq!(s.content_hash(), again.content_hash(), "seed {seed}");
                let _ = writeln!(text, "{}", line(seed, &s));
            }
            Err(e) => {
                assert!(REJECTED.contains(&seed), "seed {seed} rejected: {e}");
                let _ = writeln!(text, "seed {seed}: rejected: {e}");
            }
        }
    }
    insta::assert_snapshot!("sector_hashes", text);
}

#[test]
fn the_hash_sees_the_cells() {
    let cfg = GenConfig::default();
    let s = generate(Seed(2), 0, &cfg).expect("seed 2");
    let mut t = s.clone();
    assert_eq!(s.content_hash(), t.content_hash());
    let (x, y) = (t.volume.width() as i32 / 2, t.volume.height() as i32 / 2);
    let mut c = t.volume.get(x, y, 3);
    c.density = c.density.wrapping_add(1);
    t.volume.set(x, y, 3, c).expect("inside");
    assert_ne!(s.volume_hash(), t.volume_hash());
    assert_ne!(s.content_hash(), t.content_hash());
    // And the readability numbers.
    let mut u = s.clone();
    u.metrics.readability.chambers[0].clutter += 1e-3;
    assert_ne!(s.content_hash(), u.content_hash());
    assert_eq!(s.volume_hash(), u.volume_hash());
}
