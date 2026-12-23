//! Moss's talking-head clips on the comms screen (2026-12-18).
//!
//! While Moss says a voiced line ([`MossComms`](crate::perception::MossComms))
//! whose clip is baked, the comms picture shows the clip's frames in place
//! of the still, through the same slow-scan shader (so a weak link still
//! tears it and a lost one freezes it). A clip is one PNG sheet,
//! `assets/art/comms/clips/<line id>.png`: frames of [`FRAME_SIZE`] laid out
//! [`PER_ROW`] to a row, left to right then top to bottom, played at
//! [`CLIP_FPS`] (`scripts/bake-moss-clips.sh` makes them). A missing or bad
//! sheet leaves the still; nothing else depends on it.
//!
//! Between lines Moss is not frozen (Q287): now and then one of his silent
//! idle loops (`moss_lines.ron` `idle`) plays, [`idle_at`] picks which and
//! when from the dive's ticks alone.
//!
//! Presentation only: the frame shown follows the fixed tick of the line's
//! start, so a replay shows the same frames.

use std::collections::BTreeMap;
use std::path::Path;

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::flow::GameText;
use crate::perception::MossIdle;

/// The sheets, under `assets/`.
pub const CLIP_DIR: &str = "art/comms/clips";
/// One frame's size, pixels.
pub const FRAME_SIZE: UVec2 = UVec2::new(160, 120);
/// Frames to a row of the sheet.
pub const PER_ROW: u32 = 10;
/// Frames a second.
pub const CLIP_FPS: f32 = 10.0;

/// One clip's frames, RGBA8 each.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClipFrames(pub Vec<Vec<u8>>);

/// Every baked clip, by line id. Loaded at startup.
#[derive(Resource, Debug, Clone, Default)]
pub struct ClipSheets(pub BTreeMap<String, ClipFrames>);

/// The live picture a clip is copied into, and what it shows.
#[derive(Resource, Debug, Clone)]
pub struct ClipPicture {
    /// The image the comms material binds while a clip plays.
    pub image: Handle<Image>,
    /// The clip and frame in it now.
    pub shown: Option<(String, u32)>,
}

/// The frames of `sheet` (RGBA8, `width` pixels wide): up to `frames` of
/// [`FRAME_SIZE`], [`PER_ROW`] to a row. Stops at the sheet's edge.
pub fn cut_frames(sheet: &[u8], width: u32, height: u32, frames: u32) -> ClipFrames {
    let (fw, fh) = (FRAME_SIZE.x, FRAME_SIZE.y);
    let mut out = Vec::new();
    for i in 0..frames {
        let (x0, y0) = ((i % PER_ROW) * fw, (i / PER_ROW) * fh);
        if x0 + fw > width || y0 + fh > height {
            break;
        }
        let mut f = Vec::with_capacity((fw * fh * 4) as usize);
        for y in y0..y0 + fh {
            let row = ((y * width + x0) * 4) as usize;
            f.extend_from_slice(&sheet[row..row + (fw * 4) as usize]);
        }
        out.push(f);
    }
    ClipFrames(out)
}

/// The frame to show `elapsed_s` into a clip of `frames`.
pub fn frame_at(elapsed_s: f32, frames: u32) -> u32 {
    ((elapsed_s.max(0.0) * CLIP_FPS) as u32).min(frames.saturating_sub(1))
}

/// A small, fixed integer hash (splitmix64): the idle schedule's dice,
/// a function of the tick only, so a replay shows the same loops.
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// The idle loop playing at `tick` of a dive that began on `dive_tick`, if
/// any: its index in `idle.clips` and the tick it started. Loops start
/// `min_gap_s..=max_gap_s` apart (the first one that far into the dive), each
/// gap and each pick drawn from [`mix`] of the previous start. `hz` is the
/// fixed tick rate. Whether Moss is speaking is the caller's business: a line
/// always wins.
pub fn idle_at(tick: u64, dive_tick: u64, idle: &MossIdle, hz: u64) -> Option<(usize, u64)> {
    if idle.clips.is_empty() || idle.max_gap_s == 0 || tick < dive_tick {
        return None;
    }
    let (lo, hi) = (
        u64::from(idle.min_gap_s.min(idle.max_gap_s)),
        u64::from(idle.max_gap_s),
    );
    let gap = |from: u64| (lo + mix(from) % (hi - lo + 1)) * hz;
    let mut start = dive_tick + gap(dive_tick);
    if start > tick {
        return None;
    }
    loop {
        let next = start + gap(start);
        if next > tick {
            break;
        }
        start = next;
    }
    let which = (mix(start ^ 0x5eed) % idle.clips.len() as u64) as usize;
    let frames = u64::from(idle.clips[which].frames);
    let len = (frames * hz).div_ceil(CLIP_FPS as u64);
    (tick < start + len).then_some((which, start))
}

/// Read the sheet of every line that has one, and of every idle loop, in
/// `dir` (`.../clips`).
pub fn load_sheets(dir: &Path, text: &GameText) -> ClipSheets {
    let mut sheets = BTreeMap::new();
    let lines = text
        .moss
        .lines
        .iter()
        .map(|l| (&l.id, l.frames))
        .chain(text.moss.idle.clips.iter().map(|c| (&c.id, c.frames)));
    for (id, frames) in lines.filter(|(_, f)| *f > 0) {
        let line = Named { id, frames };
        let path = dir.join(format!("{}.png", line.id));
        let decoded = crate::files::read(&path)
            .map_err(image::ImageError::from)
            .and_then(|b| image::load_from_memory(&b));
        match decoded {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let frames = cut_frames(rgba.as_raw(), rgba.width(), rgba.height(), line.frames);
                if frames.0.is_empty() {
                    warn!("comms clip {}: no whole frame in the sheet", path.display());
                } else {
                    sheets.insert(line.id.clone(), frames);
                }
            }
            Err(e) => warn!("comms clip {}: {e}; the still stays", path.display()),
        }
    }
    ClipSheets(sheets)
}

struct Named<'a> {
    id: &'a String,
    frames: u32,
}

/// The live picture, black.
pub fn live_image() -> Image {
    let mut image = Image::new(
        Extent3d {
            width: FRAME_SIZE.x,
            height: FRAME_SIZE.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0; (FRAME_SIZE.x * FRAME_SIZE.y * 4) as usize],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// `Startup`: the sheets and the live picture.
pub(super) fn load_clips(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    text: Option<Res<GameText>>,
) {
    let dir = crate::files::base_path().join("assets").join(CLIP_DIR);
    let fallback;
    let text = match text.as_deref() {
        Some(t) => t,
        None => {
            fallback = GameText::default();
            &fallback
        }
    };
    commands.insert_resource(load_sheets(&dir, text));
    commands.insert_resource(ClipPicture {
        image: images.add(live_image()),
        shown: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_cut_row_by_row_from_the_sheet() {
        let (w, h) = (FRAME_SIZE.x * PER_ROW, FRAME_SIZE.y * 2);
        // Each pixel's red is its frame number.
        let mut sheet = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let n = (y / FRAME_SIZE.y) * PER_ROW + x / FRAME_SIZE.x;
                sheet[((y * w + x) * 4) as usize] = n as u8;
            }
        }
        let f = cut_frames(&sheet, w, h, 13);
        assert_eq!(f.0.len(), 13);
        for (i, frame) in f.0.iter().enumerate() {
            assert_eq!(frame.len(), (FRAME_SIZE.x * FRAME_SIZE.y * 4) as usize);
            assert!(frame.chunks(4).all(|p| p[0] == i as u8), "frame {i}");
        }
        // More frames asked for than the sheet holds: only the whole ones.
        assert_eq!(cut_frames(&sheet, w, h, 50).0.len(), 20);
    }

    #[test]
    fn the_frame_follows_the_line_and_holds_the_last() {
        assert_eq!(frame_at(0.0, 30), 0);
        assert_eq!(frame_at(0.35, 30), 3);
        assert_eq!(frame_at(99.0, 30), 29);
        assert_eq!(frame_at(1.0, 0), 0);
    }

    #[test]
    fn idle_loops_come_now_and_then_and_the_same_on_a_replay() {
        use crate::perception::MossIdleClip;
        let hz = 60;
        let idle = MossIdle {
            min_gap_s: 30,
            max_gap_s: 90,
            clips: (0..4)
                .map(|i| MossIdleClip {
                    id: format!("idle_{i}"),
                    frames: 40,
                })
                .collect(),
        };
        let dive = 1000;
        let mut starts = Vec::new();
        let mut picks = std::collections::BTreeSet::new();
        for t in dive..dive + 20 * 60 * hz {
            if let Some((which, start)) = idle_at(t, dive, &idle, hz) {
                assert!(t - start < 4 * hz, "a loop lasts its 40 frames");
                if starts.last() != Some(&start) {
                    starts.push(start);
                    picks.insert(which);
                }
            }
        }
        assert!(starts[0] - dive >= 30 * hz, "not in the first half minute");
        for w in starts.windows(2) {
            let gap = w[1] - w[0];
            assert!((30 * hz..=90 * hz).contains(&gap), "gap {gap}");
        }
        assert!(
            (13..=40).contains(&starts.len()),
            "{} loops in 20 min",
            starts.len()
        );
        assert!(picks.len() > 1, "more than one loop is used");
        // A pure function of the ticks: the same again.
        let again: Vec<_> = (dive..dive + 600 * hz)
            .filter_map(|t| idle_at(t, dive, &idle, hz))
            .collect();
        let first: Vec<_> = (dive..dive + 600 * hz)
            .filter_map(|t| idle_at(t, dive, &idle, hz))
            .collect();
        assert_eq!(again, first);
        assert_eq!(
            idle_at(dive + 100 * hz, dive, &MossIdle::default(), hz),
            None
        );
    }

    #[test]
    fn every_shipped_clip_and_idle_loop_loads() {
        let text = GameText::default();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets")
            .join(CLIP_DIR);
        let sheets = load_sheets(&dir, &text);
        for l in text.moss.lines.iter().filter(|l| l.frames > 0) {
            let got = sheets.0.get(&l.id).map(|f| f.0.len() as u32);
            assert_eq!(got, Some(l.frames), "{}", l.id);
        }
        assert!(!text.moss.idle.clips.is_empty());
        for c in &text.moss.idle.clips {
            let got = sheets.0.get(&c.id).map(|f| f.0.len() as u32);
            assert_eq!(got, Some(c.frames), "{}", c.id);
        }
    }
}
