// The comms screen's slow-scan picture (Q270), drawn from a still
// (`assets/art/comms/moss.png`, or a test card built in code) by
// `crates/pinger/src/console/slowscan.rs`. A `UiMaterial` fragment shader.
//
// Self-contained (no `#import`): Bevy's UI material pipeline supplies the
// vertex stage; this file declares the fragment inputs of its
// `UiVertexOutput` (only `uv` and `size` are read) and its own material
// bindings at group 1 (pinned by `crates/pinger/tests/console.rs`).
//
// The picture is `lines` lines from top to bottom. Lines above `progress`
// belong to the scan being drawn (`seed_now`, `quality_now`), lines below
// still show the previous scan. A weak link drops lines (noise or a repeat
// of the line above) and tears them sideways; the line being drawn is lit.
// While the link is down (`lost_s` > 0) the picture holds, dims and rolls
// with static. Nothing reads the wall clock: the hiss uses `frame`.

// keep in sync with pinger::console::slowscan::SlowScanParams (80 bytes)
struct SlowScanParams {
    tint: vec4<f32>,
    face: vec4<f32>,
    caution: vec4<f32>,
    progress: f32,
    quality_now: f32,
    quality_prev: f32,
    lost_s: f32,
    seed_now: u32,
    seed_prev: u32,
    frame: u32,
    lines: u32,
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

@group(1) @binding(0) var<uniform> params: SlowScanParams;
@group(1) @binding(1) var picture: texture_2d<f32>;

fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn hash(a: u32, b: u32) -> f32 {
    return f32(pcg(a ^ pcg(b + 0x9e3779b9u)) >> 8u) * (1.0 / 16777216.0);
}

// The still's luminance at `uv` (nearest texel).
fn still(uv: vec2<f32>) -> f32 {
    let dims = vec2<f32>(textureDimensions(picture, 0));
    let t = vec2<i32>(clamp(uv, vec2<f32>(0.0), vec2<f32>(0.9999)) * dims);
    let c = textureLoad(picture, t, 0).rgb;
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let lines = f32(max(params.lines, 1u));
    let row_f = in.uv.y * lines;
    let row = u32(floor(row_f));
    let row_v = (f32(row) + 0.5) / lines;
    let drawn_now = row_v < params.progress;
    var seed = params.seed_prev;
    var q = params.quality_prev;
    if drawn_now {
        seed = params.seed_now;
        q = params.quality_now;
    }
    let weak = 1.0 - clamp(q, 0.0, 1.0);

    // Tearing: a line slips sideways, more and further on a weak link.
    var u = in.uv.x;
    let tear = hash(seed, row * 3u + 1u);
    if tear < 0.02 + 0.45 * weak {
        u = u + (hash(seed, row * 7u + 5u) - 0.5) * (0.04 + 0.3 * weak);
    }
    // Columns are coarse: the picture is 4:3, about `lines` × 4/3 across.
    let cols = lines * 4.0 / 3.0;
    let uq = (floor(u * cols) + 0.5) / cols;
    var lum = still(vec2<f32>(uq, row_v));

    // Dropped lines: static, or the line above repeated.
    let drop = hash(seed, row * 13u + 11u);
    if drop < 0.01 + 0.35 * weak {
        if hash(seed, row * 17u + 3u) < 0.5 {
            lum = hash(seed ^ params.frame, row * 131u + u32(in.uv.x * cols));
        } else {
            lum = still(vec2<f32>(uq, row_v - 1.0 / lines));
        }
    }
    // A little contrast loss and grain, always.
    lum = 0.06 + 0.86 * lum;
    var col = params.face.rgb + params.tint.rgb * lum * 0.9;

    // The line being drawn glows.
    let at = params.progress * lines;
    if params.progress < 1.0 && params.lost_s <= 0.0 {
        let d = abs(row_f - at);
        col += params.tint.rgb * (1.0 - smoothstep(0.0, 1.5, d)) * 0.8;
    }
    // Scanlines between the picture's lines.
    let within = fract(row_f);
    col *= 0.78 + 0.22 * smoothstep(0.0, 0.25, within) * (1.0 - smoothstep(0.75, 1.0, within));

    // Link down: the held picture dims and rolls with static bands.
    if params.lost_s > 0.0 {
        let fade = clamp(params.lost_s / 4.0, 0.0, 0.75);
        col = mix(col, params.face.rgb, fade);
        let band = fract(in.uv.y * 3.0 - f32(params.frame) * 0.01);
        let px = vec2<u32>(in.position.xy);
        let n = hash(px.x ^ (params.frame * 2654435761u), px.y);
        col += params.tint.rgb * n * n * (0.25 + 0.35 * smoothstep(0.85, 1.0, band));
    }
    // A faint live hiss over everything.
    let px = vec2<u32>(in.position.xy);
    col += params.tint.rgb * 0.04 * hash((px.x * 7u) ^ params.frame, px.y);
    return vec4<f32>(col, 1.0);
}
