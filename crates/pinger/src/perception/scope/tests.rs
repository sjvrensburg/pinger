use super::*;
use crate::crt::mapping::tone;

const N: u32 = 64;
const ORIGIN: CellCoord = CellCoord::new(-20, 37);

fn dark() -> Vec<PhosphorTexel> {
    vec![PhosphorTexel::DARK; (N * N) as usize]
}

/// Window-relative cell `(dx, dy)` (`dy` grows north).
fn at(dx: i32, dy: i32) -> CellCoord {
    CellCoord::new(ORIGIN.0.x + dx, ORIGIN.0.y + dy)
}

fn set_green(t: &mut [PhosphorTexel], c: CellCoord, v: f32) {
    t[c.toroidal_index(N)].green = v;
}

fn tuning(size: u32, orientation: ScopeOrientation) -> ScopeTuning {
    ScopeTuning {
        size,
        orientation,
        quantisation: ScopeQuantisation::Linear,
        saturation: 1.0,
    }
}

/// The window centre (a lattice point), world cells.
fn centre() -> IVec2 {
    ORIGIN.0 + IVec2::splat(N as i32 / 2)
}

/// Looking from the window centre, `N` cells across (the disc touches the
/// window's sides), with the focus `heading` (no focus for `None`).
fn build(t: &[PhosphorTexel], heading: Option<Vec2>, tuning: &ScopeTuning) -> ScopeObservation {
    let focus = heading.map(|heading| WaveFocus {
        pos: centre().as_vec2(),
        heading,
        depth: 0.0,
    });
    let g = ScopeGeometry::new(focus.as_ref(), ORIGIN, N, N as f32, tuning.orientation);
    ScopeObservation::from_texels(9, N, ORIGIN, t, g, tuning)
}

/// Deterministic pseudo-random texels (LCG; no RNG crate needed).
fn noise() -> Vec<PhosphorTexel> {
    let mut s = 0x2545_f491_u32;
    let mut next = move || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 8) as f32 / (1 << 24) as f32
    };
    (0..N * N)
        .map(|_| PhosphorTexel {
            green: next() * 1.2,
            amber: next() * 0.3,
            ..PhosphorTexel::DARK
        })
        .collect()
}

#[test]
fn max_pool_keeps_a_one_cell_wall() {
    // A wall one cell thick along x = 30, and a single bright cell.
    let mut t = dark();
    for dy in 0..N as i32 {
        set_green(&mut t, at(30, dy), 0.8);
    }
    set_green(&mut t, at(40, 26), 0.3);
    let obs = build(&t, None, &tuning(16, ScopeOrientation::NorthUp));
    assert_eq!(obs.size, 16);
    assert_eq!(obs.green.len(), 256);
    for y in 0..16 {
        for x in 0..16 {
            let want = if x == 30 / 4 {
                204 // round(0.8 * 255)
            } else if (x, y) == (40 / 4, (63 - 26) / 4) {
                77 // round(0.3 * 255)
            } else {
                0
            };
            assert_eq!(obs.green_at(x, y), Some(want), "pixel ({x}, {y})");
        }
    }
    assert!(obs.amber.iter().all(|&a| a == 0));

    // Downsampling by a non-integer factor, and upsampling, keep it too.
    for size in [48, 21, 100] {
        let obs = build(&t, None, &tuning(size, ScopeOrientation::NorthUp));
        for y in 0..size {
            let lit = (0..size)
                .filter(|&x| obs.green_at(x, y) == Some(204))
                .count();
            assert!(lit >= 1, "size {size}: row {y} lost the wall");
        }
    }
}

#[test]
fn north_up_puts_north_at_the_top_and_east_at_the_right() {
    let mut t = dark();
    set_green(&mut t, at(32, 62), 1.0); // far north, centre column
    set_green(&mut t, at(61, 32), 0.5); // far east, centre row
    let obs = build(&t, Some(Vec2::X), &tuning(16, ScopeOrientation::NorthUp));
    // The heading is ignored north-up.
    assert_eq!(obs.up(), Vec2::Y);
    assert_eq!(obs.up_deg(), 0.0);
    assert_eq!(obs.green_at(8, 0), Some(255));
    assert_eq!(obs.green_at(15, 7), Some(128));
    assert_eq!(obs.pixel_of(at(32, 62)), Some(UVec2::new(8, 0)));
    assert_eq!(obs.pixel_of(at(61, 32)), Some(UVec2::new(15, 7)));
    assert_eq!(obs.pixel_of(at(0, 0)), Some(UVec2::new(0, 15)));
    assert_eq!(obs.pixel_of(at(-1, 0)), None);
    assert_eq!(obs.metres_per_px(), 4.0);
}

#[test]
fn heading_up_east_puts_east_at_the_top() {
    let mut t = dark();
    set_green(&mut t, at(61, 32), 0.5); // far east
    let obs = build(&t, Some(Vec2::X), &tuning(16, ScopeOrientation::HeadingUp));
    assert_eq!(obs.up(), Vec2::X);
    assert_eq!(obs.up_deg(), 90.0);
    // East is at the top (the cell is on the centre row, so just left of the middle column).
    let p = obs.pixel_of(at(61, 32)).expect("on the image");
    assert_eq!(p.y, 0, "east must be at the top: {p}");
    assert_eq!(obs.green_at(p.x, p.y), Some(128));
    // North is now on the left.
    let north = obs.pixel_of(at(32, 62)).expect("on the image");
    assert_eq!(north.x, 0);
}

/// Headings at multiples of 90° give exact permutations of the north-up image.
#[test]
fn heading_up_rotations_are_exact_for_right_angles() {
    let t = noise();
    let s = 16u32;
    let north = build(&t, None, &tuning(s, ScopeOrientation::NorthUp));
    let up = |h: Vec2| build(&t, Some(h), &tuning(s, ScopeOrientation::HeadingUp));
    assert_eq!(up(Vec2::Y).green, north.green, "heading north = north-up");
    assert_eq!(up(Vec2::new(0.0, 3.0)).green, north.green);
    // No heading, or a degenerate one, falls back to north.
    assert_eq!(
        build(&t, None, &tuning(s, ScopeOrientation::HeadingUp)).green,
        north.green
    );
    assert_eq!(up(Vec2::ZERO).green, north.green);
    assert_eq!(up(Vec2::NAN).green, north.green);

    let east = up(Vec2::X);
    let south = up(Vec2::new(0.0, -2.0));
    let west = up(Vec2::new(-0.5, 0.0));
    assert_eq!(south.up_deg(), 180.0);
    assert_eq!(west.up_deg(), 270.0);
    let m = s - 1;
    for y in 0..s {
        for x in 0..s {
            for (obs, (nx, ny)) in [
                (&east, (m - y, x)),
                (&south, (m - x, m - y)),
                (&west, (y, m - x)),
            ] {
                assert_eq!(obs.green_at(x, y), north.green_at(nx, ny), "({x}, {y})");
                assert_eq!(obs.amber_at(x, y), north.amber_at(nx, ny), "({x}, {y})");
            }
        }
    }
}

#[test]
fn heading_up_at_an_angle_turns_about_the_window_centre() {
    // A lit window: the corners of a 45° image fall outside it and stay dark.
    let mut t = dark();
    for texel in &mut t {
        texel.green = 1.0;
    }
    let obs = build(
        &t,
        Some(Vec2::ONE),
        &tuning(16, ScopeOrientation::HeadingUp),
    );
    assert!((obs.up_deg() - 45.0).abs() < 1e-4);
    for (x, y) in [(0, 0), (15, 0), (0, 15), (15, 15)] {
        assert_eq!(obs.green_at(x, y), Some(0), "corner ({x}, {y})");
    }
    for (x, y) in [(7, 7), (8, 0), (0, 8), (15, 7)] {
        assert_eq!(obs.green_at(x, y), Some(255), "({x}, {y})");
    }
    // The window centre stays at the image centre.
    let mut t = dark();
    set_green(&mut t, at(32, 32), 1.0);
    let obs = build(
        &t,
        Some(Vec2::new(0.3, 0.7)),
        &tuning(16, ScopeOrientation::HeadingUp),
    );
    assert_eq!(obs.pixel_of(at(32, 32)), Some(UVec2::new(8, 7)));
    assert_eq!(obs.green_at(8, 7), Some(255));
}

#[test]
fn quantisation_edges() {
    // Saturation 255 makes the thresholds the half-integers exactly.
    let q = Quantiser::new(255.0, 1.0);
    for (v, want) in [
        (0.0, 0),
        (-0.0, 0),
        (-5.0, 0),
        (f32::NAN, 0),
        (f32::NEG_INFINITY, 0),
        (0.499, 0),
        (0.5, 1),
        (1.0, 1),
        (1.5, 2),
        (127.49, 127),
        (127.5, 128),
        (254.49, 254),
        (254.5, 255),
        (255.0, 255),
        (1e30, 255),
        (f32::INFINITY, 255),
    ] {
        assert_eq!(q.quantise(v), want, "v = {v}");
    }
    // Linear at the default saturation 1: round(255 v).
    let q = Quantiser::new(1.0, 1.0);
    assert_eq!(q.quantise(0.05), 13);
    assert_eq!(q.quantise(1.0), 255);
    assert_eq!(q.quantise(1.8), 255);
    assert_eq!(q.quantise(1.0 / 255.0), 1);
    // Gamma 2: q / 255 = sqrt(v / saturation).
    let g = Quantiser::new(1.0, 2.0);
    assert_eq!(g.quantise(0.2501), 128);
    assert_eq!(g.quantise(0.2499), 127);
    assert_eq!(g.quantise(1.0), 255);
    assert_eq!(g.quantise(0.0), 0);
    assert!(g.quantise(0.01) > Quantiser::new(1.0, 1.0).quantise(0.01));
    // Monotonic.
    let mut last = 0;
    for i in 0..=2000 {
        let b = g.quantise(i as f32 / 1000.0);
        assert!(b >= last);
        last = b;
    }
    // The tunable carries the curve into the observation.
    let mut t = dark();
    set_green(&mut t, at(10, 10), 0.25);
    let tuned = ScopeTuning {
        size: N,
        quantisation: ScopeQuantisation::Gamma(2.0),
        saturation: 1.0,
        ..Default::default()
    };
    let obs = build(&t, None, &tuned);
    let p = obs.pixel_of(at(10, 10)).expect("on the image");
    assert!(
        obs.green_at(p.x, p.y)
            .is_some_and(|b| (127..=128).contains(&b))
    );
    assert_eq!(obs.gamma, 2.0);
}

/// Hidden state (a strike's brightness, an echo not revealed yet, the
/// first-arrival bookkeeping) never reaches the observation: only the shown
/// `green` and `amber` do.
#[test]
fn hidden_phosphor_state_is_not_observed() {
    let shown = noise();
    let mut hidden = shown.clone();
    for (i, texel) in hidden.iter_mut().enumerate() {
        texel.peak = 5.0 + i as f32;
        texel.age = -0.25;
        texel.arm_peak = 7.0;
        texel.ping = 3;
        texel.quiet_m = 2.0;
        texel.locked = 1;
    }
    let tuned = tuning(16, ScopeOrientation::NorthUp);
    assert_eq!(build(&shown, None, &tuned), build(&hidden, None, &tuned));
}

/// The observation shows the PPI disc around the (rounded) focus and nothing
/// beyond it: an agent never sees further than the human scope.
#[test]
fn only_the_ppi_disc_is_observed() {
    let mut lit = dark();
    for texel in &mut lit {
        texel.green = 1.0;
    }
    let tuned = tuning(16, ScopeOrientation::NorthUp);
    let obs = build(&lit, None, &tuned);
    for (x, y) in [(0, 0), (15, 0), (0, 15), (15, 15)] {
        assert_eq!(
            obs.green_at(x, y),
            Some(0),
            "corner ({x}, {y}) is off the disc"
        );
    }
    for (x, y) in [(7, 7), (8, 0), (0, 8), (15, 7), (7, 15)] {
        assert_eq!(obs.green_at(x, y), Some(255), "({x}, {y})");
    }

    // A narrower view (`view_cells` 24) around a focus off the window centre.
    let mut t = dark();
    let focus = WaveFocus {
        pos: Vec2::new(ORIGIN.0.x as f32 + 20.4, ORIGIN.0.y as f32 + 40.6),
        heading: Vec2::X,
        depth: 0.0,
    };
    set_green(&mut t, at(25, 41), 0.5); // 5 cells east of the focus: inside
    set_green(&mut t, at(20, 54), 1.0); // 13 cells north: outside the 12-cell radius
    let g = ScopeGeometry::new(Some(&focus), ORIGIN, N, 24.0, ScopeOrientation::NorthUp);
    assert_eq!(
        g.centre,
        ORIGIN.0 + IVec2::new(20, 41),
        "rounded to a cell corner"
    );
    let obs =
        ScopeObservation::from_texels(1, N, ORIGIN, &t, g, &tuning(24, ScopeOrientation::NorthUp));
    assert_eq!(obs.metres_per_px(), 1.0);
    let inside = obs.pixel_of(at(25, 41)).expect("on the image");
    assert_eq!(obs.green_at(inside.x, inside.y), Some(128));
    assert_eq!(obs.green.iter().filter(|&&q| q > 0).count(), 1);
    assert_eq!(obs.pixel_of(at(20, 54)), None);
}

fn obs_2x2(saturation: f32) -> ScopeObservation {
    ScopeObservation {
        tick: 1,
        size: 2,
        orientation: ScopeOrientation::NorthUp,
        geometry: ScopeGeometry {
            centre: centre(),
            span_cells: 64.0,
            up: Vec2::Y,
        },
        saturation,
        gamma: 1.0,
        green: vec![0, 255, 0, 255],
        amber: vec![0, 0, 255, 255],
        contact: Vec::new(),
        passive: Vec::new(),
    }
}

#[test]
fn raster_is_the_clean_crt_image() {
    let crt = CrtTuning::default();
    let obs = obs_2x2(1.0);
    let rgb = obs.raster_rgb(&crt);
    let px = |rgb: &[u8], i: usize| [rgb[3 * i], rgb[3 * i + 1], rgb[3 * i + 2]];
    let pal = crate::palette::Palette::default();
    let (screen, caution, face) = (
        LinearRgba::from(pal.screen.color()),
        LinearRgba::from(pal.caution.color()),
        LinearRgba::from(pal.screen_face.color()),
    );
    // Unlit: the navy glass (Q270).
    assert_eq!(px(&rgb, 0), [0x07, 0x16, 0x20]);
    // Byte 255 at saturation 1 is persistence 1: the CRT tone of 1, in the
    // screen colour, over the glass.
    let b = tone(1.0, crt.green_gain);
    let want = Srgba::from(screen * b + face).to_u8_array_no_alpha();
    assert_eq!(px(&rgb, 1), want);
    let b = tone(1.0, crt.amber_gain);
    let want = Srgba::from(caution * b + face).to_u8_array_no_alpha();
    assert_eq!(px(&rgb, 2), want);
    // At a high saturation byte 255 is the full palette colour over the glass.
    let full = obs_2x2(100.0).raster_rgb(&crt);
    assert_eq!(
        px(&full, 1),
        Srgba::from(screen + face).to_u8_array_no_alpha()
    );
    assert_eq!(
        px(&full, 2),
        Srgba::from(caution + face).to_u8_array_no_alpha()
    );
    // Green and amber add in linear light and clip.
    assert_eq!(px(&full, 3)[0], 255);
    assert_eq!(px(&full, 3)[1], 255);

    // The PNG decodes to the raster.
    let png = obs.to_png(&crt).expect("png");
    let img = image::load_from_memory(&png).expect("decode").to_rgb8();
    assert_eq!(img.dimensions(), (2, 2));
    assert_eq!(img.into_raw(), rgb);

    // The wire frame carries it.
    let frame = obs.to_frame(Some(&crt)).expect("frame");
    assert_eq!(frame.png.as_deref(), Some(png.as_slice()));
    assert_eq!(frame.green, obs.green);
    assert!(frame.is_consistent());
    assert_eq!(frame.metres_per_px, 32.0);
    assert_eq!(frame.up_deg, 0.0);
    assert!(obs.to_frame(None).expect("frame").png.is_none());
}

#[test]
fn tuning_validation() {
    assert_eq!(ScopeTuning::default().validate(), Ok(()));
    let bad = [
        ScopeTuning {
            size: 0,
            ..Default::default()
        },
        ScopeTuning {
            size: MAX_SCOPE_SIZE + 1,
            ..Default::default()
        },
        ScopeTuning {
            saturation: f32::NAN,
            ..Default::default()
        },
        ScopeTuning {
            quantisation: ScopeQuantisation::Gamma(0.0),
            ..Default::default()
        },
        ScopeTuning {
            quantisation: ScopeQuantisation::Gamma(f32::INFINITY),
            ..Default::default()
        },
    ];
    for t in bad {
        assert!(t.validate().is_err(), "{t:?}");
    }
}
