//! Placeholder sounds (P5-09, P5-02, P5-05), synthesised in memory at
//! startup: no audio files, so nothing to license beyond this source file
//! (`assets/LICENSES.md` lists each sound as self-made, generated here,
//! CC0).
//!
//! Each [`Sound`] is a short mono buffer built from a few plain DSP
//! blocks (sines, chirps, seeded noise, one-pole and biquad filters,
//! envelopes). The numbers in each `fn` are **sound design**, not gameplay:
//! they shape a placeholder until a generated or recorded file replaces it
//! ([`super::wav`]: `assets/audio/<name>.wav` wins over the synth), and they
//! never reach the rules.
//!
//! The creature signatures and the sub's own pings follow the **signature
//! sheet** (`docs/design/signatures.md`, P5-05): each sound's spectral
//! centroid lies in its [`Sound::sheet_band_hz`], and the Latcher's tick
//! cadence is [`LATCHER_TICK_CYCLE_S`] / [`LATCHER_TICK_GAP_S`]. The sheet
//! also holds a MOSS-SoundEffect prompt for every sound here.
//!
//! Everything here is pure (no Bevy) and deterministic: noise comes from
//! [`Seed`] → `ChaCha8Rng`, so the same sample rate always gives the same
//! samples.

use std::f32::consts::{PI, TAU};

use pinger_core::Seed;
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};

/// Root seed of the placeholder synthesis noise (each sound derives its own).
const SYNTH_SEED: Seed = Seed(0x5EED_A0D1_0000_0509);

/// Every buffer is peak-normalised to this (−6 dBFS); loudness is the
/// players' and buses' business.
pub const PEAK: f32 = 0.5;

/// The Latcher's tick cycle (signature sheet): a double knock, "tk-tk",
/// every this many seconds (75 per minute, a slow heartbeat).
pub const LATCHER_TICK_CYCLE_S: f32 = 0.8;

/// ... the second knock of each pair this long after the first.
pub const LATCHER_TICK_GAP_S: f32 = 0.22;

/// Length of the Latcher loop: whole tick cycles, so the cadence never
/// stumbles at the seam.
const LATCHER_LOOP_CYCLES: usize = 8;

/// Which bus a sound belongs on (ADR 0007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BusKind {
    /// Inside the hull: dry, unspatialised.
    Hull,
    /// Outside, through the hydrophone: spatialised.
    Hydrophone,
}

/// The placeholder sound bank. [`Sound::name`] is also the file stem a
/// generated replacement takes (`assets/audio/<name>.wav`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sound {
    /// 440 Hz sine, 0.8 s: the `--audio-test` tone.
    TestTone,
    /// Own sonar `Tick`: a short, bright 3 kHz blip.
    PingTick,
    /// Own sonar `Sweep`: a chirp falling 2.4 → 1.0 kHz.
    PingSweep,
    /// CO₂ scrubber hum (loop): mains-like hum plus fan rumble.
    ScrubberHum,
    /// Thrusters (loop): motor hum with a blade beat; pitch follows throttle.
    ThrusterHum,
    /// Cavitation (loop): a high crackle of collapsing bubbles.
    Cavitation,
    /// Ballast pump (loop): a motor whine with a piston chug.
    PumpLoop,
    /// Ballast blow: compressed air venting, a long hiss.
    VentHiss,
    /// Flood: water rushing into the tanks, with gurgles.
    FloodRush,
    /// Manipulator arm: a servo whine that rises and falls.
    ManipulatorWhine,
    /// Hull creak: a stick-slip groan.
    HullCreak,
    /// Hull impact: a heavy, dull thud.
    ImpactThud,
    /// Hull leak (loop): a narrow, hard jet hiss. No leak model yet: a hook.
    LeakHiss,
    /// Latcher scrape (loop): irregular wet scraping over a low double-knock
    /// cadence.
    LatcherScrape,
    /// Listener presence (loop): a beating sub-bass drone.
    ListenerPresence,
    /// Clatter charge click: a sharp metallic click.
    ClatterClick,
    /// Clatter charge launch: a muffled thunk.
    ClatterLaunch,
    /// A condensation drop falling in the cold cabin: a small resonant
    /// plink. Hull feel, no cue (P5-11, Q140).
    CondensationDrip,
    /// A Chatterer swarm (P6-12): a quick rattle of small clicks.
    /// Synth placeholder until the user approves a take.
    ChattererClick,
    /// The Listener catching prey (P6-12): a heavy crunch under a burst of
    /// panicked clicks. Synth placeholder until the user approves a take.
    ListenerKill,
    /// The Listener's warning call (Q240): four slow, hollow knocks. Synth
    /// placeholder until the user approves a take.
    ListenerWarning,
    /// The drone that brings the bottle of air (Q326): a slow, heavy motor
    /// and the thump of its propeller.
    AirDrone,
    /// The Siltback rising (loop, Q356): a low, gritty, steady pour. Synth
    /// placeholder until the user approves a take.
    SiltbackRush,
    /// Pilot's own breath, calm (Q288): the first of three breath loops on
    /// the hull bus, crossfaded as CO2 rises ([`super::foley::BreathTuning`]).
    /// Presentation only: no emission, creatures do not hear it.
    BreathCalm,
    /// Pilot's own breath, heavy and anxious (Q288).
    BreathHeavy,
    /// Pilot's own breath, laboured and panicked, near CO2 failure (Q288).
    BreathLaboured,
    /// The cabin's "in reach" tone (Q290): two soft rising notes when a
    /// recorder comes within the arm's reach. An instrument's own tone on
    /// the hull bus: no emission, creatures do not hear it. Synth
    /// placeholder until the user approves it by ear.
    ReachTone,
}

/// The Hz range of a coarse simulation [`Band`](pinger_core::Band) on the
/// signature sheet: a sound of that band has its spectral centroid in it.
pub fn band_range_hz(band: pinger_core::Band) -> (f32, f32) {
    match band {
        pinger_core::Band::Low => (20.0, 500.0),
        pinger_core::Band::Mid => (500.0, 2500.0),
        pinger_core::Band::High => (2500.0, 12_000.0),
    }
}

impl Sound {
    /// Every sound, in bank order.
    pub const ALL: [Sound; 27] = [
        Sound::TestTone,
        Sound::PingTick,
        Sound::PingSweep,
        Sound::ScrubberHum,
        Sound::ThrusterHum,
        Sound::Cavitation,
        Sound::PumpLoop,
        Sound::VentHiss,
        Sound::FloodRush,
        Sound::ManipulatorWhine,
        Sound::HullCreak,
        Sound::ImpactThud,
        Sound::LeakHiss,
        Sound::LatcherScrape,
        Sound::ListenerPresence,
        Sound::ClatterClick,
        Sound::ClatterLaunch,
        Sound::CondensationDrip,
        Sound::ChattererClick,
        Sound::ListenerKill,
        Sound::ListenerWarning,
        Sound::AirDrone,
        Sound::SiltbackRush,
        Sound::BreathCalm,
        Sound::BreathHeavy,
        Sound::BreathLaboured,
        Sound::ReachTone,
    ];

    /// The sounds that ship as their synth placeholder (no
    /// `assets/audio/<name>.wav` yet: the user generates and approves takes
    /// from the signature sheet's prompts, P6-12), besides the test tone.
    pub const SYNTH_ONLY: [Sound; 5] = [
        Sound::ChattererClick,
        Sound::ListenerKill,
        Sound::ListenerWarning,
        Sound::SiltbackRush,
        Sound::ReachTone,
    ];

    /// Stable name (logs, `assets/LICENSES.md`, and the file stem of a
    /// replacement: `assets/audio/<name>.wav`).
    pub fn name(self) -> &'static str {
        match self {
            Sound::TestTone => "test_tone",
            Sound::PingTick => "ping_tick",
            Sound::PingSweep => "ping_sweep",
            Sound::ScrubberHum => "scrubber_hum",
            Sound::ThrusterHum => "thruster_hum",
            Sound::Cavitation => "cavitation",
            Sound::PumpLoop => "pump_loop",
            Sound::VentHiss => "vent_hiss",
            Sound::FloodRush => "flood_rush",
            Sound::ManipulatorWhine => "manipulator_whine",
            Sound::HullCreak => "hull_creak",
            Sound::ImpactThud => "impact_thud",
            Sound::LeakHiss => "leak_hiss",
            Sound::LatcherScrape => "latcher_scrape",
            Sound::ListenerPresence => "listener_presence",
            Sound::ClatterClick => "clatter_click",
            Sound::ClatterLaunch => "clatter_launch",
            Sound::CondensationDrip => "condensation_drip",
            Sound::ChattererClick => "chatterer_click",
            Sound::ListenerKill => "listener_kill",
            Sound::ListenerWarning => "listener_warning",
            Sound::AirDrone => "air_drone",
            Sound::SiltbackRush => "siltback_rush",
            Sound::BreathCalm => "breath_calm",
            Sound::BreathHeavy => "breath_heavy",
            Sound::BreathLaboured => "breath_laboured",
            Sound::ReachTone => "reach_tone",
        }
    }

    /// The bus it plays on: the sub's own sounds (its machinery, its
    /// outgoing pings, the charge launcher: `self` cues) dry inside the hull,
    /// the world outside through the hydrophone (open question Q118).
    pub fn bus(self) -> BusKind {
        match self {
            Sound::LatcherScrape
            | Sound::ListenerPresence
            | Sound::ClatterClick
            | Sound::ChattererClick
            | Sound::ListenerKill
            | Sound::ListenerWarning
            | Sound::AirDrone
            | Sound::SiltbackRush => BusKind::Hydrophone,
            _ => BusKind::Hull,
        }
    }

    /// Whether the buffer is made to loop seamlessly (and plays as a loop
    /// for as long as its source runs).
    pub fn loops(self) -> bool {
        matches!(
            self,
            Sound::ScrubberHum
                | Sound::ThrusterHum
                | Sound::Cavitation
                | Sound::PumpLoop
                | Sound::LeakHiss
                | Sound::LatcherScrape
                | Sound::ListenerPresence
                | Sound::AirDrone
                | Sound::SiltbackRush
                | Sound::BreathCalm
                | Sound::BreathHeavy
                | Sound::BreathLaboured
        )
    }

    /// Where the sound's spectral centroid lies, Hz: the "band" column of
    /// the signature sheet (`docs/design/signatures.md`). Inside the Hz
    /// range of its simulation band ([`band_range_hz`]).
    pub fn sheet_band_hz(self) -> (f32, f32) {
        match self {
            Sound::TestTone => (400.0, 480.0),
            Sound::PingTick => (2600.0, 4500.0),
            Sound::PingSweep => (1000.0, 2400.0),
            Sound::ScrubberHum => (50.0, 400.0),
            Sound::ThrusterHum => (50.0, 400.0),
            Sound::Cavitation => (2600.0, 9000.0),
            Sound::PumpLoop => (120.0, 500.0),
            Sound::VentHiss => (2600.0, 9000.0),
            Sound::FloodRush => (500.0, 2000.0),
            Sound::ManipulatorWhine => (700.0, 2400.0),
            Sound::HullCreak => (120.0, 500.0),
            Sound::ImpactThud => (40.0, 400.0),
            Sound::LeakHiss => (3000.0, 10_000.0),
            Sound::LatcherScrape => (700.0, 2000.0),
            Sound::ListenerPresence => (20.0, 80.0),
            Sound::ClatterClick => (3500.0, 9000.0),
            Sound::ClatterLaunch => (40.0, 300.0),
            Sound::CondensationDrip => (800.0, 2500.0),
            Sound::ChattererClick => (1200.0, 2400.0),
            Sound::ListenerKill => (500.0, 1600.0),
            Sound::ListenerWarning => (120.0, 400.0),
            Sound::AirDrone | Sound::SiltbackRush => (120.0, 500.0),
            // The synth placeholder's band; the recorded takes are broader
            // (the laboured one wheezes up to ~2.6 kHz).
            Sound::BreathCalm | Sound::BreathHeavy | Sound::BreathLaboured => (100.0, 600.0),
            Sound::ReachTone => (850.0, 1400.0),
        }
    }

    /// The sound of a [`HeardCue`](crate::perception::HeardCue)
    /// `signature_id`, if the bank has one. Self cues are played by the hull
    /// foley ([`super::foley`]), the others by the hydrophone emitters
    /// (P5-03); see open question Q118.
    pub fn for_signature(signature_id: &str) -> Option<Sound> {
        Some(match signature_id {
            "ping.tick" => Sound::PingTick,
            "ping.sweep" => Sound::PingSweep,
            "scrubber" => Sound::ScrubberHum,
            "thrusters" => Sound::ThrusterHum,
            "cavitation" => Sound::Cavitation,
            "pump" => Sound::PumpLoop,
            "vent_hiss" => Sound::VentHiss,
            "flood" => Sound::FloodRush,
            "manipulator" | "manipulator.whine" => Sound::ManipulatorWhine,
            "hull_creak" => Sound::HullCreak,
            "impact" => Sound::ImpactThud,
            "latcher.scrape" => Sound::LatcherScrape,
            "listener.presence" => Sound::ListenerPresence,
            "clatter.click" => Sound::ClatterClick,
            "clatter.launch" => Sound::ClatterLaunch,
            "chatterer.click" => Sound::ChattererClick,
            "listener.kill" => Sound::ListenerKill,
            "listener.warning" => Sound::ListenerWarning,
            "drone.motor" => Sound::AirDrone,
            "siltback.rush" => Sound::SiltbackRush,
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
            Sound::ScrubberHum => scrubber_hum(sr, &mut rng),
            Sound::ThrusterHum => thruster_hum(sr, &mut rng),
            Sound::Cavitation => cavitation(sr, &mut rng),
            Sound::PumpLoop => pump_loop(sr, &mut rng),
            Sound::VentHiss => vent_hiss(sr, &mut rng),
            Sound::FloodRush => flood_rush(sr, &mut rng),
            Sound::ManipulatorWhine => manipulator_whine(sr, &mut rng),
            Sound::HullCreak => hull_creak(sr, &mut rng),
            Sound::ImpactThud => impact_thud(sr, &mut rng),
            Sound::LeakHiss => leak_hiss(sr, &mut rng),
            Sound::LatcherScrape => latcher_scrape(sr, &mut rng),
            Sound::ListenerPresence => listener_presence(sr),
            Sound::ClatterClick => clatter_click(sr, &mut rng),
            Sound::ClatterLaunch => clatter_launch(sr, &mut rng),
            Sound::CondensationDrip => condensation_drip(sr, &mut rng),
            Sound::ChattererClick => chatterer_click(sr, &mut rng),
            Sound::ListenerKill => listener_kill(sr, &mut rng),
            Sound::ListenerWarning => listener_warning(sr, &mut rng),
            Sound::AirDrone => air_drone(sr, &mut rng),
            Sound::SiltbackRush => siltback_rush(sr, &mut rng),
            Sound::BreathCalm | Sound::BreathHeavy | Sound::BreathLaboured => {
                breathing(sr, &mut rng)
            }
            Sound::ReachTone => reach_tone(sr),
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
    // Sheet: High, one bright blip.
    let n = frames(sr, 0.12);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let env = attack(t, 0.002) * (-t / 0.025).exp();
            ((TAU * 3000.0 * t).sin() + 0.3 * (TAU * 6000.0 * t).sin()) * env
        })
        .collect()
}

fn ping_sweep(sr: f32) -> Vec<f32> {
    // Sheet: Mid, a falling chirp ("pew").
    let dur = 0.6;
    let n = frames(sr, dur);
    let (f0, f1) = (2400.0_f32, 1000.0_f32);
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

fn scrubber_hum(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // 60 Hz hum and harmonics under a fan rumble: 2 s holds whole cycles of
    // every partial.
    let n = frames(sr, 2.0);
    let mut fan = Biquad::lowpass(260.0, 0.7, sr).then(Biquad::lowpass(260.0, 0.7, sr));
    let mut body: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let hum = (TAU * 60.0 * t).sin()
                + 0.5 * (TAU * 120.0 * t).sin()
                + 0.2 * (TAU * 180.0 * t).sin();
            0.6 * hum + 3.0 * fan.process(noise(rng))
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.05));
    body
}

fn thruster_hum(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // A 90 Hz motor and harmonics, beating at the 15 Hz blade rate, over a
    // low water rush. 2 s holds whole cycles of each.
    let n = frames(sr, 2.0);
    let mut rush = Biquad::lowpass(220.0, 0.7, sr).then(Biquad::lowpass(220.0, 0.7, sr));
    let mut body: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let blade = 0.75 + 0.25 * (TAU * 15.0 * t).sin();
            let motor = (TAU * 90.0 * t).sin()
                + 0.5 * (TAU * 180.0 * t).sin()
                + 0.25 * (TAU * 270.0 * t).sin();
            0.7 * motor * blade + 2.0 * rush.process(noise(rng))
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.05));
    body
}

fn cavitation(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Bubble collapses: random sharp impulses (~150 per second) rung through
    // a high band, over a steady fizz.
    let n = frames(sr, 2.0);
    let rate = 150.0 / sr;
    let mut crackle = Biquad::bandpass(5200.0, 1.2, sr).then(Biquad::bandpass(5200.0, 1.2, sr));
    let mut fizz = Biquad::bandpass(7000.0, 0.9, sr).then(Biquad::bandpass(7000.0, 0.9, sr));
    let mut body: Vec<f32> = (0..n)
        .map(|_| {
            let pop = if unit(rng) < rate {
                noise(rng) * 6.0
            } else {
                0.0
            };
            crackle.process(pop) + 0.15 * fizz.process(noise(rng))
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.03));
    body
}

fn pump_loop(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // A 180 Hz motor whine under a 4 Hz piston chug; 1 s = 4 strokes.
    let n = frames(sr, 1.0);
    let mut bp = Biquad::bandpass(330.0, 1.5, sr).then(Biquad::bandpass(330.0, 1.5, sr));
    let mut body: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let whine = (TAU * 180.0 * t).sin() + 0.3 * (TAU * 360.0 * t).sin();
            let stroke = (t * 4.0).fract();
            let chug = (-stroke / 0.06).exp() * bp.process(noise(rng));
            0.35 * whine + 3.0 * chug
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.03));
    body
}

fn vent_hiss(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Compressed air venting: a hard attack, a long hiss that thins out.
    let dur = 2.0;
    let n = frames(sr, dur);
    let mut hiss = Biquad::bandpass(4500.0, 0.8, sr).then(Biquad::bandpass(4500.0, 0.8, sr));
    let mut wobble = OnePole::lowpass(5.0, sr);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let flutter = 0.85 + 0.6 * wobble.process(noise(rng));
            let env = attack(t, 0.03) * (1.0 - t / dur).max(0.0).powf(1.5);
            hiss.process(noise(rng)) * env * flutter * fade(i, n, frames(sr, 0.02))
        })
        .collect()
}

fn flood_rush(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Water rushing into the tanks, swelling and ebbing, with gurgling
    // bubbles (short falling blips) on top.
    let dur = 2.0;
    let n = frames(sr, dur);
    let mut rush = Biquad::bandpass(950.0, 0.9, sr).then(Biquad::bandpass(950.0, 0.9, sr));
    let mut swell = OnePole::lowpass(4.0, sr);
    let bubble_rate = 22.0 / sr;
    let mut bubble: Option<(f32, f32)> = None; // (start s, base Hz)
    let mut bphase = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            if unit(rng) < bubble_rate {
                bubble = Some((t, 600.0 + 700.0 * unit(rng)));
            }
            let gurgle = match bubble {
                Some((t0, f)) => {
                    let age = t - t0;
                    let fr = f * (1.0 + 2.0 * age);
                    bphase = (bphase + TAU * fr / sr) % TAU;
                    bphase.sin() * (-age / 0.025).exp()
                }
                None => 0.0,
            };
            let level = 0.7 + 0.8 * swell.process(noise(rng)).abs();
            let env = attack(t, 0.12) * (1.0 - t / dur).max(0.0).powf(0.8);
            (2.0 * rush.process(noise(rng)) * level + 0.25 * gurgle) * env
        })
        .collect()
}

fn manipulator_whine(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // A servo whine that rises and falls over the stroke, with gear buzz and
    // a relay click at each end.
    let dur = 1.5;
    let n = frames(sr, dur);
    let mut phase = 0.0_f32;
    let mut click = Biquad::bandpass(2500.0, 4.0, sr);
    let ends = [frames(sr, 0.02), frames(sr, dur - 0.12)];
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let f = 950.0 + 450.0 * (PI * t / dur).sin();
            phase = (phase + TAU * f / sr) % TAU;
            let gear = 0.75 + 0.25 * (TAU * 40.0 * t).sin();
            let whine = (phase.sin() + 0.35 * (2.0 * phase).sin()) * gear;
            let k = if ends.contains(&i) {
                0.8 + 0.2 * unit(rng)
            } else {
                0.0
            };
            (whine * fade(i, n, frames(sr, 0.08)) + 6.0 * click.process(k))
                * fade(i, n, frames(sr, 0.005))
        })
        .collect()
}

fn hull_creak(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Stick-slip: an impulse train whose rate wanders 18–55 Hz, rung
    // through two low resonances.
    let dur = 1.3;
    let n = frames(sr, dur);
    let mut res_a = Biquad::bandpass(240.0, 8.0, sr).then(Biquad::bandpass(240.0, 4.0, sr));
    let mut res_b = Biquad::bandpass(410.0, 6.0, sr).then(Biquad::bandpass(410.0, 3.0, sr));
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
            let env = (PI * t / dur).sin().powf(0.6);
            (res_a.process(kick) + 0.7 * res_b.process(kick)) * env
        })
        .collect()
}

fn impact_thud(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // The hull hitting rock: a dropping 70 → 45 Hz body, a low thump of
    // noise, a faint metallic ring.
    let n = frames(sr, 0.7);
    let mut thump = Biquad::lowpass(180.0, 0.7, sr).then(Biquad::lowpass(180.0, 0.7, sr));
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let f = 45.0 + 25.0 * (-t / 0.08).exp();
            phase = (phase + TAU * f / sr) % TAU;
            let body = phase.sin() * attack(t, 0.004) * (-t / 0.16).exp();
            let dirt = 6.0 * thump.process(noise(rng)) * (-t / 0.05).exp();
            let ring = 0.08 * (TAU * 520.0 * t).sin() * (-t / 0.18).exp();
            (body + dirt + ring) * fade(i, n, frames(sr, 0.01))
        })
        .collect()
}

fn leak_hiss(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // A pinhole jet: narrow, hard hiss with a fast flutter.
    let n = frames(sr, 2.0);
    let mut jet = Biquad::bandpass(6000.0, 1.4, sr).then(Biquad::bandpass(6000.0, 1.4, sr));
    let mut flutter = OnePole::lowpass(12.0, sr);
    let mut body: Vec<f32> = (0..n)
        .map(|_| {
            let f = 0.8 + 0.8 * flutter.process(noise(rng));
            jet.process(noise(rng)) * f
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.05));
    body
}

fn latcher_scrape(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Sheet: Mid. Irregular wet scrape strokes (random lengths, gaps and
    // strength; a sticky upper band drifting in and out) over a low
    // double-knock "tk-tk" every LATCHER_TICK_CYCLE_S. Whole cycles, strokes
    // inside the buffer: seamless by construction.
    let cycles = LATCHER_LOOP_CYCLES;
    let dur = LATCHER_TICK_CYCLE_S * cycles as f32;
    let n = frames(sr, dur);
    // The strokes: (start, length) in seconds, none crossing the seam.
    let mut strokes = Vec::new();
    let mut t = 0.05 + 0.2 * unit(rng);
    loop {
        let len = 0.25 + 0.45 * unit(rng);
        if t + len > dur - 0.05 {
            break;
        }
        strokes.push((t, len, 0.5 + 0.5 * unit(rng)));
        t += len + 0.05 + 0.35 * unit(rng);
    }
    let mut grit = Biquad::bandpass(1300.0, 1.0, sr).then(Biquad::bandpass(1300.0, 1.0, sr));
    let mut wet = Biquad::bandpass(2400.0, 2.5, sr).then(Biquad::bandpass(2400.0, 2.5, sr));
    let mut mix = OnePole::lowpass(3.0, sr);
    let mut knock = Biquad::bandpass(150.0, 6.0, sr).then(Biquad::bandpass(150.0, 6.0, sr));
    let cycle = frames(sr, LATCHER_TICK_CYCLE_S);
    let gap = frames(sr, LATCHER_TICK_GAP_S);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let stroke: f32 = strokes
                .iter()
                .filter(|&&(s, l, _)| t >= s && t < s + l)
                .map(|&(s, l, a)| a * (PI * (t - s) / l).sin().sqrt())
                .sum();
            let w = (0.5 + 2.0 * mix.process(noise(rng))).clamp(0.0, 1.0);
            let scrape =
                (grit.process(noise(rng)) * (1.0 - w) + wet.process(noise(rng)) * w) * stroke;
            let phase = i % cycle;
            let k = if phase == 0 || phase == gap { 1.0 } else { 0.0 };
            2.5 * scrape + 25.0 * knock.process(k)
        })
        .collect()
}

fn listener_presence(sr: f32) -> Vec<f32> {
    // Sheet: Low. 30 Hz and 31.5 Hz beat at 1.5 Hz; 4 s holds whole cycles
    // of both (and of the 0.25 Hz swell), so the loop is seamless by
    // construction. No onsets at all: a pressure, not an event.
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
    // Sheet: High. One sharp metallic click; the sim spaces them (3–6 over
    // ~10 s, irregular).
    let n = frames(sr, 0.08);
    let partials = [
        (4100.0, 1.0, 0.012),
        (6330.0, 0.6, 0.008),
        (7910.0, 0.4, 0.005),
    ];
    let mut snap_band = Biquad::bandpass(5500.0, 0.9, sr);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let ring: f32 = partials
                .iter()
                .map(|&(f, a, tau)| a * (TAU * f * t).sin() * (-t / tau).exp())
                .sum();
            let snap = snap_band.process(noise(rng)) * (-t / 0.002).exp();
            ring + snap
        })
        .collect()
}

fn chatterer_click(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Sheet: Mid. A swarm's burst: 9 tiny dry clicks over 0.25 s at uneven
    // gaps and strengths, each a ~1.7 kHz snap (the sim repeats the burst
    // every ~1.5 s while the swarm grazes).
    let n = frames(sr, 0.25);
    let mut band = Biquad::bandpass(1700.0, 3.0, sr).then(Biquad::bandpass(1700.0, 3.0, sr));
    let mut onsets: Vec<(f32, f32)> = (0..9)
        .map(|k| {
            let jitter = 0.012 * (unit(rng) - 0.5);
            (0.004 + k as f32 * 0.026 + jitter, 0.4 + 0.6 * unit(rng))
        })
        .collect();
    onsets.sort_by(|a, b| a.0.total_cmp(&b.0));
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let drive: f32 = onsets
                .iter()
                .filter(|(o, _)| t >= *o)
                .map(|(o, a)| a * (-(t - o) / 0.0015).exp())
                .sum();
            band.process(noise(rng) * drive) * fade(i, n, frames(sr, 0.01))
        })
        .collect()
}

fn listener_kill(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Sheet: Mid. A heavy wet crunch (band noise 0.6-1.4 kHz, a fast
    // attack and a 0.15 s decay) over a low thump, then a scatter of
    // panicked clicks thinning out over half a second.
    let n = frames(sr, 0.6);
    let mut crunch = Biquad::bandpass(850.0, 1.2, sr).then(Biquad::bandpass(850.0, 1.2, sr));
    let mut clicks = Biquad::bandpass(1500.0, 3.0, sr);
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let body = 2.5 * crunch.process(noise(rng)) * attack(t, 0.003) * (-t / 0.15).exp();
            phase = (phase + TAU * 70.0 / sr) % TAU;
            let thump = 0.5 * phase.sin() * attack(t, 0.004) * (-t / 0.08).exp();
            let rate = 0.004 * (-t / 0.25).exp();
            let tick = if unit(rng) < rate { 1.0 } else { 0.0 };
            let scatter = 1.5 * clicks.process(tick);
            (body + thump + scatter) * fade(i, n, frames(sr, 0.02))
        })
        .collect()
}

fn listener_warning(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Sheet: Low. Four hollow knocks over 1.2 s, each a damped 210 Hz
    // resonance with a 320 Hz overtone and a short noisy onset; the gaps
    // widen (0.22, 0.30, 0.40 s) and each knock is a little weaker, like
    // something big rapping slowly on a hollow log.
    let n = frames(sr, 1.2);
    let onsets = [(0.02_f32, 1.0_f32), (0.24, 0.85), (0.54, 0.7), (0.94, 0.6)];
    let mut skin = Biquad::bandpass(260.0, 1.5, sr);
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let mut knock = 0.0;
            let mut drive = 0.0;
            for (o, a) in onsets {
                if t >= o {
                    let u = t - o;
                    let env = attack(u, 0.002) * (-u / 0.07).exp();
                    knock += a * env * ((TAU * 210.0 * u).sin() + 0.4 * (TAU * 320.0 * u).sin());
                    drive += a * (-u / 0.006).exp();
                }
            }
            (knock + 1.5 * skin.process(noise(rng) * drive)) * fade(i, n, frames(sr, 0.02))
        })
        .collect()
}

fn air_drone(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Sheet: Low. A slow, heavy electric motor (140 Hz and two harmonics)
    // through a three-bladed propeller turning over at 2 Hz (6 thumps a
    // second), over a low churn. 2 s holds whole cycles of each.
    let n = frames(sr, 2.0);
    let mut churn = Biquad::bandpass(260.0, 0.9, sr).then(Biquad::lowpass(500.0, 0.7, sr));
    let mut body: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let thump = 0.5 + 0.5 * (TAU * 6.0 * t).sin();
            let lame = 0.85 + 0.15 * (TAU * 2.0 * t).sin();
            let motor = (TAU * 140.0 * t).sin()
                + 0.6 * (TAU * 280.0 * t).sin()
                + 0.3 * (TAU * 420.0 * t).sin();
            (motor * (0.4 + 0.6 * thump) + 3.0 * thump * churn.process(noise(rng))) * lame
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.05));
    body
}

fn siltback_rush(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Sheet: Low (loop). Silt sliding off a rising back: a low, dry, steady
    // rumble with gritty grains in it. No throb (the Listener), no beat of a
    // propeller (the drone), no chug (the pump).
    let n = frames(sr, 2.0);
    let mut pour = Biquad::bandpass(250.0, 0.9, sr).then(Biquad::bandpass(250.0, 0.9, sr));
    let mut grit = Biquad::bandpass(330.0, 1.5, sr).then(Biquad::bandpass(330.0, 1.5, sr));
    let rate = 400.0 / sr;
    let mut body: Vec<f32> = (0..n)
        .map(|_| {
            let grain = if unit(rng) < rate {
                noise(rng) * 8.0
            } else {
                0.0
            };
            1.2 * pour.process(noise(rng)) + grit.process(grain)
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.05));
    body
}

fn breathing(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // Q288: placeholder for the three recorded breath loops (used only when
    // a file is missing). A 4 s inhale-exhale loop of filtered noise.
    let dur = 4.0;
    let n = frames(sr, dur);
    // Breath: a bandpass chain around 300 Hz with a Q of 1.5, steep enough
    // to keep the spectral centroid in the 100–600 Hz sheet band.
    let mut breath_bp = Biquad::bandpass(320.0, 1.5, sr).then(Biquad::bandpass(320.0, 1.5, sr));
    let mut body: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            // Inhale 0–1.6 s (rising), exhale 1.6–3.8 s (falling), pause 3.8–4.0 s.
            let env = if t < 1.6 {
                smooth_in_out(t / 1.6)
            } else if t < 3.8 {
                let p = (t - 1.6) / 2.2;
                (1.0 - p).powf(1.3)
            } else {
                0.0
            };
            breath_bp.process(noise(rng)) * env
        })
        .collect();
    make_loop(&mut body, frames(sr, 0.05));
    body
}

fn smooth_in_out(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn clatter_launch(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // The launcher: a muffled thunk, 125 → 55 Hz.
    let n = frames(sr, 0.4);
    let mut lp = Biquad::lowpass(250.0, 0.7, sr).then(Biquad::lowpass(250.0, 0.7, sr));
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let f = 55.0 + 70.0 * (-t / 0.06).exp();
            phase = (phase + TAU * f / sr) % TAU;
            let body = phase.sin() * attack(t, 0.003) * (-t / 0.12).exp();
            let thump = lp.process(noise(rng)) * (-t / 0.03).exp();
            (body + 4.0 * thump) * fade(i, n, frames(sr, 0.01))
        })
        .collect()
}

fn condensation_drip(sr: f32, rng: &mut ChaCha8Rng) -> Vec<f32> {
    // A drop landing on steel: a faint tick, then the bubble's "plink", a
    // short tone whose pitch rises (1.1 → 1.9 kHz) as it rings out.
    let n = frames(sr, 0.3);
    let mut tick = Biquad::bandpass(3000.0, 1.5, sr);
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let f = 1900.0 - 800.0 * (-t / 0.02).exp();
            phase = (phase + TAU * f / sr) % TAU;
            let plink = phase.sin() * attack(t, 0.002) * (-t / 0.035).exp();
            let hit = tick.process(noise(rng)) * (-t / 0.003).exp();
            (plink + 0.5 * hit) * fade(i, n, frames(sr, 0.01))
        })
        .collect()
}

fn reach_tone(sr: f32) -> Vec<f32> {
    // Sheet: Mid. An instrument's "ready" tone: two soft notes a fifth
    // apart (880 Hz, then 1320 Hz), each with a quick attack and a short
    // ring, 0.45 s in all. Rising, so it reads as "go", unlike the alarms.
    let n = frames(sr, 0.45);
    let note = |t: f32, f: f32| {
        if t < 0.0 {
            return 0.0;
        }
        let env = attack(t, 0.006) * (-t / 0.09).exp();
        ((TAU * f * t).sin() + 0.2 * (TAU * 2.0 * f * t).sin()) * env
    };
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            (note(t, 880.0) + note(t - 0.16, 1320.0)) * fade(i, n, frames(sr, 0.01))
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
pub(crate) fn normalize(buf: &mut [f32], peak: f32) {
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

/// RBJ biquad (band-pass with constant 0 dB peak gain, or low-pass).
#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn new(b: [f32; 3], a: [f32; 3]) -> Self {
        Self {
            b0: b[0] / a[0],
            b1: b[1] / a[0],
            b2: b[2] / a[0],
            a1: a[1] / a[0],
            a2: a[2] / a[0],
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    fn bandpass(center_hz: f32, q: f32, sr: f32) -> Self {
        let w0 = TAU * center_hz.min(sr * 0.45) / sr;
        let alpha = w0.sin() / (2.0 * q);
        Self::new(
            [alpha, 0.0, -alpha],
            [1.0 + alpha, -2.0 * w0.cos(), 1.0 - alpha],
        )
    }

    fn lowpass(cutoff_hz: f32, q: f32, sr: f32) -> Self {
        let w0 = TAU * cutoff_hz.min(sr * 0.45) / sr;
        let (cos, alpha) = (w0.cos(), w0.sin() / (2.0 * q));
        let b1 = 1.0 - cos;
        Self::new(
            [b1 / 2.0, b1, b1 / 2.0],
            [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
        )
    }

    /// This filter followed by `next` (a 4th-order section: steeper skirts,
    /// so a band's spectral centroid stays inside it).
    fn then(self, next: Biquad) -> Cascade {
        Cascade(self, next)
    }

    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// Two biquads in series.
struct Cascade(Biquad, Biquad);

impl Cascade {
    fn process(&mut self, x: f32) -> f32 {
        self.1.process(self.0.process(x))
    }
}

#[cfg(test)]
mod tests;
