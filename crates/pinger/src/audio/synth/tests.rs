use super::*;

const RATES: [u32; 3] = [44_100, 48_000, 96_000];

#[test]
fn every_sound_is_finite_audible_and_normalised() {
    for sr in RATES {
        for s in Sound::ALL {
            let buf = s.synthesize(sr);
            assert!(!buf.is_empty(), "{} empty", s.name());
            assert!(buf.iter().all(|x| x.is_finite()), "{} not finite", s.name());
            let peak = buf.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
            assert!((peak - PEAK).abs() < 1e-4, "{} peak {peak}", s.name());
            let rms = (buf.iter().map(|x| x * x).sum::<f32>() / buf.len() as f32).sqrt();
            assert!(rms > 0.01, "{} rms {rms} at {sr}", s.name());
        }
    }
}

#[test]
fn durations_follow_the_sample_rate() {
    for s in Sound::ALL {
        let a = s.synthesize(48_000).len() as f32 / 48_000.0;
        let b = s.synthesize(96_000).len() as f32 / 96_000.0;
        assert!((a - b).abs() < 1e-3, "{}: {a} s vs {b} s", s.name());
    }
}

#[test]
fn synthesis_is_deterministic() {
    for s in Sound::ALL {
        assert_eq!(s.synthesize(48_000), s.synthesize(48_000), "{}", s.name());
    }
}

#[test]
fn loops_are_seamless() {
    // The wrap-around step must look like any other step of the buffer.
    for s in Sound::ALL.into_iter().filter(|s| s.loops()) {
        let buf = s.synthesize(48_000);
        let max_step = buf
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        let wrap = (buf[0] - buf[buf.len() - 1]).abs();
        assert!(
            wrap <= max_step * 1.5 + 1e-4,
            "{}: wrap step {wrap} vs largest step {max_step}",
            s.name()
        );
    }
}

#[test]
fn one_shots_start_and_end_quietly() {
    for s in Sound::ALL.into_iter().filter(|s| !s.loops()) {
        let buf = s.synthesize(48_000);
        let end = buf[buf.len() - 1].abs();
        assert!(end < 0.05 * PEAK, "{} ends at {end}", s.name());
    }
}

#[test]
fn every_signature_maps_to_a_sound() {
    use crate::perception::hearing::signature_id;
    use pinger_core::{EmissionKind, PingKind};
    let mapped = [
        (EmissionKind::Scrubber, Sound::ScrubberHum),
        (EmissionKind::Thrusters, Sound::ThrusterHum),
        (EmissionKind::Cavitation, Sound::Cavitation),
        (EmissionKind::Pump, Sound::PumpLoop),
        (EmissionKind::VentHiss, Sound::VentHiss),
        (EmissionKind::Flood, Sound::FloodRush),
        (EmissionKind::Manipulator, Sound::ManipulatorWhine),
        (EmissionKind::HullCreak, Sound::HullCreak),
        (EmissionKind::Impact, Sound::ImpactThud),
        (EmissionKind::Ping(PingKind::Tick), Sound::PingTick),
        (EmissionKind::Ping(PingKind::Sweep), Sound::PingSweep),
        (EmissionKind::LatcherScrape, Sound::LatcherScrape),
        (EmissionKind::ListenerPresence, Sound::ListenerPresence),
        (EmissionKind::ClatterClick, Sound::ClatterClick),
        (EmissionKind::ClatterLaunch, Sound::ClatterLaunch),
        (EmissionKind::ChattererClick, Sound::ChattererClick),
        (EmissionKind::ListenerKill, Sound::ListenerKill),
        (EmissionKind::ListenerWarning, Sound::ListenerWarning),
        (EmissionKind::AirDrone, Sound::AirDrone),
        (EmissionKind::SiltbackRush, Sound::SiltbackRush),
    ];
    for (kind, sound) in mapped {
        assert_eq!(Sound::for_signature(signature_id(kind)), Some(sound));
        // Continuous sources loop; impulses do not.
        assert_eq!(sound.loops(), kind.is_continuous(), "{}", sound.name());
        // The sub's own sounds play in the hull, the world's outside.
        let own = !kind.is_foreign();
        assert_eq!(sound.bus() == BusKind::Hull, own, "{}", sound.name());
    }
    assert_eq!(Sound::for_signature("no.such.signature"), None);
}

#[test]
fn names_are_unique() {
    let mut names: Vec<_> = Sound::ALL.iter().map(|s| s.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Sound::ALL.len());
}

// ---------------------------------------------------------------------------
// The signature sheet (P5-05): bands and cadence, measured
// ---------------------------------------------------------------------------

/// In-place radix-2 FFT of `re` + i·`im` (length a power of two).
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f64::consts::TAU / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (ang * k as f64).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// Welch power spectrum of `buf`: Hann-windowed 8192-point frames, half
/// overlap (a short buffer is one zero-padded frame). Bin `k` is
/// `k · sr / 8192` Hz.
fn power_spectrum(buf: &[f32]) -> Vec<f64> {
    const N: usize = 8192;
    let mut power = vec![0.0_f64; N / 2];
    let mut start = 0;
    loop {
        let mut re = vec![0.0_f64; N];
        let mut im = vec![0.0_f64; N];
        for (k, x) in buf.iter().skip(start).take(N).enumerate() {
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * k as f64 / N as f64).cos();
            re[k] = f64::from(*x) * w;
        }
        fft(&mut re, &mut im);
        for (k, p) in power.iter_mut().enumerate() {
            *p += re[k] * re[k] + im[k] * im[k];
        }
        start += N / 2;
        if start + N > buf.len() {
            break;
        }
    }
    power
}

/// The share of `buf`'s power above `hz`.
fn power_fraction_above(buf: &[f32], sr: u32, hz: f64) -> f64 {
    let power = power_spectrum(buf);
    let bin = f64::from(sr) / (2 * power.len()) as f64;
    let total: f64 = power.iter().skip(1).sum();
    let above: f64 = power
        .iter()
        .enumerate()
        .filter(|(k, _)| *k as f64 * bin > hz)
        .map(|(_, p)| p)
        .sum();
    above / total
}

/// Spectral centroid, Hz: the power-weighted mean frequency of
/// [`power_spectrum`].
fn spectral_centroid(buf: &[f32], sr: u32) -> f64 {
    let power = power_spectrum(buf);
    let bin = f64::from(sr) / (2 * power.len()) as f64;
    let total: f64 = power.iter().skip(1).sum();
    let weighted: f64 = power
        .iter()
        .enumerate()
        .skip(1)
        .map(|(k, p)| k as f64 * bin * p)
        .sum();
    weighted / total
}

#[test]
fn fft_centroid_of_a_sine_is_its_frequency() {
    let sr = 48_000;
    let buf: Vec<f32> = (0..48_000)
        .map(|i| (TAU * 1000.0 * i as f32 / sr as f32).sin())
        .collect();
    let c = spectral_centroid(&buf, sr);
    assert!((c - 1000.0).abs() < 10.0, "centroid {c}");
}

#[test]
fn every_sound_sits_in_its_sheet_band() {
    for sr in [44_100, 48_000] {
        for s in Sound::ALL {
            let c = spectral_centroid(&s.synthesize(sr), sr) as f32;
            let (lo, hi) = s.sheet_band_hz();
            assert!(
                (lo..=hi).contains(&c),
                "{}: centroid {c:.0} Hz outside the sheet's {lo}–{hi} Hz at {sr} Hz",
                s.name()
            );
        }
    }
}

#[test]
fn sheet_bands_agree_with_the_simulation_bands() {
    use crate::perception::hearing::signature_id;
    use pinger_core::{Band, EmissionKind, PingKind};
    use pinger_vessel::NoiseTuning;
    let n = NoiseTuning::default();
    let chatterer = crate::ai::ChattererTuning::default();
    // Vessel sounds: their bands in the noise model; creatures and charges:
    // `creatures.ron` / `clatter.ron`.
    let kinds = [
        (EmissionKind::Scrubber, n.scrubber.band),
        (EmissionKind::Thrusters, n.thrusters.band),
        (EmissionKind::Cavitation, n.cavitation_band),
        (EmissionKind::Pump, n.pump.band),
        (EmissionKind::VentHiss, n.blow.band),
        (EmissionKind::Flood, n.flood.band),
        (EmissionKind::Manipulator, n.manipulator.band),
        (EmissionKind::HullCreak, n.creak.band),
        (EmissionKind::Impact, n.impact.band),
        (EmissionKind::Ping(PingKind::Tick), n.ping_tick.band),
        (EmissionKind::Ping(PingKind::Sweep), n.ping_sweep.band),
        (EmissionKind::LatcherScrape, Band::Mid),
        (EmissionKind::ListenerPresence, Band::Low),
        (EmissionKind::ClatterClick, Band::High),
        (EmissionKind::ClatterLaunch, Band::Low),
        (EmissionKind::ChattererClick, chatterer.click.band),
        (EmissionKind::ListenerKill, chatterer.kill.band),
        (EmissionKind::ListenerWarning, Band::Low),
        (
            EmissionKind::SiltbackRush,
            crate::ai::SiltbackTuning::default().rush_band,
        ),
        (
            EmissionKind::AirDrone,
            crate::recorders::RecorderTuning::default().drone.motor.band,
        ),
    ];
    for (kind, band) in kinds {
        let sound = Sound::for_signature(signature_id(kind)).expect("mapped");
        let (lo, hi) = sound.sheet_band_hz();
        let (blo, bhi) = band_range_hz(band);
        assert!(
            lo >= blo && hi <= bhi,
            "{}: sheet band {lo}–{hi} Hz not inside {band:?} ({blo}–{bhi} Hz)",
            sound.name()
        );
    }
}

/// Onset times, seconds, of the knocks in `buf`: the envelope below 300 Hz
/// crossing half its maximum, at least 0.1 s apart.
fn low_onsets(buf: &[f32], sr: u32) -> Vec<f32> {
    let srf = sr as f32;
    let mut lp = Biquad::lowpass(300.0, 0.7, srf).then(Biquad::lowpass(300.0, 0.7, srf));
    let mut env = OnePole::lowpass(40.0, srf);
    // Two passes so the filters start in their steady state (it loops).
    let mut e = Vec::with_capacity(buf.len());
    for pass in 0..2 {
        for x in buf {
            let v = env.process(lp.process(*x).abs());
            if pass == 1 {
                e.push(v);
            }
        }
    }
    let max = e.iter().fold(0.0_f32, |m, v| m.max(*v));
    let refractory = (0.1 * srf) as usize;
    let mut onsets = Vec::new();
    let mut last: Option<usize> = None;
    for i in 1..e.len() {
        if e[i] >= 0.5 * max && e[i - 1] < 0.5 * max && last.is_none_or(|l| i - l > refractory) {
            onsets.push(i as f32 / srf);
            last = Some(i);
        }
    }
    onsets
}

#[test]
fn the_latcher_knocks_in_the_sheets_double_cadence() {
    let sr = 48_000;
    let buf = Sound::LatcherScrape.synthesize(sr);
    let len_s = buf.len() as f32 / sr as f32;
    let cycles = (len_s / LATCHER_TICK_CYCLE_S).round() as usize;
    let onsets = low_onsets(&buf, sr);
    assert_eq!(onsets.len(), 2 * cycles, "onsets {onsets:?}");
    // Gaps alternate short (within the pair) and long (to the next pair).
    for (k, w) in onsets.windows(2).enumerate() {
        let gap = w[1] - w[0];
        let want = if k % 2 == 0 {
            LATCHER_TICK_GAP_S
        } else {
            LATCHER_TICK_CYCLE_S - LATCHER_TICK_GAP_S
        };
        assert!((gap - want).abs() < 0.02, "gap {k}: {gap} s, want {want} s");
    }
}

#[test]
fn the_listener_has_no_onsets_and_the_latcher_scrapes_irregularly() {
    let sr = 48_000;
    // Listener: no onsets, so no broadband energy: (almost) nothing above
    // 150 Hz, where any click or knock would show.
    let buf = Sound::ListenerPresence.synthesize(sr);
    let above = power_fraction_above(&buf, sr, 150.0);
    assert!(
        above < 0.01,
        "listener has {above} of its power above 150 Hz"
    );
    // The Latcher's knocks and scrape are all broadband events.
    let above = power_fraction_above(&Sound::LatcherScrape.synthesize(sr), sr, 150.0);
    assert!(above > 0.5, "latcher has only {above} above 150 Hz");
    // Latcher: the scrape strokes (the band above 700 Hz) vary in length.
    let srf = sr as f32;
    let buf = Sound::LatcherScrape.synthesize(sr);
    let mut bp = Biquad::bandpass(1600.0, 0.7, srf).then(Biquad::bandpass(1600.0, 0.7, srf));
    let mut env = OnePole::lowpass(15.0, srf);
    let e: Vec<f32> = buf
        .iter()
        .map(|x| env.process(bp.process(*x).abs()))
        .collect();
    let max = e.iter().fold(0.0_f32, |m, v| m.max(*v));
    let mut runs = Vec::new();
    let mut run = 0usize;
    for v in &e {
        if *v > 0.2 * max {
            run += 1;
        } else if run > 0 {
            runs.push(run as f32 / srf);
            run = 0;
        }
    }
    let runs: Vec<f32> = runs.into_iter().filter(|r| *r > 0.1).collect();
    assert!(runs.len() >= 5, "strokes {runs:?}");
    let (min, max) = runs
        .iter()
        .fold((f32::MAX, 0.0_f32), |(a, b), r| (a.min(*r), b.max(*r)));
    assert!(max > 1.4 * min, "strokes too regular: {runs:?}");
}

/// The Siltback's pour holds its level, where the Listener's presence, in the
/// same band, breathes: the rhythm tells them apart (the sheet's fourth
/// column).
#[test]
fn the_siltback_pours_steadily_and_the_listener_breathes() {
    let sr = 48_000;
    let range = |sound: Sound| {
        let levels: Vec<f32> = sound
            .synthesize(sr)
            .chunks_exact(sr as usize / 4)
            .map(|w| (w.iter().map(|x| x * x).sum::<f32>() / w.len() as f32).sqrt())
            .collect();
        let hi = levels.iter().copied().fold(0.0, f32::max);
        hi / levels.iter().copied().fold(f32::MAX, f32::min)
    };
    let (pour, breath) = (range(Sound::SiltbackRush), range(Sound::ListenerPresence));
    assert!(pour < 1.5, "the pour swells {pour}-fold");
    assert!(breath > 1.5 * pour, "{breath} against {pour}");
}
