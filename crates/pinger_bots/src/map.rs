//! A crude occupancy map built only from what the pilot perceives: the
//! scope's phosphor and the fathometer.
//!
//! # Frame
//! The bot's dead-reckoned frame ([`Xy`]: metres east and north of the start),
//! in square cells of [`MapConfig::cell_m`], one layer per depth band of
//! [`MapConfig::band_m`] (the scope shows the active slice at the sub's
//! depth, so what is rock at 3040 m says nothing about 3070 m).
//!
//! # Reading the scope
//! The scope frame ([`ScopeFrame`]) is centred on the sub. In the green
//! (active slice) plane a fresh ping lights the water it crosses dimly and
//! the rock it strikes brightly: measured in the test sector, open water
//! glows at bytes ~5–45 and rock returns at ~60–130, fading over ~2 s. So a
//! green byte of at least [`MapConfig::wall_min`] marks rock, a lit byte below
//! it marks water, and an unlit one says nothing. Each cell remembers when it
//! was last seen as rock and as water; rock seen recently wins (a fading
//! return passes through "water" brightness), unless water was seen there
//! well after the rock (dead-reckoning drift, a better look).
//!
//! A creature glows in the green plane too, but in its own colour (the
//! contact plane, Q303): it is no rock and moves on, so its pixels say
//! nothing about the cave. (Until Q334 they were read as walls; an eel that
//! swims through its own echo drew a new one with every look.)
//!
//! The amber (ghost) plane shows rock edges 15 m above and below; the map
//! keeps none of it, but [`ScopeView::points`] lets the pilot look for a
//! shaft's rim in it.
//!
//! # The fathometer
//! Every observation records the ceiling and floor depths straight above and
//! below the sub in a 2D column layer ([`OccupancyMap::column`]): where the
//! floor drops away is a shaft.

use std::collections::BTreeMap;

use pinger_agent_protocol::{FathometerFrame, ScopeFrame};

use crate::geom::Xy;

/// Map resolution and how scope bytes are read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapConfig {
    /// Cell side, metres.
    pub cell_m: f32,
    /// Depth band of one layer, metres.
    pub band_m: f32,
    /// Rock older than this is forgotten, game seconds.
    pub memory_s: f32,
    /// Water seen this long after rock in a cell clears the rock, seconds.
    pub clear_after_s: f32,
    /// Green bytes at or above this are rock.
    pub wall_min: u8,
    /// Lit green bytes at or above this (and below `wall_min`) are water.
    pub open_min: u8,
    /// Ignore rock within this radius of the sub (the ping's own source
    /// glows bright), metres.
    pub self_radius_m: f32,
}

impl Default for MapConfig {
    fn default() -> Self {
        Self {
            cell_m: 2.0,
            band_m: 5.0,
            memory_s: 90.0,
            clear_after_s: 20.0,
            wall_min: 60,
            open_min: 5,
            self_radius_m: 5.0,
        }
    }
}

/// What the map knows about a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Occupancy {
    /// Never seen (or forgotten).
    Unknown,
    /// Seen as water.
    Open,
    /// Seen as rock.
    Wall,
}

/// What a straight look along the map found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clearance {
    /// Metres of non-rock water ahead, up to the look distance.
    pub free_m: f32,
    /// Fraction of the looked-at samples that were unknown.
    pub unknown_frac: f32,
}

/// A fathometer reading kept in the column layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColumnReading {
    /// Ceiling depth, metres (`None`: open or out of range).
    pub ceiling_m: Option<f32>,
    /// Floor depth, metres.
    pub floor_m: Option<f32>,
    /// Game time of the reading.
    pub t_s: f32,
}

const CHUNK: i32 = 16;

#[derive(Debug, Clone, Copy)]
struct Evidence {
    wall_t: f32,
    open_t: f32,
}

const NEVER: f32 = f32::NEG_INFINITY;
const EMPTY: Evidence = Evidence {
    wall_t: NEVER,
    open_t: NEVER,
};

type Chunk = Box<[Evidence; (CHUNK * CHUNK) as usize]>;

/// The occupancy map. See the [module docs](self).
#[derive(Debug, Clone, Default)]
pub struct OccupancyMap {
    config: MapConfig,
    chunks: BTreeMap<(i32, i32, i32), Chunk>,
    columns: BTreeMap<(i32, i32), ColumnReading>,
}

/// Counts from one scope frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScopeStats {
    /// Pixels read as rock.
    pub wall_px: u32,
    /// Pixels read as water.
    pub open_px: u32,
}

impl OccupancyMap {
    /// An empty map.
    pub fn new(config: MapConfig) -> Self {
        Self {
            config,
            ..Default::default()
        }
    }

    /// The configuration.
    pub fn config(&self) -> &MapConfig {
        &self.config
    }

    /// Depth band of `depth_m`.
    pub fn band(&self, depth_m: f32) -> i32 {
        (depth_m / self.config.band_m).floor() as i32
    }

    fn cell(&self, p: Xy) -> (i32, i32) {
        (
            (p.x / self.config.cell_m).floor() as i32,
            (p.y / self.config.cell_m).floor() as i32,
        )
    }

    fn slot(band: i32, (cx, cy): (i32, i32)) -> ((i32, i32, i32), usize) {
        let key = (band, cx.div_euclid(CHUNK), cy.div_euclid(CHUNK));
        let idx = cy.rem_euclid(CHUNK) * CHUNK + cx.rem_euclid(CHUNK);
        (key, idx as usize)
    }

    fn evidence(&self, band: i32, c: (i32, i32)) -> Evidence {
        let (key, idx) = Self::slot(band, c);
        self.chunks.get(&key).map_or(EMPTY, |ch| ch[idx])
    }

    fn evidence_mut(&mut self, band: i32, c: (i32, i32)) -> &mut Evidence {
        let (key, idx) = Self::slot(band, c);
        &mut self
            .chunks
            .entry(key)
            .or_insert_with(|| Box::new([EMPTY; (CHUNK * CHUNK) as usize]))[idx]
    }

    /// Record rock at `p` (e.g. where the hull just hit).
    pub fn mark_wall(&mut self, p: Xy, depth_m: f32, t_s: f32) {
        let band = self.band(depth_m);
        let c = self.cell(p);
        self.evidence_mut(band, c).wall_t = t_s;
    }

    fn mark(&mut self, band: i32, p: Xy, wall: bool, t_s: f32) {
        let c = self.cell(p);
        let e = self.evidence_mut(band, c);
        if wall {
            e.wall_t = t_s;
        } else {
            e.open_t = t_s;
        }
    }

    /// Read the green plane of `frame`, taken with the sub at `sub` and
    /// `depth_m`, into the layer of that depth.
    pub fn integrate_scope(
        &mut self,
        frame: &ScopeFrame,
        sub: Xy,
        depth_m: f32,
        t_s: f32,
    ) -> ScopeStats {
        let mut stats = ScopeStats::default();
        if !frame.is_consistent() {
            return stats;
        }
        let view = ScopeView::new(frame);
        let band = self.band(depth_m);
        let cfg = self.config;
        let quarter = view.metres_per_px / 4.0;
        let n = frame.size as usize;
        for (i, &q) in frame.green.iter().enumerate() {
            // A creature, not the cave (`green` holds its pixels too).
            let creature = frame.contact.get(i).is_some_and(|&c| c > 0 && c >= q);
            if q < cfg.open_min || creature {
                continue;
            }
            let (col, row) = ((i % n) as u32, (i / n) as u32);
            let off = view.offset(col, row);
            let mut wall = q >= cfg.wall_min;
            if wall && off.length() < cfg.self_radius_m {
                wall = false;
            }
            if wall {
                stats.wall_px += 1;
            } else {
                stats.open_px += 1;
            }
            // Splat the pixel over every cell it covers (pixels are larger
            // than cells).
            for (dx, dy) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                let p = sub + off + view.rotate(Xy::new(dx * quarter, dy * quarter));
                self.mark(band, p, wall, t_s);
            }
        }
        stats
    }

    /// Record the fathometer's latest sounding at `sub`.
    pub fn integrate_fathometer(&mut self, fath: &FathometerFrame, sub: Xy, t_s: f32) {
        if let Some(s) = fath.trace.last() {
            let c = self.cell(sub);
            self.columns.insert(
                c,
                ColumnReading {
                    ceiling_m: s.ceiling_m,
                    floor_m: s.floor_m,
                    t_s,
                },
            );
        }
    }

    /// The last fathometer reading taken in `p`'s cell.
    pub fn column(&self, p: Xy) -> Option<ColumnReading> {
        self.columns.get(&self.cell(p)).copied()
    }

    /// What the map knows at `p`, `depth_m`, at game time `t_s`.
    pub fn occupancy(&self, p: Xy, depth_m: f32, t_s: f32) -> Occupancy {
        let e = self.evidence(self.band(depth_m), self.cell(p));
        let cfg = &self.config;
        let wall_fresh = e.wall_t >= t_s - cfg.memory_s;
        if wall_fresh && e.open_t - e.wall_t < cfg.clear_after_s {
            Occupancy::Wall
        } else if e.open_t > NEVER || e.wall_t > NEVER {
            Occupancy::Open
        } else {
            Occupancy::Unknown
        }
    }

    /// Look from `from` along `bearing_deg` for up to `look_m` metres, with
    /// rock within `inflate_m` either side of the line counting as in the
    /// way (the hull's half-beam plus a margin).
    pub fn clearance(
        &self,
        from: Xy,
        bearing_deg: f32,
        depth_m: f32,
        t_s: f32,
        look_m: f32,
        inflate_m: f32,
    ) -> Clearance {
        let dir = Xy::from_bearing(bearing_deg, 1.0);
        let side = Xy::from_bearing(bearing_deg + 90.0, inflate_m);
        let step = (self.config.cell_m / 2.0).max(0.25);
        let mut d = step;
        let mut samples = 0u32;
        let mut unknown = 0u32;
        while d <= look_m {
            let p = from + dir.scale(d);
            samples += 1;
            let centre = self.occupancy(p, depth_m, t_s);
            if centre == Occupancy::Unknown {
                unknown += 1;
            }
            let blocked = centre == Occupancy::Wall
                || self.occupancy(p + side, depth_m, t_s) == Occupancy::Wall
                || self.occupancy(p - side, depth_m, t_s) == Occupancy::Wall;
            if blocked {
                return Clearance {
                    free_m: (d - step).max(0.0),
                    unknown_frac: unknown as f32 / samples as f32,
                };
            }
            d += step;
        }
        Clearance {
            free_m: look_m,
            unknown_frac: if samples == 0 {
                1.0
            } else {
                unknown as f32 / samples as f32
            },
        }
    }

    /// Number of layers' chunks in memory (for tests and logs).
    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }
}

/// Pixel geometry of a [`ScopeFrame`]: where each pixel is relative to the
/// sub, in either orientation.
#[derive(Debug, Clone, Copy)]
pub struct ScopeView<'a> {
    frame: &'a ScopeFrame,
    /// Metres per pixel side.
    pub metres_per_px: f32,
    up_deg: f32,
}

impl<'a> ScopeView<'a> {
    /// The view of `frame`.
    pub fn new(frame: &'a ScopeFrame) -> Self {
        Self {
            frame,
            metres_per_px: frame.metres_per_px,
            up_deg: frame.up_deg,
        }
    }

    /// An image-frame offset (right, up) turned into east/north.
    fn rotate(&self, img: Xy) -> Xy {
        if self.up_deg == 0.0 {
            img
        } else {
            Xy::from_bearing(self.up_deg, img.y) + Xy::from_bearing(self.up_deg + 90.0, img.x)
        }
    }

    /// Offset from the sub (east, north) of the centre of pixel (`col`, `row`).
    pub fn offset(&self, col: u32, row: u32) -> Xy {
        let half = self.frame.size as f32 / 2.0;
        let k = self.metres_per_px;
        let img = Xy::new((col as f32 + 0.5 - half) * k, (half - row as f32 - 0.5) * k);
        self.rotate(img)
    }

    /// World positions (sub at `sub`) of the pixels of `plane` at or above
    /// `min` that lie within `radius_m` of `near`.
    pub fn points(&self, plane: Plane, min: u8, sub: Xy, near: Xy, radius_m: f32) -> Vec<Xy> {
        let bytes = match plane {
            Plane::Green => &self.frame.green,
            Plane::Amber => &self.frame.amber,
        };
        let n = self.frame.size as usize;
        let mut out = Vec::new();
        if n == 0 {
            return out;
        }
        for (i, &q) in bytes.iter().enumerate() {
            if q < min {
                continue;
            }
            let p = sub + self.offset((i % n) as u32, (i / n) as u32);
            if p.distance(near) <= radius_m {
                out.push(p);
            }
        }
        out
    }
}

/// A scope plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plane {
    /// The active slice.
    Green,
    /// Ghost contours ±15 m.
    Amber,
}

/// Least-squares circle through `points` (Kåsa's algebraic fit): centre and
/// radius, or `None` for fewer than 5 points or a degenerate spread.
pub fn fit_circle(points: &[Xy]) -> Option<(Xy, f32)> {
    if points.len() < 5 {
        return None;
    }
    // Work relative to the mean for conditioning.
    let n = points.len() as f64;
    let (mx, my) = points.iter().fold((0.0, 0.0), |(x, y), p| {
        (x + f64::from(p.x) / n, y + f64::from(p.y) / n)
    });
    let (mut suu, mut svv, mut suv, mut suuu, mut svvv, mut suvv, mut svuu) =
        (0.0f64, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for p in points {
        let u = f64::from(p.x) - mx;
        let v = f64::from(p.y) - my;
        suu += u * u;
        svv += v * v;
        suv += u * v;
        suuu += u * u * u;
        svvv += v * v * v;
        suvv += u * v * v;
        svuu += v * u * u;
    }
    let det = suu * svv - suv * suv;
    if det.abs() < 1e-9 {
        return None;
    }
    let b1 = 0.5 * (suuu + suvv);
    let b2 = 0.5 * (svvv + svuu);
    let uc = (b1 * svv - b2 * suv) / det;
    let vc = (suu * b2 - suv * b1) / det;
    let r = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
    let c = Xy::new((uc + mx) as f32, (vc + my) as f32);
    (r.is_finite() && c.x.is_finite() && c.y.is_finite()).then_some((c, r as f32))
}

/// [`fit_circle`] with one round of outlier rejection: points more than 3 m
/// off the first fit are dropped and the rest refitted (`None` if more than
/// half are dropped).
pub fn fit_circle_robust(points: &[Xy]) -> Option<(Xy, f32)> {
    let (c, r) = fit_circle(points)?;
    let kept: Vec<Xy> = points
        .iter()
        .copied()
        .filter(|p| (p.distance(c) - r).abs() <= 3.0)
        .collect();
    if kept.len() * 2 < points.len() {
        return None;
    }
    fit_circle(&kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_agent_protocol::ScopeOrientation;

    fn frame(size: u32, mpp: f32, lit: &[(u32, u32, u8)]) -> ScopeFrame {
        let mut green = vec![0u8; (size * size) as usize];
        for &(c, r, q) in lit {
            green[(r * size + c) as usize] = q;
        }
        ScopeFrame {
            size,
            orientation: ScopeOrientation::NorthUp,
            up_deg: 0.0,
            metres_per_px: mpp,
            saturation: 4.0,
            gamma: 2.0,
            amber: vec![0; green.len()],
            green,
            contact: Vec::new(),
            png: None,
        }
    }

    #[test]
    fn pixel_offsets_are_north_up_and_centred() {
        let f = frame(4, 2.0, &[]);
        let v = ScopeView::new(&f);
        assert_eq!(v.offset(2, 1), Xy::new(1.0, 1.0));
        assert_eq!(v.offset(0, 3), Xy::new(-3.0, -3.0));
        let mut turned = f.clone();
        turned.up_deg = 90.0;
        turned.orientation = ScopeOrientation::HeadingUp;
        // Heading-up at 090: image up is east, image right is south.
        let o = ScopeView::new(&turned).offset(3, 1);
        assert!(
            (o.x - 1.0).abs() < 1e-5 && (o.y + 3.0).abs() < 1e-5,
            "{o:?}"
        );
    }

    #[test]
    fn walls_win_over_fading_glow_but_not_over_later_water() {
        let mut m = OccupancyMap::new(MapConfig::default());
        let p = Xy::new(10.0, 0.0);
        m.mark_wall(p, 100.0, 1.0);
        assert_eq!(m.occupancy(p, 100.0, 2.0), Occupancy::Wall);
        assert_eq!(m.occupancy(p, 120.0, 2.0), Occupancy::Unknown, "other band");
        m.mark(m.band(100.0), p, false, 2.5);
        assert_eq!(m.occupancy(p, 100.0, 3.0), Occupancy::Wall, "fading glow");
        m.mark(m.band(100.0), p, false, 40.0);
        assert_eq!(
            m.occupancy(p, 100.0, 41.0),
            Occupancy::Open,
            "seen open later"
        );
        m.mark_wall(p, 100.0, 50.0);
        assert_eq!(m.occupancy(p, 100.0, 200.0), Occupancy::Open, "forgotten");
    }

    #[test]
    fn clearance_stops_at_inflated_walls() {
        let mut m = OccupancyMap::new(MapConfig::default());
        for y in -10..=10 {
            m.mark_wall(Xy::new(20.0, y as f32), 50.0, 0.0);
        }
        let c = m.clearance(Xy::ZERO, 90.0, 50.0, 1.0, 40.0, 2.0);
        assert!((17.0..=20.0).contains(&c.free_m), "{c:?}");
        assert!(c.unknown_frac > 0.9);
        let c = m.clearance(Xy::ZERO, 0.0, 50.0, 1.0, 40.0, 2.0);
        assert_eq!(c.free_m, 40.0);
        // A wall 2.5 m beside the line blocks an inflated look.
        let mut m = OccupancyMap::new(MapConfig::default());
        m.mark_wall(Xy::new(2.5, 10.0), 50.0, 0.0);
        assert!(m.clearance(Xy::ZERO, 0.0, 50.0, 1.0, 20.0, 2.0).free_m < 11.0);
        assert_eq!(
            m.clearance(Xy::ZERO, 0.0, 50.0, 1.0, 20.0, 0.0).free_m,
            20.0
        );
    }

    #[test]
    fn scope_bytes_become_walls_and_water() {
        // 8 px of 2 m: a wall pixel 6 m east, water between.
        let f = frame(8, 2.0, &[(4, 3, 20), (5, 3, 25), (7, 3, 90), (4, 4, 90)]);
        let mut m = OccupancyMap::new(MapConfig::default());
        let s = m.integrate_scope(&f, Xy::new(100.0, 100.0), 30.0, 1.0);
        // (4, 4) is 1.4 m from the sub: its bright glow is the ping itself.
        assert_eq!(
            s,
            ScopeStats {
                wall_px: 1,
                open_px: 3
            }
        );
        assert_eq!(
            m.occupancy(Xy::new(107.0, 101.0), 30.0, 1.0),
            Occupancy::Wall
        );
        assert_eq!(
            m.occupancy(Xy::new(103.0, 101.0), 30.0, 1.0),
            Occupancy::Open
        );
        assert_eq!(
            m.occupancy(Xy::new(93.0, 101.0), 30.0, 1.0),
            Occupancy::Unknown
        );
    }

    #[test]
    fn a_creature_on_the_scope_is_not_a_wall() {
        let mut f = frame(8, 2.0, &[(7, 3, 90), (7, 2, 90)]);
        f.contact = vec![0; f.green.len()];
        f.contact[3 * 8 + 7] = 90;
        let mut m = OccupancyMap::new(MapConfig::default());
        let s = m.integrate_scope(&f, Xy::new(100.0, 100.0), 30.0, 1.0);
        assert_eq!((s.wall_px, s.open_px), (1, 0));
        let at = |y| m.occupancy(Xy::new(107.0, y), 30.0, 1.0);
        assert_eq!(at(101.0), Occupancy::Unknown, "the creature");
        assert_eq!(at(103.0), Occupancy::Wall, "the rock beside it");
    }

    #[test]
    fn circle_fit_finds_a_ring() {
        let c = Xy::new(5.0, -3.0);
        let pts: Vec<Xy> = (0..12)
            .map(|i| c + Xy::from_bearing(i as f32 * 25.0, 10.0))
            .collect();
        let (centre, r) = fit_circle(&pts).expect("fit");
        assert!(centre.distance(c) < 1e-3, "{centre:?}");
        assert!((r - 10.0).abs() < 1e-3);
        assert!(fit_circle(&pts[..4]).is_none());
        let line: Vec<Xy> = (0..8).map(|i| Xy::new(i as f32, 0.0)).collect();
        assert!(fit_circle(&line).is_none_or(|(_, r)| r > 1e3));
    }
}
