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
//! here crossfades them.
//!
//! Audio files never reach the simulation: swapping one changes no replay or
//! checksum.

use std::path::{Path, PathBuf};

use bevy::asset::io::file::FileAssetReader;

use super::synth::{PEAK, Sound, normalize};

/// Longest replacement accepted, seconds (MOSS clips are at most 30 s).
pub const MAX_FILE_S: f32 = 31.0;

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
        FileAssetReader::get_base_path()
            .join("assets")
            .join("audio")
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
    let mut reader = hound::WavReader::open(path)?;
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
        if path.is_file() {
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
