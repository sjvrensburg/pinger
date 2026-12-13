//! The spectator map's raster (pure): sector walls at a depth, the true
//! track coloured by depth, ping / impact / dry-click markers, creatures,
//! charges, recorders and the extraction buoy, and the sub,
//! as RGBA pixels (row 0 at the top, north up).
//!
//! Oracle presentation (see the [`viewer`](super) module docs).

use bevy::math::{UVec2, Vec2};
use pinger_core::units::CELL_SIZE_M;
use pinger_core::{CellCoord, PingKind};
use pinger_trench::TrenchSectorVolume;
use pinger_trench::window::{CellRect, sample_strip};

use super::spectator::{MarkerKind, SpectatorLog};
use crate::wave::WaveFocus;

/// Longest side of the map raster, pixels.
pub const MAP_MAX_PX: u32 = 1024;
/// Side of the raster of a map without a sector (the track's bounds).
pub const TRACK_ONLY_PX: u32 = 512;
/// Margin around the track on a map without a sector, metres.
const TRACK_MARGIN_M: f32 = 20.0;
/// A cell this dense or more is drawn as rock.
pub const ROCK_DENSITY: u8 = 128;
/// Redraw the walls once the sub's depth is this far (metres) from the
/// depth they were drawn at.
pub const WALL_REDRAW_M: f32 = 3.0;
/// Smallest depth span the track colours spread over, metres.
const MIN_DEPTH_SPAN_M: f32 = 20.0;

/// Open water at the map's depth.
pub const WATER: [u8; 4] = [10, 46, 66, 255];
/// Rock at the map's depth that is open water at some other depth (the
/// plan of every passage, so the route reads at any depth).
pub const OTHER_DEPTH: [u8; 4] = [36, 42, 46, 255];
/// Rock at every depth.
pub const ROCK: [u8; 4] = [12, 15, 14, 255];
/// Rock touching water (the wall's face).
pub const WALL_FACE: [u8; 4] = [120, 170, 128, 255];
/// Tick ping marker.
pub const TICK_COLOUR: [u8; 4] = [90, 220, 255, 255];
/// Sweep ping marker.
pub const SWEEP_COLOUR: [u8; 4] = [255, 230, 80, 255];
/// Pulse ping marker.
pub const PULSE_COLOUR: [u8; 4] = [255, 90, 230, 255];
/// Hull impact marker.
pub const IMPACT_COLOUR: [u8; 4] = [255, 40, 30, 255];
/// Refused ping (dry click) marker.
pub const DRY_COLOUR: [u8; 4] = [150, 150, 150, 255];
/// The sub.
pub const SUB_COLOUR: [u8; 4] = [255, 255, 255, 255];
/// A creature (a diamond: the Latcher; a double diamond: the Listener).
pub const CREATURE_COLOUR: [u8; 4] = [255, 150, 30, 255];
/// A creature on the hull, or striking.
pub const CREATURE_CONTACT_COLOUR: [u8; 4] = [255, 40, 200, 255];
/// A prey swarm (P6-12): a small ring with a dot grazing, a ring alone
/// fleeing or hiding.
pub const PREY_COLOUR: [u8; 4] = [120, 200, 255, 255];
/// A swarm that was eaten and waits to respawn.
pub const PREY_GONE_COLOUR: [u8; 4] = [60, 80, 110, 255];

/// A clatter charge (P3-07): a dot sinking, a ringed dot clicking, dim spent.
pub const CHARGE_COLOUR: [u8; 4] = [200, 255, 60, 255];
/// A spent clatter charge.
pub const CHARGE_SPENT_COLOUR: [u8; 4] = [90, 110, 50, 255];
/// A flight recorder still on the floor (P6-02).
pub const RECORDER_COLOUR: [u8; 4] = [0, 255, 200, 255];
/// A recorder already aboard.
pub const RECORDER_DONE_COLOUR: [u8; 4] = [40, 110, 95, 255];
/// The extraction buoy (P6-02).
pub const BUOY_COLOUR: [u8; 4] = [255, 170, 210, 255];

/// Where the map's pixels are in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapFrame {
    /// World metres at the bottom-left corner of pixel `(0, size.y - 1)`.
    pub origin: Vec2,
    /// Metres per pixel.
    pub metres_per_px: f32,
    /// Raster size, pixels.
    pub size: UVec2,
}

impl MapFrame {
    /// The whole sector, one pixel per cell (coarser past [`MAP_MAX_PX`]).
    pub fn sector(volume: &TrenchSectorVolume) -> Self {
        let longest = volume.width().max(volume.height());
        let cells_per_px = longest.div_ceil(MAP_MAX_PX).max(1);
        Self {
            origin: Vec2::ZERO,
            metres_per_px: cells_per_px as f32 * CELL_SIZE_M,
            size: UVec2::new(
                volume.width().div_ceil(cells_per_px),
                volume.height().div_ceil(cells_per_px),
            ),
        }
    }

    /// A square frame around every track point (no sector: the sandbox).
    pub fn around_track(log: &SpectatorLog) -> Self {
        let mut lo = Vec2::splat(f32::INFINITY);
        let mut hi = Vec2::splat(f32::NEG_INFINITY);
        for p in log
            .track
            .iter()
            .map(|p| p.pos)
            .chain(log.now.map(|f| f.pos))
        {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        if !lo.is_finite() || !hi.is_finite() {
            lo = Vec2::ZERO;
            hi = Vec2::ZERO;
        }
        let centre = (lo + hi) * 0.5;
        let side = (hi - lo).max_element() + 2.0 * TRACK_MARGIN_M;
        let metres_per_px = (side / TRACK_ONLY_PX as f32).max(0.25);
        let half = metres_per_px * TRACK_ONLY_PX as f32 * 0.5;
        Self {
            origin: centre - Vec2::splat(half),
            metres_per_px,
            size: UVec2::splat(TRACK_ONLY_PX),
        }
    }

    /// Pixel position (fractional, `y` down) of world point `pos`.
    pub fn to_px(&self, pos: Vec2) -> Vec2 {
        let d = (pos - self.origin) / self.metres_per_px;
        Vec2::new(d.x, self.size.y as f32 - d.y)
    }

    /// World metres at the centre of pixel `(x, y)`.
    pub fn to_world(&self, x: u32, y: u32) -> Vec2 {
        self.origin
            + Vec2::new(x as f32 + 0.5, self.size.y as f32 - y as f32 - 0.5) * self.metres_per_px
    }

    /// Bytes of an RGBA raster of this frame.
    pub fn bytes(&self) -> usize {
        self.size.x as usize * self.size.y as usize * 4
    }
}

/// Which cells are open water in at least one slice (`width × height`,
/// row-major, `y` outer): the plan of the whole sector.
pub fn open_anywhere(volume: &TrenchSectorVolume) -> Vec<bool> {
    let (w, h) = (volume.width() as usize, volume.height() as usize);
    let mut open = vec![false; w * h];
    let mut row = vec![TrenchSectorVolume::OUTSIDE; w];
    for slice in 0..volume.slice_count() as i32 {
        for y in 0..h {
            volume.read_row(0, y as i32, slice, &mut row);
            for (o, c) in open[y * w..(y + 1) * w].iter_mut().zip(&row) {
                *o |= c.density < ROCK_DENSITY;
            }
        }
    }
    open
}

/// The sector's walls at `depth`: water, rock and the rock faces touching
/// water; with `plan` ([`open_anywhere`]), rock that is open at another
/// depth is drawn as [`OTHER_DEPTH`].
pub fn raster_walls(
    volume: &TrenchSectorVolume,
    frame: &MapFrame,
    depth: f32,
    plan: Option<&[bool]>,
) -> Vec<u8> {
    let (w, h) = (volume.width(), volume.height());
    let cells = sample_strip(volume, CellRect::new(CellCoord::new(0, 0), w, h), depth);
    let rock = |x: i64, y: i64| -> bool {
        if x < 0 || y < 0 || x >= i64::from(w) || y >= i64::from(h) {
            return true;
        }
        cells[y as usize * w as usize + x as usize].density >= ROCK_DENSITY
    };
    let step = (frame.metres_per_px / CELL_SIZE_M).round().max(1.0) as i64;
    let mut out = Vec::with_capacity(frame.bytes());
    for py in 0..frame.size.y {
        for px in 0..frame.size.x {
            let c = frame.to_world(px, py) / CELL_SIZE_M;
            let (cx, cy) = (c.x.floor() as i64, c.y.floor() as i64);
            let colour = if !rock(cx, cy) {
                WATER
            } else if !rock(cx - step, cy)
                || !rock(cx + step, cy)
                || !rock(cx, cy - step)
                || !rock(cx, cy + step)
            {
                WALL_FACE
            } else if plan.is_some_and(|p| {
                cx >= 0
                    && cy >= 0
                    && cx < i64::from(w)
                    && cy < i64::from(h)
                    && p[cy as usize * w as usize + cx as usize]
            }) {
                OTHER_DEPTH
            } else {
                ROCK
            };
            out.extend_from_slice(&colour);
        }
    }
    out
}

/// Plain water (no sector).
pub fn raster_empty(frame: &MapFrame) -> Vec<u8> {
    WATER.repeat(frame.size.x as usize * frame.size.y as usize)
}

/// The colour of the track at `depth` on a `lo..hi` scale: cyan shallow,
/// green, amber, red deep.
pub fn depth_colour(depth: f32, lo: f32, hi: f32) -> [u8; 4] {
    const STOPS: [[f32; 3]; 4] = [
        [80.0, 210.0, 255.0],
        [110.0, 255.0, 120.0],
        [255.0, 200.0, 60.0],
        [255.0, 70.0, 50.0],
    ];
    let t = if hi > lo {
        ((depth - lo) / (hi - lo)).clamp(0.0, 1.0)
    } else {
        0.0
    } * (STOPS.len() - 1) as f32;
    let i = (t.floor() as usize).min(STOPS.len() - 2);
    let f = t - i as f32;
    let mix = |k: usize| (STOPS[i][k] + (STOPS[i + 1][k] - STOPS[i][k]) * f).round() as u8;
    [mix(0), mix(1), mix(2), 255]
}

/// The depth scale the track colours use: the track's range (and the
/// thermocline, if given), at least [`MIN_DEPTH_SPAN_M`] wide.
pub fn depth_scale(log: &SpectatorLog, thermocline: Option<f32>) -> (f32, f32) {
    let (mut lo, mut hi) = log
        .depth_range()
        .or(log.now.map(|f| (f.depth, f.depth)))
        .unwrap_or((0.0, 0.0));
    if let Some(t) = thermocline {
        lo = lo.min(t);
        hi = hi.max(t);
    }
    let span = hi - lo;
    if span < MIN_DEPTH_SPAN_M {
        let pad = (MIN_DEPTH_SPAN_M - span) * 0.5;
        lo -= pad;
        hi += pad;
    }
    (lo, hi)
}

/// An RGBA raster being drawn on.
struct Canvas<'a> {
    px: &'a mut [u8],
    size: UVec2,
}

impl Canvas<'_> {
    fn put(&mut self, x: i32, y: i32, c: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.size.x as i32 || y >= self.size.y as i32 {
            return;
        }
        let i = (y as usize * self.size.x as usize + x as usize) * 4;
        self.px[i..i + 4].copy_from_slice(&c);
    }

    fn dot(&mut self, at: Vec2, radius: i32, c: [u8; 4]) {
        let (cx, cy) = (at.x.floor() as i32, at.y.floor() as i32);
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy <= radius * radius {
                    self.put(cx + dx, cy + dy, c);
                }
            }
        }
    }

    fn ring(&mut self, at: Vec2, radius: f32, c: [u8; 4]) {
        let steps = (radius * 8.0).ceil().max(8.0) as i32;
        for i in 0..steps {
            let a = i as f32 / steps as f32 * std::f32::consts::TAU;
            let p = at + Vec2::new(a.cos(), a.sin()) * radius;
            self.put(p.x.floor() as i32, p.y.floor() as i32, c);
        }
    }

    fn line(&mut self, a: Vec2, b: Vec2, width: i32, c: [u8; 4]) {
        let steps = (b - a).abs().max_element().ceil().max(1.0) as i32;
        for i in 0..=steps {
            let p = a.lerp(b, i as f32 / steps as f32);
            if width <= 1 {
                self.put(p.x.floor() as i32, p.y.floor() as i32, c);
            } else {
                self.dot(p, width / 2, c);
            }
        }
    }

    fn cross(&mut self, at: Vec2, r: f32, c: [u8; 4]) {
        self.line(at - Vec2::splat(r), at + Vec2::splat(r), 2, c);
        self.line(at + Vec2::new(-r, r), at + Vec2::new(r, -r), 2, c);
    }

    /// A diamond outline of half-diagonal `r` pixels.
    fn diamond(&mut self, at: Vec2, r: f32, c: [u8; 4]) {
        let (n, e, s, w) = (
            at + Vec2::new(0.0, -r),
            at + Vec2::new(r, 0.0),
            at + Vec2::new(0.0, r),
            at + Vec2::new(-r, 0.0),
        );
        self.line(n, e, 1, c);
        self.line(e, s, 1, c);
        self.line(s, w, 1, c);
        self.line(w, n, 1, c);
    }

    /// A filled triangle pointing along `dir` (pixel space, `y` down).
    fn arrow(&mut self, at: Vec2, dir: Vec2, len: f32, c: [u8; 4]) {
        let f = dir.try_normalize().unwrap_or(Vec2::NEG_Y);
        let side = Vec2::new(-f.y, f.x);
        let tip = at + f * len;
        let l = at - f * len * 0.6 + side * len * 0.6;
        let r = at - f * len * 0.6 - side * len * 0.6;
        let lo = tip.min(l).min(r).floor();
        let hi = tip.max(l).max(r).ceil();
        let edge = |p: Vec2, a: Vec2, b: Vec2| (b - a).perp_dot(p - a);
        for y in lo.y as i32..=hi.y as i32 {
            for x in lo.x as i32..=hi.x as i32 {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let (e0, e1, e2) = (edge(p, tip, l), edge(p, l, r), edge(p, r, tip));
                if (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0) {
                    self.put(x, y, c);
                }
            }
        }
    }
}

/// Map-space direction (pixels, `y` down) of a world direction (`y` north).
fn px_dir(world: Vec2) -> Vec2 {
    Vec2::new(world.x, -world.y)
}

/// Draw the track (coloured by depth on `scale`), the markers and the sub
/// over `base` (a raster of `frame`).
pub fn draw_log(base: &[u8], frame: &MapFrame, log: &SpectatorLog, scale: (f32, f32)) -> Vec<u8> {
    let mut px = base.to_vec();
    let mut canvas = Canvas {
        px: &mut px,
        size: frame.size,
    };
    for pair in log.track.windows(2) {
        let c = depth_colour((pair[0].depth + pair[1].depth) * 0.5, scale.0, scale.1);
        canvas.line(frame.to_px(pair[0].pos), frame.to_px(pair[1].pos), 2, c);
    }
    for m in &log.markers {
        let at = frame.to_px(m.pos);
        match m.kind {
            MarkerKind::Ping { kind, heading } => match kind {
                PingKind::Tick => canvas.ring(at, 2.5, TICK_COLOUR),
                PingKind::Sweep => {
                    canvas.line(at, at + px_dir(heading) * 9.0, 1, SWEEP_COLOUR);
                    canvas.dot(at, 1, SWEEP_COLOUR);
                }
                PingKind::Pulse => {
                    canvas.ring(at, 6.0, PULSE_COLOUR);
                    canvas.ring(at, 3.0, PULSE_COLOUR);
                }
            },
            MarkerKind::Impact { .. } => canvas.cross(at, 4.0, IMPACT_COLOUR),
            MarkerKind::DryClick { .. } => canvas.ring(at, 4.0, DRY_COLOUR),
        }
    }
    for c in &log.charges {
        let at = frame.to_px(c.pos);
        match c.state {
            "spent" => canvas.dot(at, 1, CHARGE_SPENT_COLOUR),
            "armed" => {
                canvas.ring(at, 4.0, CHARGE_COLOUR);
                canvas.dot(at, 1, CHARGE_COLOUR);
            }
            _ => canvas.dot(at, 1, CHARGE_COLOUR),
        }
    }
    if let Some((pos, _)) = log.buoy {
        let at = frame.to_px(pos);
        canvas.ring(at, 8.0, BUOY_COLOUR);
        canvas.ring(at, 5.0, BUOY_COLOUR);
        canvas.dot(at, 1, BUOY_COLOUR);
    }
    for r in &log.recorders {
        let at = frame.to_px(r.pos);
        match r.state {
            "recovered" => canvas.ring(at, 4.0, RECORDER_DONE_COLOUR),
            "working" => {
                canvas.ring(at, 6.0, RECORDER_COLOUR);
                canvas.dot(at, 2, RECORDER_COLOUR);
            }
            _ => {
                canvas.ring(at, 4.0, RECORDER_COLOUR);
                canvas.dot(at, 2, RECORDER_COLOUR);
            }
        }
    }
    for p in &log.prey {
        let at = frame.to_px(p.pos);
        match p.state {
            "gone" => canvas.ring(at, 3.0, PREY_GONE_COLOUR),
            "graze" => {
                canvas.ring(at, 3.0, PREY_COLOUR);
                canvas.dot(at, 1, PREY_COLOUR);
            }
            _ => canvas.ring(at, 3.0, PREY_COLOUR),
        }
    }
    for c in &log.creatures {
        let at = frame.to_px(c.pos);
        let colour = if matches!(c.state, "attached" | "attack") {
            CREATURE_CONTACT_COLOUR
        } else {
            CREATURE_COLOUR
        };
        canvas.diamond(at, 4.0, colour);
        if c.species == crate::ai::Species::Listener {
            canvas.diamond(at, 7.0, colour);
        }
    }
    if let Some(WaveFocus { pos, heading, .. }) = log.now {
        let at = frame.to_px(pos);
        canvas.arrow(at, px_dir(heading), 7.0, [0, 0, 0, 255]);
        canvas.arrow(at, px_dir(heading), 5.0, SUB_COLOUR);
    }
    px
}

/// The part of the map (pixels, `min`/`max`) a follow view shows: a square
/// of `side` pixels centred on the sub, kept inside the raster.
pub fn follow_rect(frame: &MapFrame, at: Vec2, side: f32) -> (Vec2, Vec2) {
    let size = frame.size.as_vec2();
    let side = side.min(size.x).min(size.y).max(1.0);
    let c = frame.to_px(at);
    let min = (c - Vec2::splat(side * 0.5)).clamp(Vec2::ZERO, size - Vec2::splat(side));
    (min, min + Vec2::splat(side))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::spectator::{Marker, TrackPoint};
    use pinger_core::Cell;

    fn pixel(px: &[u8], frame: &MapFrame, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * frame.size.x as usize + x as usize) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    }

    #[test]
    fn frames_map_world_to_pixels_north_up() {
        let v = TrenchSectorVolume::solid(512, 256, 2, 3000.0);
        let f = MapFrame::sector(&v);
        assert_eq!((f.size, f.metres_per_px), (UVec2::new(512, 256), 1.0));
        assert_eq!(f.to_px(Vec2::new(10.0, 0.0)), Vec2::new(10.0, 256.0));
        assert_eq!(f.to_px(Vec2::new(0.0, 256.0)), Vec2::new(0.0, 0.0));
        assert_eq!(f.to_world(0, 255), Vec2::new(0.5, 0.5));
        let big = TrenchSectorVolume::solid(3000, 1000, 1, 0.0);
        let f = MapFrame::sector(&big);
        assert_eq!((f.size, f.metres_per_px), (UVec2::new(1000, 334), 3.0));
    }

    #[test]
    fn walls_have_faces_and_water() {
        let mut v = TrenchSectorVolume::solid(64, 64, 2, 100.0);
        v.fill_box(
            bevy::math::IVec3::new(16, 16, 0),
            bevy::math::IVec3::new(47, 47, 1),
            Cell::WATER,
        );
        // A second, deeper hole that is rock at 100 m (the box's max is
        // exclusive: slice 1 only).
        v.fill_box(
            bevy::math::IVec3::new(50, 50, 1),
            bevy::math::IVec3::new(55, 55, 2),
            Cell::WATER,
        );
        let f = MapFrame::sector(&v);
        let px = raster_walls(&v, &f, 100.0, None);
        assert_eq!(px.len(), f.bytes());
        // World (32, 32) is water; (15, 32) the west wall's face; (2, 32) rock.
        let at = |x: f32, y: f32| {
            let p = f.to_px(Vec2::new(x, y));
            pixel(&px, &f, p.x as u32, p.y as u32)
        };
        assert_eq!(at(32.5, 32.5), WATER);
        assert_eq!(at(15.5, 32.5), WALL_FACE);
        assert_eq!(at(2.5, 32.5), ROCK);
        assert_eq!(at(52.5, 52.5), ROCK);
        let plan = open_anywhere(&v);
        let px = raster_walls(&v, &f, 100.0, Some(&plan));
        let at = |x: f32, y: f32| {
            let p = f.to_px(Vec2::new(x, y));
            pixel(&px, &f, p.x as u32, p.y as u32)
        };
        assert_eq!(at(52.5, 52.5), OTHER_DEPTH, "open deeper down");
        assert_eq!(at(2.5, 32.5), ROCK);
        assert_eq!(at(32.5, 32.5), WATER);
    }

    #[test]
    fn depth_colours_run_cyan_to_red() {
        assert_eq!(depth_colour(0.0, 0.0, 30.0), [80, 210, 255, 255]);
        assert_eq!(depth_colour(30.0, 0.0, 30.0), [255, 70, 50, 255]);
        assert_eq!(depth_colour(99.0, 0.0, 30.0), [255, 70, 50, 255]);
        assert_eq!(depth_colour(5.0, 5.0, 5.0), [80, 210, 255, 255]);
        let log = SpectatorLog {
            track: vec![
                TrackPoint {
                    tick: 1,
                    pos: Vec2::ZERO,
                    depth: 3040.0,
                },
                TrackPoint {
                    tick: 2,
                    pos: Vec2::ZERO,
                    depth: 3045.0,
                },
            ],
            ..Default::default()
        };
        assert_eq!(depth_scale(&log, None), (3032.5, 3052.5));
        assert_eq!(depth_scale(&log, Some(3100.0)), (3040.0, 3100.0));
    }

    #[test]
    fn track_markers_and_sub_are_drawn() {
        let f = MapFrame {
            origin: Vec2::ZERO,
            metres_per_px: 1.0,
            size: UVec2::splat(64),
        };
        let log = SpectatorLog {
            track: vec![
                TrackPoint {
                    tick: 1,
                    pos: Vec2::new(10.0, 10.0),
                    depth: 0.0,
                },
                TrackPoint {
                    tick: 2,
                    pos: Vec2::new(50.0, 10.0),
                    depth: 0.0,
                },
            ],
            markers: vec![
                Marker {
                    tick: 1,
                    pos: Vec2::new(30.0, 40.0),
                    depth: 0.0,
                    kind: MarkerKind::Impact {
                        speed: 1.0,
                        damage_pct: 0.0,
                    },
                },
                Marker {
                    tick: 1,
                    pos: Vec2::new(10.0, 50.0),
                    depth: 0.0,
                    kind: MarkerKind::Ping {
                        kind: PingKind::Pulse,
                        heading: Vec2::Y,
                    },
                },
            ],
            now: Some(WaveFocus {
                pos: Vec2::new(50.0, 30.0),
                heading: Vec2::Y,
                depth: 0.0,
            }),
            creatures: vec![crate::viewer::spectator::CreatureMark {
                id: 1,
                species: crate::ai::Species::Latcher,
                pos: Vec2::new(20.0, 20.0),
                depth: 0.0,
                state: "hunt",
            }],
            prey: vec![
                crate::viewer::spectator::PreyMark {
                    id: 1,
                    pos: Vec2::new(55.0, 40.0),
                    depth: 0.0,
                    state: "graze",
                    members: 24,
                },
                crate::viewer::spectator::PreyMark {
                    id: 2,
                    pos: Vec2::new(40.0, 30.0),
                    depth: 0.0,
                    state: "gone",
                    members: 0,
                },
            ],
            charges: vec![crate::viewer::spectator::ChargeMark {
                index: 0,
                pos: Vec2::new(40.0, 50.0),
                depth: 0.0,
                state: "armed",
            }],
            recorders: vec![crate::viewer::spectator::RecorderMark {
                index: 0,
                pos: Vec2::new(50.0, 50.0),
                depth: 0.0,
                state: "waiting",
            }],
            buoy: Some((Vec2::new(12.0, 30.0), 0.0)),
            generation: 1,
        };
        let base = raster_empty(&f);
        let px = draw_log(&base, &f, &log, (0.0, 10.0));
        // Track along y = 10 m: pixel row 54.
        assert_eq!(pixel(&px, &f, 30, 54), depth_colour(0.0, 0.0, 10.0));
        assert_eq!(pixel(&px, &f, 30, 24), IMPACT_COLOUR, "the X's centre");
        assert_eq!(pixel(&px, &f, 16, 14), PULSE_COLOUR, "the outer ring");
        assert_eq!(pixel(&px, &f, 50, 32), SUB_COLOUR);
        // The creature's diamond: its north corner 4 px above (20, 20) m.
        assert_eq!(pixel(&px, &f, 20, 40), CREATURE_COLOUR);
        // The armed charge: a dot at (40, 50) m.
        assert_eq!(pixel(&px, &f, 40, 14), CHARGE_COLOUR);
        // The waiting recorder: a dot at (50, 50) m; the buoy's centre at (12, 30) m.
        assert_eq!(pixel(&px, &f, 50, 14), RECORDER_COLOUR);
        assert_eq!(pixel(&px, &f, 12, 34), BUOY_COLOUR);
        // A grazing swarm: a dot at (55, 40) m; an eaten one: a dim ring
        // through 3 px east of (40, 30) m.
        assert_eq!(pixel(&px, &f, 55, 24), PREY_COLOUR);
        assert_eq!(pixel(&px, &f, 43, 34), PREY_GONE_COLOUR);
        assert_eq!(pixel(&px, &f, 2, 2), WATER);
    }

    #[test]
    fn follow_rect_stays_inside() {
        let f = MapFrame {
            origin: Vec2::ZERO,
            metres_per_px: 1.0,
            size: UVec2::splat(512),
        };
        assert_eq!(
            follow_rect(&f, Vec2::new(256.0, 256.0), 100.0),
            (Vec2::splat(206.0), Vec2::splat(306.0))
        );
        assert_eq!(
            follow_rect(&f, Vec2::new(0.0, 0.0), 100.0),
            (Vec2::new(0.0, 412.0), Vec2::new(100.0, 512.0))
        );
    }
}
