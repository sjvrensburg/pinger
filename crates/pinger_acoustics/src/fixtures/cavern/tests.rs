use std::collections::VecDeque;

use pinger_core::{MaterialPalette, units::CELL_SIZE_M};

use super::*;
use crate::fdtd::{FdtdParams, WaveGrid};
use crate::gpu::GpuEmitter;
use crate::timing::WaveTiming;

const N: i32 = TestCavern::SIZE;

/// The cavern square sampled once, row-major (`y * N + x`).
fn sample() -> Vec<Cell> {
    let f = test_cavern();
    (0..N)
        .flat_map(|y| (0..N).map(move |x| CellCoord::new(x, y)))
        .map(f)
        .collect()
}

fn idx(c: CellCoord) -> usize {
    (c.0.y * N + c.0.x) as usize
}

fn is_water(cell: Cell) -> bool {
    cell.density == 0
}

/// 4-neighbour flood fill over water from `start`; `blocked` cells count as solid.
fn flood(cells: &[Cell], start: CellCoord, blocked: impl Fn(CellCoord) -> bool) -> Vec<bool> {
    let mut seen = vec![false; cells.len()];
    let mut queue = VecDeque::from([start]);
    seen[idx(start)] = true;
    while let Some(c) = queue.pop_front() {
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            let nb = CellCoord::new(c.0.x + dx, c.0.y + dy);
            let inside = (0..N).contains(&nb.0.x) && (0..N).contains(&nb.0.y);
            if inside && !seen[idx(nb)] && is_water(cells[idx(nb)]) && !blocked(nb) {
                seen[idx(nb)] = true;
                queue.push_back(nb);
            }
        }
    }
    seen
}

/// Water width across a channel at `t` along the segment `a -> b`: walk the
/// segment normal both ways in quarter-cell steps until a solid cell.
fn width_across(a: CellCoord, b: CellCoord, t: f32) -> f32 {
    let f = test_cavern();
    let (ax, ay) = (a.0.x as f32 + 0.5, a.0.y as f32 + 0.5);
    let (bx, by) = (b.0.x as f32 + 0.5, b.0.y as f32 + 0.5);
    let len = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
    let normal = (-(by - ay) / len, (bx - ax) / len);
    let q = (ax + (bx - ax) * t, ay + (by - ay) * t);
    let mut width = 0.0;
    for sign in [-1.0f32, 1.0] {
        let mut k = 0u32;
        loop {
            let d = k as f32 * 0.25;
            let c = CellCoord::new(
                (q.0 + sign * d * normal.0).floor() as i32,
                (q.1 + sign * d * normal.1).floor() as i32,
            );
            if !is_water(f(c)) {
                width += d;
                break;
            }
            k += 1;
            assert!(k < 400, "no wall found across the channel at {q:?}");
        }
    }
    width
}

/// Downsampled map, north up: `M` metal, `V` vent, `s` silt, `o` mostly
/// water, `#` mostly rock.
fn ascii_overview(cols: i32, rows: i32) -> String {
    let f = test_cavern();
    let (bw, bh) = (N / cols, N / rows);
    let mut out = String::new();
    for row in (0..rows).rev() {
        for col in 0..cols {
            let mut counts = [0usize; MaterialId::COUNT];
            let mut water = 0;
            for y in row * bh..(row + 1) * bh {
                for x in col * bw..(col + 1) * bw {
                    let cell = f(CellCoord::new(x, y));
                    if is_water(cell) {
                        water += 1;
                    } else {
                        counts[cell.material as usize] += 1;
                    }
                }
            }
            let ch = if counts[MaterialId::Metal as usize] > 0 {
                'M'
            } else if counts[MaterialId::Vent as usize] > 0 {
                'V'
            } else if counts[MaterialId::Silt as usize] * 2 > (bw * bh) as usize
                || (counts[MaterialId::Silt as usize] > 0 && water > 0)
            {
                's'
            } else if water * 2 >= (bw * bh) as usize {
                '.'
            } else {
                '#'
            };
            out.push(ch);
        }
        out.push('\n');
    }
    out
}

#[test]
fn deterministic() {
    assert_eq!(sample(), sample());
}

#[test]
fn outside_the_square_is_rock() {
    let f = test_cavern();
    let rock = Cell::solid(MaterialId::Rock);
    for i in -40..N + 40 {
        for edge in [-1, -17, N, N + 23] {
            assert_eq!(f(CellCoord::new(i, edge)), rock, "({i}, {edge})");
            assert_eq!(f(CellCoord::new(edge, i)), rock, "({edge}, {i})");
        }
    }
}

#[test]
fn features_stay_clear_of_the_sponge() {
    // A 512 window at the origin has a 24-cell sponge; keep 32 cells of rock.
    let cells = sample();
    for y in 0..N {
        for x in 0..N {
            let margin = x.min(y).min(N - 1 - x).min(N - 1 - y);
            if margin < 32 {
                assert_eq!(
                    cells[idx(CellCoord::new(x, y))],
                    Cell::solid(MaterialId::Rock)
                );
            }
        }
    }
}

#[test]
fn landmarks_are_what_they_claim() {
    let f = test_cavern();
    for (name, c) in [
        ("start", TestCavern::START),
        ("west chamber", TestCavern::WEST_CHAMBER),
        ("east chamber", TestCavern::EAST_CHAMBER),
        ("passage", TestCavern::PASSAGE),
        ("fissure pocket", TestCavern::FISSURE_POCKET),
    ] {
        assert_eq!(f(c), Cell::WATER, "{name} at {c:?}");
    }
    for c in TestCavern::FISSURE_PATH {
        assert_eq!(f(c), Cell::WATER, "fissure vertex {c:?}");
    }
    assert_eq!(f(TestCavern::WRECK), Cell::solid(MaterialId::Metal));
    assert_eq!(f(TestCavern::VENT), Cell::solid(MaterialId::Vent));
    assert_eq!(f(TestCavern::SILT_PATCH), Cell::solid(MaterialId::Silt));
    assert_eq!(f(TestCavern::PILLAR), Cell::solid(MaterialId::Rock));

    // Every material is present in a useful amount.
    let mut counts = [0usize; MaterialId::COUNT];
    for cell in sample() {
        counts[cell.material as usize] += 1;
    }
    assert!(counts[MaterialId::Water as usize] > 40_000, "{counts:?}");
    assert!(counts[MaterialId::Metal as usize] > 400, "{counts:?}");
    assert!(counts[MaterialId::Vent as usize] > 150, "{counts:?}");
    assert!(counts[MaterialId::Silt as usize] > 2_000, "{counts:?}");
}

#[test]
fn solid_features_face_open_water() {
    // Each solid landmark has water within a few cells, so pings can hit it.
    let f = test_cavern();
    for (name, c, reach) in [
        ("wreck", TestCavern::WRECK, 10),
        ("vent", TestCavern::VENT, 10),
        ("silt", TestCavern::SILT_PATCH, 24),
        ("pillar", TestCavern::PILLAR, 12),
    ] {
        let north = CellCoord::new(c.0.x, c.0.y + reach);
        assert_eq!(
            f(north),
            Cell::WATER,
            "{name}: no water {reach} cells north"
        );
    }
}

#[test]
fn all_water_is_connected_through_the_passage() {
    let cells = sample();
    let seen = flood(&cells, TestCavern::START, |_| false);
    let water = cells.iter().filter(|c| is_water(**c)).count();
    let reached = seen.iter().filter(|s| **s).count();
    let lost: Vec<_> = (0..cells.len())
        .filter(|i| is_water(cells[*i]) && !seen[*i])
        .map(|i| (i as i32 % N, i as i32 / N))
        .collect();
    assert_eq!(reached, water, "isolated water pockets {lost:?}");
    for c in [
        TestCavern::WEST_CHAMBER,
        TestCavern::EAST_CHAMBER,
        TestCavern::PASSAGE,
        TestCavern::FISSURE_POCKET,
    ] {
        assert!(seen[idx(c)], "{c:?} unreachable");
    }

    // The passage is the only link between the chambers.
    let cut_x = TestCavern::PASSAGE.0.x;
    let cut = flood(&cells, TestCavern::START, |c| c.0.x == cut_x);
    assert!(cut[idx(TestCavern::WEST_CHAMBER)]);
    assert!(cut[idx(TestCavern::FISSURE_POCKET)]);
    assert!(!cut[idx(TestCavern::EAST_CHAMBER)]);
}

#[test]
fn fissure_width_is_tick_sized() {
    // At least 2 Tick wavelengths (6 cells), below 2 Sweep wavelengths (8 cells).
    let path = TestCavern::FISSURE_PATH;
    let mut widths = Vec::new();
    for (i, seg) in path.windows(2).enumerate() {
        // The first segment starts inside the west chamber: sample its far part.
        let ts: &[f32] = if i == 0 {
            &[0.6, 0.8]
        } else {
            &[0.3, 0.5, 0.7]
        };
        for &t in ts {
            widths.push(width_across(seg[0], seg[1], t));
        }
    }
    for w in &widths {
        assert!((11.0..=14.0).contains(w), "fissure widths {widths:?}");
    }
    let nominal = TestCavern::FISSURE_WIDTH_CELLS;
    assert!((12.0..16.0).contains(&nominal));
}

#[test]
fn passage_width_is_as_documented() {
    let w = width_across(
        CellCoord::new(PASSAGE_PATH[0].0, PASSAGE_PATH[0].1),
        TestCavern::PASSAGE,
        0.6,
    );
    let nominal = TestCavern::PASSAGE_WIDTH_CELLS;
    assert!((w - nominal).abs() <= 2.0, "passage width {w}");
}

#[test]
fn overview_shows_every_feature() {
    let map = ascii_overview(64, 32);
    for ch in ['M', 'V', 's', '.', '#'] {
        assert!(map.contains(ch), "no {ch:?} in\n{map}");
    }
}

/// `cargo test -p pinger_acoustics test_cavern_dump -- --ignored --nocapture`
#[test]
#[ignore = "prints the map for eyeballing"]
fn test_cavern_dump() {
    println!("{}", ascii_overview(64, 32));
    println!("{}", ascii_overview(128, 64));
}

/// Ricker wavelet sample (zero-mean source).
fn ricker(t: f32, fp: f32, delay: f32) -> f32 {
    let a = (std::f32::consts::PI * fp * (t - delay)).powi(2);
    (1.0 - 2.0 * a) * (-a).exp()
}

#[test]
fn smoke_pulse_in_the_west_chamber_stays_bounded() {
    let timing = WaveTiming::default();
    let mut grid = WaveGrid::with_world(
        N as u32,
        TestCavern::WINDOW_ORIGIN,
        &MaterialPalette::default(),
        FdtdParams::default(),
        &test_cavern(),
    );
    // A Tick-sized pulse (8-cell wavelength) at the start position.
    let fp = timing.courant / 8.0;
    let delay = 1.5 / fp;
    let duration = (2.0 * delay).ceil() as u32;
    let pos = TestCavern::START.center();
    // Probe 40 cells east, in the west chamber's open water.
    let probe = CellCoord::new(TestCavern::START.0.x + 40, TestCavern::START.0.y);
    assert_eq!(test_cavern()(probe), Cell::WATER);

    let steps = 300;
    let mut peak = 0.0f32;
    for t in 0..steps {
        let em = if t < duration {
            vec![GpuEmitter {
                pos,
                amplitude: ricker(t as f32, fp, delay),
                radius: 1.5 * CELL_SIZE_M,
            }]
        } else {
            vec![]
        };
        grid.step(&timing, &em);
        if t == duration {
            peak = grid.max_abs();
        }
    }
    assert!(peak > 0.0);
    assert!(grid.p().iter().all(|v| v.is_finite()));
    assert!(
        grid.max_abs() <= 2.0 * peak,
        "field grew: {} vs {peak}",
        grid.max_abs()
    );
    // Walls hold zero pressure; the pulse reached the probe.
    for (p, cell) in grid.p().iter().zip(grid.material()) {
        if !is_water(*cell) {
            assert_eq!(*p, 0.0);
        }
    }
    assert!(grid.envelope_at(probe) > 0.01 * peak);
}
