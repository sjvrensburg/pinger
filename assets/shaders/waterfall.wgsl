// The passive sonar's bearing-time record (Q254), drawn from `BearingWaterfall`
// (crates/pinger/src/perception/waterfall.rs).
// A `UiMaterial` fragment shader (crates/pinger/src/waterfall/mod.rs).
//
// Self-contained (no `#import`): Bevy's UI material pipeline supplies the
// vertex stage; this file declares the fragment inputs of its
// `UiVertexOutput` (only `uv` and `size` are read) and its own material
// bindings at group 1 (pinned by `crates/pinger/tests/waterfall_render.rs`).
//
// Layout: `head_px` at the top hold the own-heading mark, `foot_px` at the
// bottom the bearing letters (text nodes). Between them is the record:
// bearing runs left to right from south through west, north (the middle) and
// east back to south; time runs down from now to `history_s` ago.
// Record texels (bin, row), newest row first: r = the strength of the sound
// heard at that bearing (from its SNR), colour-coded dim teal, cyan, yellow-amber, red.
//
// Nothing reads the wall clock: the hiss uses `frame` (the fixed tick).

// keep in sync with pinger::waterfall::params::WaterfallParams (128 bytes)
struct WaterfallParams {
    green: vec4<f32>,
    dim: vec4<f32>,
    amber: vec4<f32>,
    danger: vec4<f32>,
    face: vec4<f32>,
    rows: u32,
    filled: u32,
    history_s: f32,
    heading_deg: f32,
    brightness: f32,
    oldest_share: f32,
    noise: f32,
    grid_brightness: f32,
    head_px: f32,
    foot_px: f32,
    frame: u32,
    _pad0: u32,
};

// Bevy's `UiVertexOutput` (bevy_ui_render 0.20, ui_vertex_output.wesl).
struct UiVertexOutput {
    @location(0) uv: vec2<f32>,
    @location(1) border_widths: vec4<f32>,
    @location(2) border_radius_x: vec4<f32>,
    @location(3) border_radius_y: vec4<f32>,
    @location(4) @interpolate(flat) size: vec2<f32>,
    @builtin(position) position: vec4<f32>,
};

@group(1) @binding(0) var<uniform> params: WaterfallParams;
@group(1) @binding(1) var record: texture_2d<f32>;

// keep in sync with pinger::perception::waterfall::WATERFALL_BINS
const BINS: i32 = 72;
// The CRT's tone curve gain (crt.ron `green_gain`).
const TONE_GAIN: f32 = 1.5;

fn hash(p: vec2<u32>) -> f32 {
    var h = (p.x * 0x9e3779b9u) ^ (p.y * 0x85ebca6bu) ^ ((params.frame >> 2u) * 0xc2b2ae35u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h) / 4294967295.0;
}

fn tone(x: f32) -> f32 {
    return 1.0 - exp(-TONE_GAIN * max(x, 0.0));
}

// The strength in bin `bin` (wrapped) of `row`; nothing past the rows written.
fn load(bin: i32, row: i32) -> f32 {
    if row < 0 || row >= i32(params.filled) {
        return 0.0;
    }
    let b = ((bin % BINS) + BINS) % BINS;
    return textureLoad(record, vec2<i32>(b, row), 0).r;
}

// The colour of a strength: dim teal at 0, cyan at 0.4, yellow-amber at
// 0.7, red at 1 (the palette's screen_dim, screen, contact, danger).
fn strength_colour(s: f32) -> vec3<f32> {
    let low = mix(params.dim.rgb, params.green.rgb, smoothstep(0.0, 0.4, s));
    let mid = mix(low, params.amber.rgb, smoothstep(0.4, 0.7, s));
    return mix(mid, params.danger.rgb, smoothstep(0.7, 1.0, s));
}

// How much of a bin's value shows `f` bins away from its centre.
fn spread(f: f32) -> f32 {
    return clamp(1.0 - 1.1 * f, 0.0, 1.0);
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let size = max(in.size, vec2<f32>(1.0, 1.0));
    let px = in.uv * size;
    let top = params.head_px;
    let bottom = size.y - params.foot_px;
    let plot_h = max(bottom - top, 1.0);

    // Above the record: the own-heading mark, a triangle pointing down at
    // the sub's heading.
    if px.y < top {
        let u_h = fract(params.heading_deg / 360.0 + 0.5);
        var dx = abs(px.x - u_h * size.x);
        dx = min(dx, size.x - dx);
        let half = (top - px.y) * 0.6;
        let a = 1.0 - smoothstep(half - 0.5, half + 0.5, dx);
        return vec4<f32>(params.green.rgb * tone(0.6) * a, a);
    }
    // Below it: only the bearing letters (text nodes).
    if px.y >= bottom {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let v = (px.y - top) / plot_h;
    let bearing = fract(in.uv.x + 0.5) * 360.0;
    let fb = bearing / (360.0 / f32(BINS));
    let b0 = i32(floor(fb));
    let f = fb - f32(b0);
    let rows = max(i32(params.rows), 1);
    let row = min(i32(v * f32(rows)), rows - 1);
    let a = load(b0, row);
    let b = load(b0 + 1, row);
    // The nearer bin that holds a sound: its own strength gives the colour
    // over the trace's whole width, and its distance the soft edge.
    let wa = spread(f);
    let wb = spread(1.0 - f);
    var heard = a;
    var cover = wa;
    if b * wb > a * wa {
        heard = b;
        cover = wb;
    }
    cover = smoothstep(0.0, 0.5, cover) * step(0.001, heard);
    let fade = mix(1.0, params.oldest_share, v);

    // The receiver's hiss: coarse grains that hold for a few ticks.
    let grain = hash(vec2<u32>(u32(px.x * 0.5), u32(row)));
    let hiss = params.noise * grain * grain;

    // The grid: a line at each cardinal bearing, a tick every 30 degrees at
    // the top, a line every 10 s.
    var grid = 0.0;
    let cardinal = abs(fract(in.uv.x * 4.0 + 0.5) - 0.5) * size.x / 4.0;
    grid = max(grid, 1.0 - smoothstep(0.4, 1.2, cardinal));
    let thirty = abs(fract(in.uv.x * 12.0 + 0.5) - 0.5) * size.x / 12.0;
    if px.y - top < 5.0 {
        grid = max(grid, 1.0 - smoothstep(0.4, 1.2, thirty));
    }
    let decades = max(params.history_s / 10.0, 1.0);
    let ten_s = abs(fract(v * decades + 0.5) - 0.5) * plot_h / decades;
    grid = max(grid, 0.6 * (1.0 - smoothstep(0.4, 1.2, ten_s)));
    // The frame.
    let edge = min(min(px.x, size.x - px.x), min(px.y - top, bottom - px.y));
    let frame_line = 1.0 - smoothstep(0.8, 1.8, edge);
    let lines = params.grid_brightness * max(grid, 2.0 * frame_line);

    // A trace: its colour says how far the sound stood above the noise; a
    // faint one is also dimmer, and old rows fade.
    let glow = tone(params.brightness * mix(0.45, 1.0, heard) * fade) * cover;
    let back = tone(hiss + lines);
    let col = params.face.rgb + params.dim.rgb * 0.05 + params.green.rgb * back * (1.0 - glow)
        + strength_colour(heard) * glow;
    return vec4<f32>(col, 1.0);
}
