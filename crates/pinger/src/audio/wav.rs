//! Files that replace synthesised sounds (open question Q119).
//!
//! Any [`Sound`] can be replaced by a file named after it,
//! `assets/audio/<name>.wav` ([`Sound::name`]), e.g. a clip generated with
//! MOSS-SoundEffect from the prompt on the signature sheet
//! (`docs/design/signatures.md`). When the bank is built
//! ([`super::bank::build_bank`]) a file that exists and decodes wins;
//! otherwise (missing, unreadable, empty, too long) the synthesised
//! placeholder is used and the reason logged. So the sounds can be swapped
//! one at a time, with no code change.
//!
//! Decoding uses `hound` (Apache-2.0), a small pure-Rust WAV reader, instead
//! of `bevy_seedling`'s `wav` feature, which would bring in `symphonia`
//! (MPL-2.0, Q92). A file is read once, at bank build time:
//!
//! * PCM 8/16/24/32-bit integer or 32-bit float, any channel count, any rate;
//! * mixed down to mono (the mean of the channels): the hull bus is dry and
//!   centred, and the hydrophone bus spatialises each sampler itself;
//! * resampled linearly to the stream's rate (Firewheel's sampler does not
//!   resample in-memory buffers; MOSS writes 48 kHz, the usual device rate,
//!   so this is normally a copy);
//! * DC removed and peak-normalised to [`PEAK`] like the synth, so the
//!   foley and emitter levels hold whatever the file's gain.
//!
//! Loops must already be seamless (the sheet's prompts say how): nothing
//! here crossfades them. The shipped files (P5-11) were fitted by
//! `scripts/fit-sounds.py`, and `shipped_files_fit_the_sheet` checks them.
//!
//! Audio files never reach the simulation: swapping one changes no replay or
//! checksum.

use std::path::{Path, PathBuf};

use super::synth::{PEAK, Sound, normalize};

/// Longest file accepted, seconds: a guard against a stray recording. The
/// longest shipped one is the *Tern*'s last recorder, 38.4 s.
pub const MAX_FILE_S: f32 = 60.0;

/// Where the sound bank looks for replacements. Absent: the default,
/// [`SoundFiles::default_dir`]; `dir: None` turns replacements off (tests).
#[derive(bevy::prelude::Resource, Debug, Clone, PartialEq, Eq)]
pub struct SoundFiles {
    /// The directory holding `<name>.wav` files, if any.
    pub dir: Option<PathBuf>,
}

impl SoundFiles {
    /// `<asset root>/assets/audio`.
    pub fn default_dir() -> PathBuf {
        crate::files::base_path().join("assets").join("audio")
    }

    /// The default directory.
    pub fn at_default() -> Self {
        Self {
            dir: Some(Self::default_dir()),
        }
    }
}

/// Where a bank sound came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoundSource {
    /// The placeholder in [`super::synth`].
    Synthesised,
    /// A replacement file.
    File(PathBuf),
}

/// Why a replacement file was not used.
#[derive(Debug, thiserror::Error)]
pub enum WavError {
    /// Not a WAV `hound` can read.
    #[error("{0}")]
    Decode(#[from] hound::Error),
    /// No samples, or only silence.
    #[error("no audible samples")]
    Empty,
    /// Longer than [`MAX_FILE_S`].
    #[error("{0:.1} s long (at most {MAX_FILE_S} s)")]
    TooLong(f32),
}

/// The replacement path of `sound` in `dir`.
pub fn file_for(dir: &Path, sound: Sound) -> PathBuf {
    dir.join(format!("{}.wav", sound.name()))
}

/// Decode `path` into a mono buffer at `sample_rate`, peak-normalised to
/// [`PEAK`].
pub fn load_mono(path: &Path, sample_rate: u32) -> Result<Vec<f32>, WavError> {
    let mut reader = hound::WavReader::new(std::io::Cursor::new(
        crate::files::read(path).map_err(hound::Error::from)?,
    ))?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels.max(1));
    let frames = reader.duration() as f32 / spec.sample_rate.max(1) as f32;
    if frames > MAX_FILE_S {
        return Err(WavError::TooLong(frames));
    }
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample.clamp(1, 32) - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    let mono: Vec<f32> = interleaved
        .chunks(channels)
        .map(|c| c.iter().sum::<f32>() / c.len() as f32)
        .map(|s| if s.is_finite() { s } else { 0.0 })
        .collect();
    let mut out = resample_linear(&mono, spec.sample_rate, sample_rate);
    normalize(&mut out, PEAK);
    if out.iter().all(|s| s.abs() < 1e-6) {
        return Err(WavError::Empty);
    }
    Ok(out)
}

/// Linear-interpolation resampling of `input` from `from` Hz to `to` Hz
/// (a copy when they match).
pub fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || from == 0 || to == 0 || input.len() < 2 {
        return input.to_vec();
    }
    let ratio = f64::from(from) / f64::from(to);
    let n = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 * ratio;
            let k = (x.floor() as usize).min(input.len() - 1);
            let frac = (x - k as f64) as f32;
            let next = input[(k + 1).min(input.len() - 1)];
            input[k] + (next - input[k]) * frac
        })
        .collect()
}

/// `sound` at `sample_rate`: its replacement in `dir` if there is a usable
/// one, else the synthesised placeholder. A file that exists but cannot be
/// used is logged and skipped.
pub fn load_or_synthesize(
    sound: Sound,
    sample_rate: u32,
    dir: Option<&Path>,
) -> (Vec<f32>, SoundSource) {
    if let Some(dir) = dir {
        let path = file_for(dir, sound);
        if crate::files::is_file(&path) {
            match load_mono(&path, sample_rate) {
                Ok(buf) => {
                    bevy::log::info!("audio: {} from {}", sound.name(), path.display());
                    return (buf, SoundSource::File(path));
                }
                Err(err) => bevy::log::warn!(
                    "audio: ignoring {} ({err}); using the synthesised {}",
                    path.display(),
                    sound.name()
                ),
            }
        }
    }
    (sound.synthesize(sample_rate), SoundSource::Synthesised)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh, empty scratch directory for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pinger-wav-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn write_wav(path: &Path, rate: u32, channels: u16, frames: &[[f32; 2]]) {
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).expect("create wav");
        for f in frames {
            for x in f.iter().take(usize::from(channels)) {
                w.write_sample((x * 32_767.0) as i16).expect("write");
            }
        }
        w.finalize().expect("finalize");
    }

    #[test]
    fn a_file_replaces_the_synth_by_name() {
        let dir = scratch("replace");
        // Stereo, 24 kHz, 0.5 s of a 300 Hz tone in the left channel only.
        let frames: Vec<[f32; 2]> = (0..12_000)
            .map(|i| {
                [
                    (std::f32::consts::TAU * 300.0 * i as f32 / 24_000.0).sin() * 0.25,
                    0.0,
                ]
            })
            .collect();
        write_wav(&file_for(&dir, Sound::HullCreak), 24_000, 2, &frames);

        let (buf, src) = load_or_synthesize(Sound::HullCreak, 48_000, Some(&dir));
        assert_eq!(src, SoundSource::File(file_for(&dir, Sound::HullCreak)));
        // Resampled to the stream (0.5 s at 48 kHz), mono, normalised.
        assert!(
            (buf.len() as i64 - 24_000).abs() <= 1,
            "{} frames",
            buf.len()
        );
        let peak = buf.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
        assert!((peak - PEAK).abs() < 1e-3, "peak {peak}");
        assert_ne!(buf, Sound::HullCreak.synthesize(48_000));

        // Other sounds still come from the synth.
        let (buf, src) = load_or_synthesize(Sound::ScrubberHum, 48_000, Some(&dir));
        assert_eq!(src, SoundSource::Synthesised);
        assert_eq!(buf, Sound::ScrubberHum.synthesize(48_000));
        // And no directory means no replacements.
        let (_, src) = load_or_synthesize(Sound::HullCreak, 48_000, None);
        assert_eq!(src, SoundSource::Synthesised);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unusable_files_fall_back_to_the_synth() {
        let dir = scratch("fallback");
        std::fs::write(file_for(&dir, Sound::PumpLoop), b"not a wav").expect("write");
        write_wav(
            &file_for(&dir, Sound::VentHiss),
            48_000,
            1,
            &[[0.0, 0.0]; 480],
        );
        for s in [Sound::PumpLoop, Sound::VentHiss] {
            let (buf, src) = load_or_synthesize(s, 48_000, Some(&dir));
            assert_eq!(src, SoundSource::Synthesised, "{}", s.name());
            assert_eq!(buf, s.synthesize(48_000));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Writes every bank sound to `target/sounds/<name>.wav` (48 kHz, 16-bit;
    /// loops repeated to at least 8 s) for listening tests
    /// (`docs/playtests/p5-05-signatures.md`) and for comparing generated
    /// replacements with the placeholders. Run on demand:
    /// `cargo test -p pinger --lib -- --ignored export_sound_bank`.
    #[test]
    #[ignore = "writes files for listening tests"]
    fn export_sound_bank() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sounds");
        std::fs::create_dir_all(&dir).expect("target/sounds");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        for sound in Sound::ALL {
            let one = sound.synthesize(spec.sample_rate);
            let mut buf = one.clone();
            while sound.loops() && buf.len() < 8 * spec.sample_rate as usize {
                buf.extend_from_slice(&one);
            }
            let path = file_for(&dir, sound);
            let mut w = hound::WavWriter::create(&path, spec).expect("create wav");
            for x in buf {
                w.write_sample((x * 32_767.0) as i16).expect("write");
            }
            w.finalize().expect("finalize");
            println!("{}", path.display());
        }
    }

    /// RMS of `buf`, dB (floored at −80).
    fn rms_db(buf: &[f32]) -> f32 {
        let ms = buf.iter().map(|x| x * x).sum::<f32>() / buf.len().max(1) as f32;
        (10.0 * ms.max(1e-8).log10()).max(-80.0)
    }

    /// The cycle a shipped loop's length is a whole number of, seconds
    /// (`scripts/fit-sounds.py`, the sheet's loop column).
    fn loop_cycle_s(sound: Sound) -> f32 {
        match sound {
            Sound::LatcherScrape => crate::audio::synth::LATCHER_TICK_CYCLE_S,
            Sound::ListenerPresence => 4.0,
            // The take's pump runs 1.5 s and rests 0.5 s.
            Sound::PumpLoop => 2.0,
            _ => 1.0,
        }
    }

    /// The files shipped in `assets/audio` (P5-11, fitted by
    /// `scripts/fit-sounds.py`): every bank sound but the test tone has one,
    /// each decodes (a git-lfs pointer would not: `git lfs pull`), no file is
    /// named after a sound that does not exist, one-shots start at once and
    /// end quietly, and loops are whole cycles that wrap without a seam.
    #[test]
    fn shipped_files_fit_the_sheet() {
        let sr = 48_000;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio");
        let names: Vec<&str> = Sound::ALL.iter().map(|s| s.name()).collect();
        for entry in std::fs::read_dir(&dir).expect("assets/audio") {
            let path = entry.expect("dir entry").path();
            if path.extension().is_some_and(|e| e == "wav") {
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                assert!(names.contains(&stem), "{}: no such sound", path.display());
            }
        }
        let shipped = Sound::ALL
            .into_iter()
            .filter(|s| *s != Sound::TestTone && !Sound::SYNTH_ONLY.contains(s));
        for sound in shipped {
            let path = file_for(&dir, sound);
            let buf = load_mono(&path, sr)
                .unwrap_or_else(|e| panic!("{}: {e} (git lfs pull?)", path.display()));
            let (_, src) = load_or_synthesize(sound, sr, Some(&dir));
            assert_eq!(src, SoundSource::File(path.clone()));
            let len_s = buf.len() as f32 / sr as f32;
            let name = sound.name();
            if !sound.loops() {
                assert!(len_s <= 2.1, "{name}: {len_s} s");
                let first = buf.iter().position(|x| x.abs() > 0.1 * PEAK);
                assert!(
                    first.is_some_and(|i| i < sr as usize / 10),
                    "{name} starts late: {first:?}"
                );
                let end = buf[buf.len() - 1].abs();
                assert!(end < 0.02 * PEAK, "{name} ends at {end}");
                continue;
            }
            let cycles = len_s / loop_cycle_s(sound);
            assert!(
                (cycles - cycles.round()).abs() * loop_cycle_s(sound) < 0.03 && cycles >= 2.5,
                "{name}: {len_s} s is not whole cycles"
            );
            // The wrap step looks like any other step.
            let max_step = buf
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0_f32, f32::max);
            let wrap = (buf[0] - buf[buf.len() - 1]).abs();
            assert!(
                wrap <= max_step * 1.5 + 1e-4,
                "{name}: wrap step {wrap} vs largest step {max_step}"
            );
            // The loudness across the wrap jumps no more than between
            // neighbouring 10 ms windows elsewhere in the loop.
            let n = sr as usize / 100;
            let twice: Vec<f32> = buf.iter().chain(buf.iter()).copied().collect();
            let wrap_at = buf.len() - n / 2;
            let first = wrap_at % n;
            let db: Vec<f32> = (first..twice.len() - n)
                .step_by(n)
                .map(|a| rms_db(&twice[a..a + n]))
                .collect();
            let k = (wrap_at - first) / n;
            let jumps: Vec<f32> = db.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
            let at_wrap = jumps[k - 1].max(jumps[k]);
            let mut others: Vec<f32> = jumps
                .iter()
                .enumerate()
                .filter(|(i, _)| *i + 1 != k && *i != k)
                .map(|(_, j)| *j)
                .collect();
            others.sort_by(f32::total_cmp);
            let p99 = others[others.len() * 99 / 100];
            assert!(
                at_wrap <= p99.max(3.0) + 1.0,
                "{name}: {at_wrap} dB across the wrap vs {p99} dB elsewhere"
            );
        }
    }

    #[test]
    fn resampling_keeps_duration_and_shape() {
        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        assert_eq!(resample_linear(&input, 48_000, 48_000), input);
        let up = resample_linear(&input, 24_000, 48_000);
        assert_eq!(up.len(), 200);
        assert_eq!(up[0], 0.0);
        assert!((up[3] - 1.5).abs() < 1e-6);
        let down = resample_linear(&input, 48_000, 24_000);
        assert_eq!(down.len(), 50);
        assert!((down[10] - 20.0).abs() < 1e-6);
    }
}
