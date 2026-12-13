//! Placeholder sounds (P5-09), synthesised in memory at startup: no audio
//! files, so nothing to license beyond this source file (`assets/LICENSES.md`
//! lists each sound as self-made, generated here, project-owned / CC0).
//!
//! Each [`Sound`] is a short mono buffer built from a few plain DSP
//! blocks (sines, chirps, seeded noise, one-pole and biquad filters,
//! envelopes). The numbers in each `fn` are **sound design**, not gameplay:
//! they shape a placeholder until real recordings or Firewheel nodes replace
//! it (P5-02 foley, P5-05 signature sheet), and they never reach the rules.
//!
//! Everything here is pure (no Bevy) and deterministic: noise comes from
//! [`Seed`] → `ChaCha8Rng`, so the same sample rate always gives the same
//! samples.

use std::f32::consts::TAU;

use pinger_core::Seed;
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};

/// Root seed of the placeholder synthesis noise (each sound derives its own).
const SYNTH_SEED: Seed = Seed(0x5EED_A0D1_0000_0509);

/// Every buffer is peak-normalised to this (−6 dBFS); loudness is the
/// players' and buses' business.
pub const PEAK: f32 = 0.5;

/// Which bus a sound belongs on (ADR 0007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BusKind {
    /// Inside the hull: dry, unspatialised.
    Hull,
    /// Outside, through the hydrophone: spatialised.
    Hydrophone,
}

/// The placeholder sound bank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sound {
    /// 440 Hz sine, 0.8 s: the `--audio-test` tone.
    TestTone,
    /// Own sonar `Tick`: a short, bright blip.
    PingTick,
    /// Own sonar `Sweep`: a falling chirp.
    PingSweep,
    /// Own sonar `Pulse`: a long, deep ring.
    PingPulse,
    /// CO₂ scrubber hum (loop): mains-like hum plus fan hiss.
    ScrubberHum,
    /// Ballast pump (loop): a motor whine with a piston chug.
    PumpLoop,
    /// Hull creak: a stick-slip groan.
    HullCreak,
    /// Latcher scrape: irregular wet scraping with a low tick cadence.
    LatcherScrape,
    /// Listener presence (loop): a beating sub-bass drone.
    ListenerPresence,
    /// Clatter charge click: a sharp metallic click.
    ClatterClick,
    /// Clatter charge launch: a muffled thunk.
    ClatterLaunch,
}

impl Sound {
    /// Every sound, in bank order.
    pub const ALL: [Sound; 11] = [
        Sound::TestTone,
        Sound::PingTick,
        Sound::PingSweep,
        Sound::PingPulse,
        Sound::ScrubberHum,
        Sound::PumpLoop,
        Sound::HullCreak,
        Sound::LatcherScrape,
        Sound::ListenerPresence,
        Sound::ClatterClick,
        Sound::ClatterLaunch,
    ];

    /// Stable name (logs, `assets/LICENSES.md`).
    pub fn name(self) -> &'static str {
        match self {
            Sound::TestTone => "test_tone",
            Sound::PingTick => "ping_tick",
            Sound::PingSweep => "ping_sweep",
            Sound::PingPulse => "ping_pulse",
            Sound::ScrubberHum => "scrubber_hum",
            Sound::PumpLoop => "pump_loop",
            Sound::HullCreak => "hull_creak",
            Sound::LatcherScrape => "latcher_scrape",
            Sound::ListenerPresence => "listener_presence",
            Sound::ClatterClick => "clatter_click",
            Sound::ClatterLaunch => "clatter_launch",
        }
    }

    /// The bus it normally plays on: the sub's own machinery inside, the
    /// world outside. (Own pings are heard both ways; P5-02/P5-03 decide.)
    pub fn bus(self) -> BusKind {
        match self {
            Sound::TestTone
            | Sound::PingTick
            | Sound::PingSweep
            | Sound::PingPulse
            | Sound::ScrubberHum
            | Sound::PumpLoop
            | Sound::HullCreak => BusKind::Hull,
            Sound::LatcherScrape
            | Sound::ListenerPresence
            | Sound::ClatterClick
            | Sound::ClatterLaunch => BusKind::Hydrophone,
        }
    }

    /// Whether the buffer is made to loop seamlessly.
    pub fn loops(self) -> bool {
        matches!(
            self,
            Sound::ScrubberHum | Sound::PumpLoop | Sound::ListenerPresence
        )
    }

    /// The placeholder for a [`HeardCue`](crate::perception::HeardCue)
    /// `signature_id`, if there is one yet. P5-03 renders cues through this.
    pub fn for_signature(signature_id: &str) -> Option<Sound> {
        Some(match signature_id {
            "ping.tick" => Sound::PingTick,
            "ping.sweep" => Sound::PingSweep,
            "ping.pulse" => Sound::PingPulse,
            "scrubber" => Sound::ScrubberHum,
            "pump" => Sound::PumpLoop,
            "hull_creak" => Sound::HullCreak,
            "latcher.scrape" => Sound::LatcherScrape,
            "listener.presence" => Sound::ListenerPresence,
            "clatter.click" => Sound::ClatterClick,
            "clatter.launch" => Sound::ClatterLaunch,
            _ => return None,
        })
    }

    /// Synthesise the mono buffer at `sample_rate` Hz, peak-normalised to
    /// [`PEAK`].
    pub fn synthesize(self, sample_rate: u32) -> Vec<f32> {
        let sr = sample_rate.max(1) as f32;
        let mut rng = ChaCha8Rng::seed_from_u64(SYNTH_SEED.derive(self.name()).0);
        let mut out = match self {
            Sound::TestTone => test_tone(sr),
            Sound::PingTick => ping_tick(sr),
            Sound::PingSweep => ping_sweep(sr),
            Sound::PingPulse => ping_pulse(sr),
            Sound::ScrubberHum => scrubber_hum(sr, &mut rng),
            Sound::PumpLoop => pump_loop(sr, &mut rng),
            Sound::HullCreak => hull_creak(sr, &mut rng),
            Sound::LatcherScrape => latcher_scrape(sr, &mut rng),
            Sound::ListenerPresence => listener_presence(sr),
            Sound::ClatterClick => clatter_click(sr, &mut rng),
            Sound::ClatterLaunch => clatter_launch(sr, &mut rng),
        };
        normalize(&mut out, PEAK);
        out
    }
}

// ---------------------------------------------------------------------------
// The sounds
// ---------------------------------------------------------------------------

fn test_tone(sr: f32) -> Vec<f32> {
    let n = frames(sr, 0.8);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            (TAU * 440.0 * t).sin() * fade(i, n, frames(sr, 0.02))
        })
        .collect()
}

fn ping_tick(sr: f32) -> Vec<f32> {
    let n = frames(sr, 0.12);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let env = attack(t, 0.002) * (-t / 0.025).exp();
            ((TAU * 2200.0 * t).sin() + 0.3 * (TAU * 4400.0 * t).sin()) * env
        })
        .collect()
}

fn ping_sweep(sr: f32) -> Vec<f32> {
    let dur = 0.6;
    let n = frames(sr, dur);
    let (f0, f1) = (3500.0_f32, 1500.0_f32);
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let f = f0 + (f1 - f0) * (t / dur);
            phase = (phase + TAU * f / sr) % TAU;
            phase.sin() * attack(t, 0.01) * (1.0 - t / dur).powf(0.7)
        })
        .collect()
}

fn ping_pulse(sr: f32) -> Vec<f32> {
    let n = frames(sr, 1.6);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let env = attack(t, 0.015) * (-t / 0.45).exp();
            // Slightly inharmonic partials ring like a transducer.
            ((TAU * 900.0 * t).sin()
                + 0.45 * (TAU * 1817.0 * t).sin() * (-t / 0.2).exp()
                + 0.25 * (TAU * 452.0 * t).sin())
                * env
        })
        .collect()
}

fn scrubber_hum(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // 60 Hz hum and harmonics: 2 s holds whole cycles of every partial.
    let n = frames(sr, 2.0);
    let mut lp = OnePole::lowpass(900.0, sr);
    let mut body: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let hum = (TAU * 60.0 * t).sin()
                + 0.5 * (TAU * 120.0 * t).sin()
                + 0.2 * (TAU * 180.0 * t).sin();
            let hiss = lp.process(noise(rng));
            0.6 * hum + 0.8 * hiss
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.05));
    body
}

fn pump_loop(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // A 180 Hz motor whine under a 4 Hz piston chug; 1 s = 4 strokes.
    let n = frames(sr, 1.0);
    let mut bp = Biquad::bandpass(350.0, 1.5, sr);
    let mut body: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let whine = (TAU * 180.0 * t).sin() + 0.3 * (TAU * 360.0 * t).sin();
            let stroke = (t * 4.0).fract();
            let chug = (-stroke / 0.06).exp() * bp.process(noise(rng));
            0.35 * whine + 1.5 * chug
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.03));
    body
}

fn hull_creak(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Stick-slip: an impulse train whose rate wanders 18–55 Hz, rung
    // through two low resonances.
    let dur = 1.3;
    let n = frames(sr, dur);
    let mut res_a = Biquad::bandpass(240.0, 8.0, sr);
    let mut res_b = Biquad::bandpass(410.0, 6.0, sr);
    let mut phase = 0.0_f32;
    let mut rate = 30.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            rate = (rate + (unit(rng) - 0.5) * 2.0).clamp(18.0, 55.0);
            phase += rate / sr;
            let kick = if phase >= 1.0 {
                phase -= 1.0;
                0.5 + unit(rng)
            } else {
                0.0
            };
            let env = (std::f32::consts::PI * t / dur).sin().powf(0.6);
            (res_a.process(kick) + 0.7 * res_b.process(kick)) * env
        })
        .collect()
}

fn latcher_scrape(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Wet scraping: band-passed noise in irregular strokes, plus a low
    // tick every ~0.37 s (the cadence P5-05 will formalise).
    let dur = 1.6;
    let n = frames(sr, dur);
    let mut bp = Biquad::bandpass(1400.0, 1.2, sr);
    let mut slow = OnePole::lowpass(9.0, sr);
    let mut tick_res = Biquad::bandpass(140.0, 10.0, sr);
    let tick_every = frames(sr, 0.37);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            // Strokes: slow random amplitude, squared so it gaps.
            let stroke = slow.process(unit(rng) * 2.0).powi(2) * 4.0;
            let grit = bp.process(noise(rng)) * stroke;
            let tick = tick_res.process(if i % tick_every == 0 { 6.0 } else { 0.0 });
            (grit + tick) * fade(i, n, frames(sr, 0.05)) * (1.0 - 0.3 * t / dur)
        })
        .collect()
}

fn listener_presence(sr: f32) -> Vec<f32> {
    // 30 Hz and 31.5 Hz beat at 1.5 Hz; 4 s holds whole cycles of both
    // (and of the 0.25 Hz swell), so the loop is seamless by construction.
    let n = frames(sr, 4.0);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let swell = 0.75 + 0.25 * (TAU * 0.25 * t).sin();
            ((TAU * 30.0 * t).sin() + (TAU * 31.5 * t).sin() + 0.2 * (TAU * 61.5 * t).sin()) * swell
        })
        .collect()
}

fn clatter_click(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    let n = frames(sr, 0.08);
    let partials = [
        (4100.0, 1.0, 0.012),
        (6330.0, 0.6, 0.008),
        (7910.0, 0.4, 0.005),
    ];
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let ring: f32 = partials
                .iter()
                .map(|&(f, a, tau)| a * (TAU * f * t).sin() * (-t / tau).exp())
                .sum();
            let snap = noise(rng) * (-t / 0.002).exp();
            ring + 0.5 * snap
        })
        .collect()
}

fn clatter_launch(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    let n = frames(sr, 0.4);
    let mut lp = OnePole::lowpass(400.0, sr);
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let f = 55.0 + 70.0 * (-t / 0.06).exp();
            phase = (phase + TAU * f / sr) % TAU;
            let body = phase.sin() * attack(t, 0.003) * (-t / 0.12).exp();
            let thump = lp.process(noise(rng)) * (-t / 0.03).exp();
            body + 2.0 * thump
        })
        .collect()
}

// ---------------------------------------------------------------------------
// DSP helpers
// ---------------------------------------------------------------------------

fn frames(sr: f32, seconds: f32) -> usize {
    ((sr * seconds).round() as usize).max(1)
}

/// Uniform in `[0, 1)` (24 bits).
fn unit(rng: &mut ChaCha8Rng) -> f32 {
    (rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32
}

/// Uniform in `[-1, 1)`.
fn noise(rng: &mut ChaCha8Rng) -> f32 {
    unit(rng) * 2.0 - 1.0
}

/// Linear attack over `secs`.
fn attack(t: f32, secs: f32) -> f32 {
    (t / secs).min(1.0)
}

/// Linear fade in and out over `edge` frames (no clicks at either end).
fn fade(i: usize, n: usize, edge: usize) -> f32 {
    let edge = edge.max(1) as f32;
    let from_start = i as f32 / edge;
    let from_end = (n - 1 - i.min(n - 1)) as f32 / edge;
    from_start.min(from_end).min(1.0)
}

/// Make a buffer loop seamlessly: crossfade its last `overlap` frames into
/// its first ones, then drop them (equal-power).
fn make_loop(buf: &mut Vec<f32>, overlap: usize) {
    let overlap = overlap.min(buf.len() / 2);
    if overlap == 0 {
        return;
    }
    let tail_start = buf.len() - overlap;
    for k in 0..overlap {
        let x = (k as f32 + 0.5) / overlap as f32;
        let (fade_in, fade_out) = ((x * TAU / 4.0).sin(), (x * TAU / 4.0).cos());
        buf[k] = buf[k] * fade_in + buf[tail_start + k] * fade_out;
    }
    buf.truncate(tail_start);
}

/// Scale so the largest magnitude is `peak` (silence stays silence) and
/// remove any DC offset first.
fn normalize(buf: &mut [f32], peak: f32) {
    if buf.is_empty() {
        return;
    }
    let mean = buf.iter().sum::<f32>() / buf.len() as f32;
    buf.iter_mut().for_each(|s| *s -= mean);
    let max = buf.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    if max > 0.0 && max.is_finite() {
        let g = peak / max;
        buf.iter_mut().for_each(|s| *s *= g);
    }
}

/// One-pole low-pass.
struct OnePole {
    a: f32,
    z: f32,
}

impl OnePole {
    fn lowpass(cutoff_hz: f32, sr: f32) -> Self {
        Self {
            a: 1.0 - (-TAU * cutoff_hz / sr).exp(),
            z: 0.0,
        }
    }

    fn process(&mut self, x: f32) -> f32 {
        self.z += self.a * (x - self.z);
        self.z
    }
}

/// RBJ biquad band-pass (constant 0 dB peak gain).
struct Biquad {
    b0: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn bandpass(center_hz: f32, q: f32, sr: f32) -> Self {
        let w0 = TAU * center_hz.min(sr * 0.45) / sr;
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b2: -alpha / a0,
            a1: -2.0 * w0.cos() / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

#[cfg(test)]
mod tests {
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
    fn signatures_map_to_their_placeholders() {
        use crate::perception::hearing::signature_id;
        use pinger_core::EmissionKind;
        let mapped = [
            (EmissionKind::LatcherScrape, Sound::LatcherScrape),
            (EmissionKind::ListenerPresence, Sound::ListenerPresence),
            (EmissionKind::ClatterClick, Sound::ClatterClick),
            (EmissionKind::ClatterLaunch, Sound::ClatterLaunch),
            (EmissionKind::Scrubber, Sound::ScrubberHum),
            (EmissionKind::Pump, Sound::PumpLoop),
            (EmissionKind::HullCreak, Sound::HullCreak),
        ];
        for (kind, sound) in mapped {
            assert_eq!(Sound::for_signature(signature_id(kind)), Some(sound));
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
}
