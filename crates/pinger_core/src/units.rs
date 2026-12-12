//! World-scale constants. All distances are metres, all times seconds.
//!
//! Change these only through an ADR: shaders, the generator and save data
//! all assume them.

/// Horizontal size of one trench / simulation cell, in metres.
pub const CELL_SIZE_M: f32 = 1.0;

/// Vertical spacing between stored horizontal slices of a trench sector, in metres.
pub const SLICE_SPACING_M: f32 = 5.0;

/// Side length, in cells, of the square wave-simulation window centred on the sub.
pub const SIM_WINDOW_CELLS: u32 = 512;

/// Side length, in cells, of the lower-resolution ghost (above/below) slice textures.
pub const GHOST_WINDOW_CELLS: u32 = 256;

/// Vertical offset of the ghost contour slices above and below the sub, in metres.
pub const GHOST_OFFSET_M: f32 = 15.0;

/// Re-sample the active slice when the sub's depth has changed by more than this, in metres.
pub const SLICE_RESAMPLE_EPSILON_M: f32 = 0.25;

/// Fixed simulation tick rate for vessel physics and AI (Hz).
pub const FIXED_TICK_HZ: f64 = 60.0;

/// Density at or above which a cell counts as solid for collision and wave boundaries.
pub const SOLID_DENSITY_THRESHOLD: f32 = 0.5;
