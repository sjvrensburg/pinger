//! `--export-frames`: the replay viewer rendered offscreen (`headless-gpu`)
//! into numbered PNG frames for a video (`scripts/replay-video.sh` encodes
//! them with ffmpeg).
//!
//! Frames are paced in sim ticks, never wall-clock time: frame `i` shows
//! tick [`export_frame_tick`]`(from, i, fps, speed)`, so at 30 fps and 4x one
//! frame every 8 ticks. Each frame is one `update` that runs exactly the
//! ticks up to its own (`TimeUpdateStrategy::FixedTimesteps(n)`) and reads
//! back the composite (scope, map, overlay text) from the offscreen target.
//! Readbacks arrive a couple of updates later; they are tagged with their
//! frame number and written in order by encoder threads.
//!
//! `--export-audio FILE` (Q252) also writes the sound of the same ticks: the
//! app carries the game's audio graph on the offline backend
//! ([`OfflineAudio`], no device), and after each frame's update the
//! exporter renders the samples of the ticks that update ran (800 per tick
//! at 48 kHz) into a 16-bit stereo WAV. Sample 0 is tick `from`, as video
//! frame 0 is, so the two line up when muxed at `--export-fps`. A sound
//! starts on the frame its tick is shown in (within one video frame, 33 ms
//! at 30 fps). Only at speed 1. Ticks fast-forwarded over before `from` are
//! rendered and thrown away, so sounds already playing there carry on.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::render::gpu_readback::{ReadbackComplete, ReadbackOnce};
use bevy::time::TimeUpdateStrategy;
use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use pinger_agent_protocol::PingRec;

use super::pacing::{export_frame_count, export_frame_tick};
use super::{ChecksumCheck, ViewedReplay, build_viewer_app};
use crate::audio::OfflineAudio;
use crate::cli::{ExportOptions, LaunchOptions};
use crate::perception::screenshot::unpad_rows;
use crate::runtime::{OffscreenTarget, prepare_manual, update_once};
use crate::sim::SimTick;

/// Default composite size of an export (`--screen-size` changes it).
pub const DEFAULT_EXPORT_SIZE: UVec2 = UVec2::new(1280, 720);
/// Updates (no ticks) before the first frame, so fonts and shaders are in.
const WARM_UP_UPDATES: u32 = 30;
/// Most ticks one fast-forward update runs.
const FAST_FORWARD_TICKS: u32 = 120;
/// Updates after the last frame that may still deliver readbacks.
const FLUSH_UPDATES: u32 = 12;

/// The frame the next update should read back.
#[derive(Resource, Debug, Default)]
struct CaptureNext(Option<u64>);

/// Tags a frame readback.
#[derive(Component, Debug, Clone, Copy)]
struct FrameTag {
    frame: u64,
    size: UVec2,
}

/// Frames read back and not yet handed to the encoders.
#[derive(Resource, Debug, Default)]
struct Captured(Vec<(u64, UVec2, Vec<u8>)>);

fn request_frame(
    mut commands: Commands,
    mut next: ResMut<CaptureNext>,
    target: Res<OffscreenTarget>,
) {
    if let Some(frame) = next.0.take() {
        commands.spawn((
            ReadbackOnce::texture(target.image.clone()),
            FrameTag {
                frame,
                size: target.size,
            },
        ));
    }
}

fn receive_frame(
    done: On<ReadbackComplete>,
    tags: Query<&FrameTag>,
    mut captured: ResMut<Captured>,
    mut commands: Commands,
) {
    let Ok(&FrameTag { frame, size }) = tags.get(done.entity) else {
        return;
    };
    commands.entity(done.entity).despawn();
    match unpad_rows(&done.data, size.x, size.y, 4) {
        Some(rgba) => captured.0.push((frame, size, rgba)),
        None => warn!("export: frame {frame} has the wrong size"),
    }
}

/// The path of frame `i`: `DIR/frame_000123.png` (ffmpeg's `frame_%06d.png`).
pub fn frame_path(dir: &Path, i: u64) -> PathBuf {
    dir.join(format!("frame_{i:06}.png"))
}

/// Encode RGBA as an RGB PNG, fast (the frames are re-encoded into video).
fn write_png(path: &Path, rgba: &[u8], size: UVec2) -> Result<(), String> {
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    PngEncoder::new_with_quality(
        std::io::BufWriter::new(file),
        CompressionType::Fast,
        FilterType::Sub,
    )
    .write_image(&rgb, size.x, size.y, image::ExtendedColorType::Rgb8)
    .map_err(|e| e.to_string())
}

/// What an export did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportReport {
    /// Frames written.
    pub frames: u64,
    /// First and last tick shown.
    pub ticks: (u64, u64),
    /// Checkpoints that matched / compared, and the first divergence.
    pub checksums: (usize, usize, Option<u64>),
    /// Stereo sample frames written to `--export-audio` (0 without it).
    pub audio_frames: u64,
}

/// Render the audio of `ticks` fixed ticks (interleaved stereo), or nothing
/// when the app has no offline audio.
fn render_ticks(app: &App, ticks: u64) -> Vec<f32> {
    let Some(offline) = app.world().get_resource::<OfflineAudio>() else {
        return Vec::new();
    };
    let per_tick = f64::from(offline.sample_rate()) / pinger_core::units::FIXED_TICK_HZ;
    offline.render((ticks as f64 * per_tick).round() as usize)
}

/// Export `rec` as described by `opts.export` (see the [module docs](self)).
pub fn export_frames(
    opts: &LaunchOptions,
    rec: &PingRec,
    path: Option<&Path>,
) -> Result<ExportReport, String> {
    let export: ExportOptions = opts
        .export
        .clone()
        .ok_or_else(|| "export_frames needs --export-frames".to_string())?;
    std::fs::create_dir_all(&export.dir)
        .map_err(|e| format!("cannot create {}: {e}", export.dir.display()))?;
    let mut app = build_viewer_app(opts, rec, path)?;
    app.init_resource::<CaptureNext>()
        .init_resource::<Captured>()
        .add_systems(Last, request_frame)
        .add_observer(receive_frame);
    prepare_manual(&mut app);

    let end = app.world().resource::<ViewedReplay>().end_tick;
    let from = export.from_tick.min(end);
    let to = export.to_tick.unwrap_or(end).min(end).max(from);
    let count = export_frame_count(from, to, export.fps, export.speed);

    let set_ticks = |app: &mut App, n: u32| {
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(n));
    };
    let tick = |app: &App| app.world().resource::<SimTick>().0;

    // Start the clock and let assets load.
    set_ticks(&mut app, 0);
    for _ in 0..WARM_UP_UPDATES {
        update_once(&mut app);
    }
    // Fast-forward to the first frame.
    let started = Instant::now();
    while tick(&app) < from {
        let n = (from - tick(&app)).min(u64::from(FAST_FORWARD_TICKS)) as u32;
        set_ticks(&mut app, n);
        update_once(&mut app);
        // Keep the audio clock with the sim; nothing is kept before `from`.
        render_ticks(&app, u64::from(n));
    }
    let mut wav = match &export.audio {
        Some(path) => {
            let rate = app
                .world()
                .get_resource::<OfflineAudio>()
                .map(OfflineAudio::sample_rate)
                .ok_or_else(|| "the offline audio graph did not start".to_string())?;
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)
                    .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            }
            let spec = hound::WavSpec {
                channels: crate::audio::backend::OFFLINE_CHANNELS as u16,
                sample_rate: rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            Some(
                hound::WavWriter::create(path, spec)
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?,
            )
        }
        None => None,
    };
    let mut audio_frames = 0u64;

    // Encoder threads.
    let (tx, rx) = mpsc::channel::<(u64, UVec2, Vec<u8>)>();
    let rx = Arc::new(Mutex::new(rx));
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8));
    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let handles: Vec<_> = (0..workers)
        .map(|_| {
            let rx = Arc::clone(&rx);
            let errors = Arc::clone(&errors);
            let dir = export.dir.clone();
            std::thread::spawn(move || {
                loop {
                    let job = match rx.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    let Ok((i, size, rgba)) = job else { return };
                    if let Err(e) = write_png(&frame_path(&dir, i), &rgba, size)
                        && let Ok(mut errs) = errors.lock()
                    {
                        errs.push(format!("frame {i}: {e}"));
                    }
                }
            })
        })
        .collect();

    let mut sent = 0u64;
    let send = |app: &mut App, sent: &mut u64| {
        let mut captured = std::mem::take(&mut app.world_mut().resource_mut::<Captured>().0);
        captured.sort_by_key(|c| c.0);
        for job in captured {
            *sent += 1;
            if tx.send(job).is_err() {
                break;
            }
        }
    };
    for i in 0..count {
        let target = export_frame_tick(from, i, export.fps, export.speed).min(to);
        let n = target.saturating_sub(tick(&app)) as u32;
        set_ticks(&mut app, n);
        app.world_mut().resource_mut::<CaptureNext>().0 = Some(i);
        update_once(&mut app);
        if let Some(w) = wav.as_mut() {
            let block = render_ticks(&app, u64::from(n));
            audio_frames += (block.len() / crate::audio::backend::OFFLINE_CHANNELS) as u64;
            for s in block {
                w.write_sample((s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)
                    .map_err(|e| format!("audio: {e}"))?;
            }
        }
        if tick(&app) != target {
            warn!(
                "export: frame {i} shows tick {} instead of {target}",
                tick(&app)
            );
        }
        send(&mut app, &mut sent);
        if i % 300 == 0 {
            info!("export: frame {i}/{count} (tick {})", tick(&app));
        }
    }
    set_ticks(&mut app, 0);
    for _ in 0..FLUSH_UPDATES {
        if sent >= count {
            break;
        }
        update_once(&mut app);
        send(&mut app, &mut sent);
    }
    drop(tx);
    for h in handles {
        let _ = h.join();
    }
    let errs = errors.lock().map(|e| e.clone()).unwrap_or_default();
    if let Some(e) = errs.first() {
        return Err(format!("{} frames failed to write, first: {e}", errs.len()));
    }
    if sent != count {
        return Err(format!(
            "only {sent} of {count} frames came back from the GPU"
        ));
    }
    if let Some(w) = wav {
        w.finalize().map_err(|e| format!("audio: {e}"))?;
    }
    let check = app.world().resource::<ChecksumCheck>();
    info!(
        "export: {count} frames in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    Ok(ExportReport {
        frames: count,
        ticks: (from, to),
        checksums: (check.matched, check.compared, check.first_divergence),
        audio_frames,
    })
}

/// The `pinger --headless gpu --replay FILE --export-frames DIR` entry
/// point. Prints one result line on stdout (a divergence is reported there
/// and on stderr; the frames are still written). Exit codes: 0 written,
/// 1 failed, 2 bad input.
pub fn run_export(opts: &LaunchOptions) -> AppExit {
    let Some(path) = &opts.replay else {
        eprintln!("pinger: --export-frames needs --replay FILE");
        return AppExit::from_code(2);
    };
    let rec = match PingRec::load(path) {
        Ok(rec) => rec,
        Err(err) => {
            eprintln!("pinger: cannot read replay {}: {err}", path.display());
            return AppExit::from_code(2);
        }
    };
    match export_frames(opts, &rec, Some(path)) {
        Ok(r) => {
            println!(
                "export frames={} ticks={}..{} checksums={}/{} audio_frames={}{}",
                r.frames,
                r.ticks.0,
                r.ticks.1,
                r.checksums.0,
                r.checksums.1,
                r.audio_frames,
                r.checksums
                    .2
                    .map_or_else(String::new, |t| format!(" diverged tick={t}"))
            );
            if let Some(t) = r.checksums.2 {
                eprintln!("pinger: warning: the replay diverged at tick {t} while exporting");
            }
            AppExit::Success
        }
        Err(e) => {
            eprintln!("pinger: export failed: {e}");
            AppExit::from_code(1)
        }
    }
}
