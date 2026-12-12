//! [`TrenchSectorVolume`]: the stored 3D trench sector (ADR 0005).
//!
//! A sector is `slice_count` horizontal slices, one every
//! [`SLICE_SPACING_M`] metres down from
//! `z_origin`. Each slice is `width x height` [`Cell`]s (1 m each), stored as
//! [`TILE_SIZE`] x [`TILE_SIZE`] tiles. A tile is one of:
//!
//! * [`Tile::Uniform`]: one value for all 1024 cells (solid rock, open water);
//! * [`Tile::Palette`]: up to [`PALETTE_MAX`] distinct values with a 4-bit
//!   index per cell (545 bytes), which covers the wall tiles of a carved sector;
//! * [`Tile::Dense`]: every cell stored (2 KB), for tiles with more values.
//!
//! The palette variant is an addition to ADR 0005: with uniform and dense tiles
//! alone, nearly every 32 m tile of a realistically carved sector touches a
//! wall, and a 30 % carved 1024 x 1024 x 100 sector took 173 MB (P2-01).
//!
//! On top of the tiles, a slice whose cells are all the same is stored as a
//! single cell (`Slice::Uniform`). A [`Tile`] is 16 bytes, so a 1024 x 1024 x
//! 100 sector of uniform tiles alone would take 1.6 MB; the slice level keeps an
//! untouched sector to a few kilobytes and costs one extra branch per read.
//!
//! Coordinates are signed. Every read outside the sector (horizontally or
//! vertically) returns [`TrenchSectorVolume::OUTSIDE`], solid rock, so callers
//! never need their own bounds checks.

use glam::IVec3;
use pinger_core::units::SLICE_SPACING_M;
use pinger_core::{Cell, MaterialId};
use serde::{Deserialize, Serialize};

use crate::Thermocline;

/// Side length of a tile, in cells.
pub const TILE_SIZE: u32 = 32;

/// Cells in one tile (`TILE_SIZE²`).
pub const TILE_CELLS: usize = (TILE_SIZE * TILE_SIZE) as usize;

/// Most distinct cell values a [`Tile::Palette`] holds (4-bit indices).
pub const PALETTE_MAX: usize = 16;

const TILE_SHIFT: u32 = TILE_SIZE.trailing_zeros();
const TILE_MASK: u32 = TILE_SIZE - 1;

/// One [`TILE_SIZE`] x [`TILE_SIZE`] block of a slice. Cells are addressed by
/// the local index `ly * TILE_SIZE + lx`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tile {
    /// Every cell of the tile holds this value.
    Uniform(Cell),
    /// At most [`PALETTE_MAX`] distinct values.
    Palette(Box<PaletteTile>),
    /// Every cell stored, row-major.
    Dense(#[serde(with = "boxed_array")] Box<[Cell; TILE_CELLS]>),
}

impl Tile {
    /// The cell at local tile coordinates (`lx`, `ly` < [`TILE_SIZE`]).
    #[inline]
    pub fn get(&self, lx: u32, ly: u32) -> Cell {
        let i = (ly * TILE_SIZE + lx) as usize;
        match self {
            Tile::Uniform(c) => *c,
            Tile::Palette(p) => p.get(i),
            Tile::Dense(cells) => cells[i],
        }
    }

    /// Fill the local rectangle `lx0..lx1` x `ly0..ly1` with `cell`, promoting
    /// the tile (uniform to palette, palette to dense) only as far as needed.
    fn fill_rect(&mut self, lx0: u32, ly0: u32, lx1: u32, ly1: u32, cell: Cell) {
        if lx0 >= lx1 || ly0 >= ly1 || *self == Tile::Uniform(cell) {
            return;
        }
        if let Tile::Uniform(c) = *self {
            *self = Tile::Palette(Box::new(PaletteTile::uniform(c)));
        }
        if let Tile::Palette(p) = self {
            match p.index_of_or_insert(cell) {
                Some(k) => {
                    for ly in ly0..ly1 {
                        for lx in lx0..lx1 {
                            p.set_index((ly * TILE_SIZE + lx) as usize, k);
                        }
                    }
                    return;
                }
                None => *self = Tile::Dense(p.to_dense()),
            }
        }
        let Tile::Dense(cells) = self else {
            unreachable!("uniform and palette tiles were handled above")
        };
        for ly in ly0..ly1 {
            let row = (ly * TILE_SIZE) as usize;
            cells[row + lx0 as usize..row + lx1 as usize].fill(cell);
        }
    }

    /// The cheapest representation of this tile's `w x h` in-sector cells, if
    /// it is cheaper than the current one. A palette with unused entries is
    /// repacked in place (same size, so it does not count).
    fn compact(&mut self, w: u32, h: u32) -> bool {
        if matches!(self, Tile::Uniform(_)) {
            return false;
        }
        let mut distinct: Vec<Cell> = Vec::with_capacity(PALETTE_MAX + 1);
        'scan: for ly in 0..h {
            for lx in 0..w {
                let c = self.get(lx, ly);
                if !distinct.contains(&c) {
                    distinct.push(c);
                    if distinct.len() > PALETTE_MAX {
                        break 'scan;
                    }
                }
            }
        }
        if distinct.len() == 1 {
            *self = Tile::Uniform(distinct[0]);
            return true;
        }
        if distinct.len() > PALETTE_MAX {
            return false;
        }
        let was_dense = matches!(self, Tile::Dense(_));
        if was_dense || matches!(self, Tile::Palette(p) if usize::from(p.len) > distinct.len()) {
            let mut p = PaletteTile::uniform(distinct[0]);
            for ly in 0..h {
                for lx in 0..w {
                    let k = p
                        .index_of_or_insert(self.get(lx, ly))
                        .expect("at most PALETTE_MAX distinct values");
                    p.set_index((ly * TILE_SIZE + lx) as usize, k);
                }
            }
            *self = Tile::Palette(Box::new(p));
        }
        was_dense
    }
}

/// A tile of at most [`PALETTE_MAX`] distinct cells: a palette plus a 4-bit
/// index per cell (two cells per byte, the even cell in the low nibble).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "PaletteRepr", into = "PaletteRepr")]
pub struct PaletteTile {
    len: u8,
    palette: [Cell; PALETTE_MAX],
    nibbles: [u8; TILE_CELLS / 2],
}

impl PaletteTile {
    /// A palette tile with every cell set to `c`.
    fn uniform(c: Cell) -> Self {
        let mut palette = [Cell::default(); PALETTE_MAX];
        palette[0] = c;
        Self {
            len: 1,
            palette,
            nibbles: [0; TILE_CELLS / 2],
        }
    }

    /// The palette entries in use.
    pub fn palette(&self) -> &[Cell] {
        &self.palette[..usize::from(self.len)]
    }

    /// The cell at local index `i`.
    #[inline]
    pub fn get(&self, i: usize) -> Cell {
        let k = (self.nibbles[i >> 1] >> ((i & 1) << 2)) & 0xF;
        self.palette[usize::from(k)]
    }

    /// Cells `start .. start + out.len()` (local indices) into `out`, a byte
    /// (two cells) at a time.
    fn decode_into(&self, start: usize, out: &mut [Cell]) {
        let (mut i, mut out) = (start, out);
        if i & 1 == 1 && !out.is_empty() {
            out[0] = self.get(i);
            (i, out) = (i + 1, &mut out[1..]);
        }
        let (pairs, rest) = out.as_chunks_mut::<2>();
        for (pair, &b) in pairs.iter_mut().zip(&self.nibbles[i >> 1..]) {
            pair[0] = self.palette[usize::from(b & 0xF)];
            pair[1] = self.palette[usize::from(b >> 4)];
        }
        if let Some(last) = rest.first_mut() {
            *last = self.get(i + 2 * pairs.len());
        }
    }

    fn set_index(&mut self, i: usize, k: u8) {
        let shift = (i & 1) << 2;
        let b = &mut self.nibbles[i >> 1];
        *b = (*b & !(0xF << shift)) | (k << shift);
    }

    /// The palette index of `c`, adding it if there is room.
    fn index_of_or_insert(&mut self, c: Cell) -> Option<u8> {
        let len = usize::from(self.len);
        if let Some(k) = self.palette[..len].iter().position(|&p| p == c) {
            return Some(k as u8);
        }
        if len == PALETTE_MAX {
            return None;
        }
        self.palette[len] = c;
        self.len += 1;
        Some(len as u8)
    }

    fn to_dense(&self) -> Box<[Cell; TILE_CELLS]> {
        let mut cells = Box::new([Cell::default(); TILE_CELLS]);
        for (i, c) in cells.iter_mut().enumerate() {
            *c = self.get(i);
        }
        cells
    }
}

impl PartialEq for PaletteTile {
    fn eq(&self, other: &Self) -> bool {
        self.palette() == other.palette() && self.nibbles == other.nibbles
    }
}

impl Eq for PaletteTile {}

/// Serialised [`PaletteTile`]: serde has no impls for arrays over 32 long.
#[derive(Clone, Serialize, Deserialize)]
struct PaletteRepr {
    palette: Vec<Cell>,
    nibbles: Vec<u8>,
}

impl From<PaletteTile> for PaletteRepr {
    fn from(p: PaletteTile) -> Self {
        Self {
            palette: p.palette().to_vec(),
            nibbles: p.nibbles.to_vec(),
        }
    }
}

impl TryFrom<PaletteRepr> for PaletteTile {
    type Error = String;

    fn try_from(r: PaletteRepr) -> Result<Self, Self::Error> {
        let len = r.palette.len();
        if !(1..=PALETTE_MAX).contains(&len) {
            return Err(format!("palette tile with {len} entries"));
        }
        let nibbles: [u8; TILE_CELLS / 2] = r
            .nibbles
            .try_into()
            .map_err(|v: Vec<u8>| format!("palette tile with {} index bytes", v.len()))?;
        if nibbles
            .iter()
            .any(|b| usize::from(b & 0xF) >= len || usize::from(b >> 4) >= len)
        {
            return Err("palette index out of range".into());
        }
        let mut palette = [Cell::default(); PALETTE_MAX];
        palette[..len].copy_from_slice(&r.palette);
        Ok(Self {
            len: len as u8,
            palette,
            nibbles,
        })
    }
}

/// One horizontal slice: either one cell value throughout, or tiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Slice {
    Uniform(Cell),
    /// `tiles_x * tiles_y` tiles, row-major (`ty * tiles_x + tx`).
    Tiled(Vec<Tile>),
}

/// Write access outside the sector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfBounds {
    /// The rejected coordinate (x, y, slice).
    pub at: IVec3,
}

impl std::fmt::Display for OutOfBounds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cell {} is outside the sector", self.at)
    }
}

impl std::error::Error for OutOfBounds {}

/// How a volume is stored, for memory reports and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TileStats {
    /// Slices stored as one value.
    pub uniform_slices: usize,
    /// Uniform tiles inside tiled slices.
    pub uniform_tiles: usize,
    /// Palette tiles.
    pub palette_tiles: usize,
    /// Dense tiles.
    pub dense_tiles: usize,
}

impl TileStats {
    /// Tiles with heap storage (palette plus dense).
    pub fn stored(&self) -> usize {
        self.palette_tiles + self.dense_tiles
    }
}

/// The stored 3D trench sector. See the [module docs](self).
///
/// `serde` support exists so sectors can be cached to disk later.
// TODO(P4): pick the on-disk format for cached sectors (bincode or RON; RON of a
// carved sector is large). Nothing persists sectors yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "VolumeRepr", into = "VolumeRepr")]
pub struct TrenchSectorVolume {
    width: u32,
    height: u32,
    z_origin: f32,
    tiles_x: u32,
    tiles_y: u32,
    slices: Vec<Slice>,
    thermoclines: Vec<Thermocline>,
}

impl TrenchSectorVolume {
    /// What every read outside the sector returns: fully solid rock.
    pub const OUTSIDE: Cell = Cell {
        material: MaterialId::Rock as u8,
        density: 255,
    };

    /// A sector of `width x height` cells and `slice_count` slices, every cell
    /// set to `fill`. Slice 0 lies at depth `z_origin` (metres, positive down).
    ///
    /// # Panics
    /// If any dimension is zero or exceeds `i32::MAX`.
    pub fn new(width: u32, height: u32, slice_count: u32, z_origin: f32, fill: Cell) -> Self {
        assert!(
            width > 0 && height > 0 && slice_count > 0,
            "a sector needs at least one cell in every dimension"
        );
        assert!(
            [width, height, slice_count]
                .iter()
                .all(|&d| d <= i32::MAX as u32),
            "sector dimensions must fit in i32 coordinates"
        );
        Self {
            width,
            height,
            z_origin,
            tiles_x: width.div_ceil(TILE_SIZE),
            tiles_y: height.div_ceil(TILE_SIZE),
            slices: vec![Slice::Uniform(fill); slice_count as usize],
            thermoclines: Vec::new(),
        }
    }

    /// A sector of solid rock, ready to be carved.
    pub fn solid(width: u32, height: u32, slice_count: u32, z_origin: f32) -> Self {
        Self::new(width, height, slice_count, z_origin, Self::OUTSIDE)
    }

    /// Width in cells (x, east).
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in cells (y, north).
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Number of stored slices.
    pub fn slice_count(&self) -> u32 {
        self.slices.len() as u32
    }

    /// Depth of slice 0, metres (positive down).
    pub fn z_origin(&self) -> f32 {
        self.z_origin
    }

    /// Depth of slice `slice`, metres (positive down).
    pub fn slice_depth(&self, slice: u32) -> f32 {
        self.z_origin + slice as f32 * SLICE_SPACING_M
    }

    /// Depth of the deepest slice, metres.
    pub fn z_bottom(&self) -> f32 {
        self.slice_depth(self.slice_count() - 1)
    }

    /// Thermoclines crossing this sector, shallowest first.
    pub fn thermoclines(&self) -> &[Thermocline] {
        &self.thermoclines
    }

    /// Add a thermocline, keeping the list sorted by depth.
    pub fn add_thermocline(&mut self, layer: Thermocline) {
        let at = self
            .thermoclines
            .partition_point(|t| t.depth_m <= layer.depth_m);
        self.thermoclines.insert(at, layer);
    }

    /// Whether (x, y, slice) lies inside the sector.
    #[inline]
    pub fn contains(&self, x: i32, y: i32, slice: i32) -> bool {
        // Negative coordinates wrap to huge unsigned values and fail too.
        (x as u32) < self.width && (y as u32) < self.height && (slice as u32) < self.slice_count()
    }

    /// The cell at (x, y, slice). Anything outside the sector reads as
    /// [`Self::OUTSIDE`] (solid rock).
    #[inline]
    pub fn get(&self, x: i32, y: i32, slice: i32) -> Cell {
        if !self.contains(x, y, slice) {
            return Self::OUTSIDE;
        }
        let (x, y) = (x as u32, y as u32);
        match &self.slices[slice as usize] {
            Slice::Uniform(c) => *c,
            Slice::Tiled(tiles) => {
                let t = (y >> TILE_SHIFT) * self.tiles_x + (x >> TILE_SHIFT);
                tiles[t as usize].get(x & TILE_MASK, y & TILE_MASK)
            }
        }
    }

    /// Copy the row of cells `x0 .. x0 + out.len()` at (`y`, `slice`) into
    /// `out`. Gives the same values as [`Self::get`] per cell (outside the
    /// sector reads [`Self::OUTSIDE`]) but walks the row a tile at a time, which
    /// is what window sampling (P2-02) needs to stay within budget.
    pub fn read_row(&self, x0: i32, y: i32, slice: i32, out: &mut [Cell]) {
        if !self.contains(0, y, slice) {
            out.fill(Self::OUTSIDE);
            return;
        }
        let (start, end) = (i64::from(x0), i64::from(x0) + out.len() as i64);
        let lo = start.clamp(0, i64::from(self.width));
        let hi = end.clamp(0, i64::from(self.width));
        if lo >= hi {
            out.fill(Self::OUTSIDE);
            return;
        }
        let (a, b) = ((lo - start) as usize, (hi - start) as usize);
        out[..a].fill(Self::OUTSIDE);
        out[b..].fill(Self::OUTSIDE);
        let inside = &mut out[a..b];
        match &self.slices[slice as usize] {
            Slice::Uniform(c) => inside.fill(*c),
            Slice::Tiled(tiles) => {
                let y = y as u32;
                let row_tiles = ((y >> TILE_SHIFT) * self.tiles_x) as usize;
                let row_tiles = &tiles[row_tiles..row_tiles + self.tiles_x as usize];
                let base_y = ((y & TILE_MASK) * TILE_SIZE) as usize;
                let (mut x, hi) = (lo as u32, hi as u32);
                let mut i = 0;
                while x < hi {
                    let lx = x & TILE_MASK;
                    let run = (TILE_SIZE - lx).min(hi - x) as usize;
                    let dst = &mut inside[i..i + run];
                    let base = base_y + lx as usize;
                    match &row_tiles[(x >> TILE_SHIFT) as usize] {
                        Tile::Uniform(c) => dst.fill(*c),
                        Tile::Palette(p) => p.decode_into(base, dst),
                        Tile::Dense(cells) => dst.copy_from_slice(&cells[base..base + run]),
                    }
                    x += run as u32;
                    i += run;
                }
            }
        }
    }

    /// Set one cell, promoting its tile (and slice) to a richer storage form
    /// if needed.
    pub fn set(&mut self, x: i32, y: i32, slice: i32, cell: Cell) -> Result<(), OutOfBounds> {
        if !self.contains(x, y, slice) {
            return Err(OutOfBounds {
                at: IVec3::new(x, y, slice),
            });
        }
        self.fill_box(
            IVec3::new(x, y, slice),
            IVec3::new(x + 1, y + 1, slice + 1),
            cell,
        );
        Ok(())
    }

    /// Fill the box `min..max` (inclusive min, exclusive max; components are
    /// x, y, slice) with `cell`. The box is clipped to the sector. Tiles and
    /// slices the box covers completely become uniform, so filling large
    /// regions stays cheap.
    pub fn fill_box(&mut self, min: IVec3, max: IVec3, cell: Cell) {
        let lo = min.max(IVec3::ZERO);
        let hi = max.min(IVec3::new(
            self.width as i32,
            self.height as i32,
            self.slice_count() as i32,
        ));
        if lo.cmpge(hi).any() {
            return;
        }
        let (x0, y0, x1, y1) = (lo.x as u32, lo.y as u32, hi.x as u32, hi.y as u32);
        let whole_slice = x0 == 0 && y0 == 0 && x1 == self.width && y1 == self.height;
        let tiles_len = (self.tiles_x * self.tiles_y) as usize;
        for s in lo.z..hi.z {
            let slice = &mut self.slices[s as usize];
            if whole_slice {
                *slice = Slice::Uniform(cell);
                continue;
            }
            if let Slice::Uniform(c) = *slice {
                if c == cell {
                    continue;
                }
                *slice = Slice::Tiled(vec![Tile::Uniform(c); tiles_len]);
            }
            let Slice::Tiled(tiles) = slice else {
                unreachable!("promoted above")
            };
            for ty in (y0 >> TILE_SHIFT)..=((y1 - 1) >> TILE_SHIFT) {
                for tx in (x0 >> TILE_SHIFT)..=((x1 - 1) >> TILE_SHIFT) {
                    // The box clipped to this tile, in local tile coordinates.
                    let (bx, by) = (tx * TILE_SIZE, ty * TILE_SIZE);
                    let (w, h) = tile_extent(self.width, self.height, tx, ty);
                    let lx0 = x0.max(bx) - bx;
                    let ly0 = y0.max(by) - by;
                    let lx1 = x1.min(bx + w) - bx;
                    let ly1 = y1.min(by + h) - by;
                    let tile = &mut tiles[(ty * self.tiles_x + tx) as usize];
                    if lx0 == 0 && ly0 == 0 && lx1 == w && ly1 == h {
                        *tile = Tile::Uniform(cell);
                    } else {
                        tile.fill_rect(lx0, ly0, lx1, ly1, cell);
                    }
                }
            }
        }
    }

    /// Store every tile in its cheapest form (uniform, palette or dense,
    /// judged on its in-sector cells), and every slice whose tiles are all the
    /// same uniform value as a uniform slice. Contents are unchanged. Returns
    /// how many tiles moved to a cheaper form.
    pub fn compact(&mut self) -> usize {
        let mut demoted = 0;
        for slice in &mut self.slices {
            let Slice::Tiled(tiles) = slice else { continue };
            for ty in 0..self.tiles_y {
                for tx in 0..self.tiles_x {
                    let (w, h) = tile_extent(self.width, self.height, tx, ty);
                    let tile = &mut tiles[(ty * self.tiles_x + tx) as usize];
                    demoted += usize::from(tile.compact(w, h));
                }
            }
            if let Some(&Tile::Uniform(first)) = tiles.first()
                && tiles.iter().all(|t| *t == Tile::Uniform(first))
            {
                *slice = Slice::Uniform(first);
            }
        }
        demoted
    }

    /// How the volume is currently stored.
    pub fn tile_stats(&self) -> TileStats {
        let mut stats = TileStats::default();
        for slice in &self.slices {
            match slice {
                Slice::Uniform(_) => stats.uniform_slices += 1,
                Slice::Tiled(tiles) => {
                    for t in tiles {
                        match t {
                            Tile::Uniform(_) => stats.uniform_tiles += 1,
                            Tile::Palette(_) => stats.palette_tiles += 1,
                            Tile::Dense(_) => stats.dense_tiles += 1,
                        }
                    }
                }
            }
        }
        stats
    }

    /// Approximate heap plus inline size of this volume, in bytes.
    pub fn memory_bytes(&self) -> usize {
        use std::mem::size_of;
        let stats = self.tile_stats();
        let tiled_slices = self.slices.len() - stats.uniform_slices;
        size_of::<Self>()
            + self.slices.capacity() * size_of::<Slice>()
            + self.thermoclines.capacity() * size_of::<Thermocline>()
            + tiled_slices * (self.tiles_x * self.tiles_y) as usize * size_of::<Tile>()
            + stats.palette_tiles * size_of::<PaletteTile>()
            + stats.dense_tiles * size_of::<[Cell; TILE_CELLS]>()
    }
}

/// Width and height, in cells, of the part of tile (`tx`, `ty`) inside the
/// sector. Edge tiles of a sector whose size is not a multiple of
/// [`TILE_SIZE`] are partial; their padding cells are never read.
fn tile_extent(width: u32, height: u32, tx: u32, ty: u32) -> (u32, u32) {
    (
        (width - tx * TILE_SIZE).min(TILE_SIZE),
        (height - ty * TILE_SIZE).min(TILE_SIZE),
    )
}

/// The serialised form; validates shape on the way in.
#[derive(Serialize, Deserialize)]
struct VolumeRepr {
    width: u32,
    height: u32,
    z_origin: f32,
    slices: Vec<Slice>,
    thermoclines: Vec<Thermocline>,
}

impl From<TrenchSectorVolume> for VolumeRepr {
    fn from(v: TrenchSectorVolume) -> Self {
        Self {
            width: v.width,
            height: v.height,
            z_origin: v.z_origin,
            slices: v.slices,
            thermoclines: v.thermoclines,
        }
    }
}

impl TryFrom<VolumeRepr> for TrenchSectorVolume {
    type Error = String;

    fn try_from(r: VolumeRepr) -> Result<Self, Self::Error> {
        let dims = [r.width, r.height, r.slices.len() as u32];
        if dims.iter().any(|&d| d == 0 || d > i32::MAX as u32) {
            return Err(format!("bad sector dimensions {dims:?}"));
        }
        let tiles_x = r.width.div_ceil(TILE_SIZE);
        let tiles_y = r.height.div_ceil(TILE_SIZE);
        let tiles_len = (tiles_x * tiles_y) as usize;
        for (i, s) in r.slices.iter().enumerate() {
            if let Slice::Tiled(tiles) = s
                && tiles.len() != tiles_len
            {
                return Err(format!(
                    "slice {i} has {} tiles, expected {tiles_len}",
                    tiles.len()
                ));
            }
        }
        Ok(Self {
            width: r.width,
            height: r.height,
            z_origin: r.z_origin,
            tiles_x,
            tiles_y,
            slices: r.slices,
            thermoclines: r.thermoclines,
        })
    }
}

/// `serde` for a boxed array longer than serde's built-in 32: a sequence of
/// exactly `N` elements.
mod boxed_array {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer, T: Serialize, const N: usize>(
        a: &[T; N],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        a.as_slice().serialize(s)
    }

    pub fn deserialize<'de, D, T, const N: usize>(d: D) -> Result<Box<[T; N]>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        let v = Vec::<T>::deserialize(d)?;
        let len = v.len();
        v.into_boxed_slice()
            .try_into()
            .map_err(|_| D::Error::invalid_length(len, &"a full tile of cells"))
    }
}

#[cfg(test)]
mod tests;
