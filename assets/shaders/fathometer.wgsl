// Fathometer strip (P2-11): the vertical echo sounder on the right of the
// screen, drawn from `FathometerState` (crates/pinger/src/perception/fathometer.rs).
// A `UiMaterial` fragment shader (crates/pinger/src/fathometer/mod.rs).
//
// Self-contained (no `#import`): Bevy's UI material pipeline supplies the
// vertex stage; this file declares the fragment inputs of its
// `UiVertexOutput` (only `uv` and `size` are read) and its own material
// bindings at group 1 (`SetUiMaterialBindGroup<M, 1>`, pinned by
// `crates/pinger/tests/fathometer_render.rs`).
//
// Layout: depth runs down from `range_top_m` to `range_bottom_m`. The left
// `trace_fraction` of the strip is the trace: time runs right (now) to left
// (`history_s` ago). Then the caret column, up to `ahead_fraction`, with the
// caret, the v_z vector and the mark at the depth of Moss's leg. The rest,
// to the right edge, is the look-ahead (Q257): the ceiling and floor ahead
// of the bow as the last ping saw them, range running right from the sub
// (`ahead_scale_m` across), shifted by how far the sub has come since.
// So the strip reads left to right: where the sub was, where it is, what
// is ahead. Trace texels, newest first: (ceiling, floor, sub depth, age_s);
// open = -1e9 / +1e9. Look-ahead samples: (range, ceiling, floor, soft).
//
// Two kinds of floor (Q356). Rock: a hard bright line over hatching. Silt (soft:
// `SOFT_FLOOR` added to the texel's age, or the sample's w = 1): no line and no
// hatching, a faint grainy band that fades out downwards.
//
// Nothing reads the wall clock: shimmer and noise use `frame` (the fixed tick).

// keep in sync with pinger::fathometer::params::FathometerParams (1264 bytes)
struct FathometerParams {
    green: vec4<f32>,
    dim: vec4<f32>,
    amber: vec4<f32>,
    danger: vec4<f32>,
    warm: vec4<f32>,
    cold: vec4<f32>,
    face: vec4<f32>,
    thermoclines: vec4<f32>,
    range_top_m: f32,
    range_bottom_m: f32,
    history_s: f32,
    sample_period_s: f32,
    newest_age_s: f32,
    sample_count: u32,
    depth_m: f32,
    v_z_mps: f32,
    crush_depth_m: f32,
    vz_vector_s: f32,
    blip_lifetime_s: f32,
    frame: u32,
    thermocline_count: u32,
    blip_count: u32,
    warnings: u32,
    trace_fraction: f32,
    water_layer: u32,
    marker_above: u32,
    marker_below: u32,
    leg_on: u32,
    blips: array<vec4<f32>, 16>,
    ahead: array<vec4<f32>, 48>,
    ahead_count: u32,
    ahead_age_s: f32,
    ahead_lifetime_s: f32,
    ahead_scale_m: f32,
    ahead_advanced_m: f32,
    ahead_blocked_m: f32,
    ahead_fraction: f32,
    leg_depth_m: f32,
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

@group(1) @binding(0) var<uniform> params: FathometerParams;
@group(1) @binding(1) var trace: texture_2d<f32>;

const WARN_CEILING: u32 = 1u;
const WARN_FLOOR: u32 = 2u;
// Most samples one pixel column of the trace scans.
const MAX_SCAN: i32 = 24;
// Texels below this are an open ceiling, above `OPEN / -1` an open floor.
const OPEN: f32 = -1.0e8;
// keep in sync with pinger::fathometer::params::SOFT_FLOOR
const SOFT_FLOOR: f32 = 4096.0;

fn hash(p: vec2<u32>) -> f32 {
    var h = (p.x * 0x9e3779b9u) ^ (p.y * 0x85ebca6bu) ^ (params.frame * 0xc2b2ae35u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h) / 4294967295.0;
}

// Like `hash`, but still: the grain of a soft floor.
fn grain_at(p: vec2<u32>) -> f32 {
    var h = (p.x * 0x9e3779b9u) ^ (p.y * 0x85ebca6bu);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h) / 4294967295.0;
}

// A line `dist_px` away, `half_px` wide: a hard core plus a soft phosphor halo.
fn line(dist_px: f32, half_px: f32) -> f32 {
    let core = 1.0 - smoothstep(half_px, half_px + 1.0, dist_px);
    let halo = 0.35 * exp(-max(dist_px - half_px, 0.0) / 2.5);
    return max(core, halo);
}

// A soft floor at depth [lo, hi], `px_per_m` to the metre: a grainy band that is
// brightest at its top and fades out over some 14 pixels below it.
fn soft_band(depth: f32, lo: f32, hi: f32, px_per_m: f32, px: vec2<f32>) -> f32 {
    let above = max(lo - depth, 0.0) * px_per_m;
    let below = max(depth - hi, 0.0) * px_per_m;
    let grain = 0.35 + 0.65 * grain_at(vec2<u32>(u32(px.x) / 2u, u32(px.y) / 2u));
    return 0.5 * exp(-below / 7.0) * (1.0 - smoothstep(0.0, 2.5, above)) * grain;
}

// The water layer at `depth`: the caret's layer, counted across the
// thermoclines on the strip between the two. Even layers are warm, odd cold.
fn layer_at(depth: f32) -> i32 {
    var layer = i32(params.water_layer);
    for (var i = 0u; i < params.thermocline_count; i++) {
        let t = params.thermoclines[i];
        if t < params.depth_m {
            layer -= 1;
        }
        if t < depth {
            layer += 1;
        }
    }
    return layer;
}

fn is_cold(layer: i32) -> bool {
    return (layer & 1) != 0;
}

// An edge marker: a chevron with its tip `tip_px` from the strip's edge,
// pointing at that edge (`y_from_edge` grows into the strip).
fn chevron(x_from_centre: f32, y_from_edge: f32) -> f32 {
    let h = y_from_edge - 3.0;
    if h < 0.0 || h > 9.0 {
        return 0.0;
    }
    let arm = abs(abs(x_from_centre) - h * 0.9);
    return 1.0 - smoothstep(0.8, 1.8, arm);
}

// Distance in pixels from `y` to the band [lo, hi] (0 inside).
fn band_dist(y: f32, lo: f32, hi: f32) -> f32 {
    return max(max(lo - y, y - hi), 0.0);
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let size = max(in.size, vec2<f32>(1.0, 1.0));
    let px = in.uv * size;
    let span = max(params.range_bottom_m - params.range_top_m, 1.0e-3);
    let px_per_m = size.y / span;
    let depth = params.range_top_m + in.uv.y * span;
    let trace_w = size.x * params.trace_fraction;
    let ahead_x0 = max(size.x * params.ahead_fraction, trace_w);
    let flicker = 0.6 + 0.4 * step(0.5, fract(f32(params.frame) / 16.0));
    let ceiling_warn = (params.warnings & WARN_CEILING) != 0u;
    let floor_warn = (params.warnings & WARN_FLOOR) != 0u;

    // Background: the navy glass (Q270), a faint phosphor floor and scanlines.
    var col = params.face.rgb + params.dim.rgb * 0.06;

    // Water layers: the layer's tint over the whole strip, a hard edge at
    // each thermocline. Cold layers are also hatched with short dashes, so
    // the two differ by more than hue.
    // Kept calm (Q270 round 2): the tints sit well under the traces.
    let cold_here = is_cold(layer_at(depth));
    if cold_here {
        let row = floor(px.y / 10.0);
        let dash = step(fract(px.y / 10.0), 0.12) * step(fract((px.x + 6.0 * row) / 20.0), 0.3);
        col += params.cold.rgb * (0.035 + 0.07 * dash);
    } else {
        col += params.warm.rgb * 0.035;
    }

    // Graticule: every 10 m, brighter every 50 m.
    let m10 = abs(depth - round(depth / 10.0) * 10.0) * px_per_m;
    let m50 = abs(depth - round(depth / 50.0) * 50.0) * px_per_m;
    col += params.dim.rgb * (0.25 * (1.0 - smoothstep(0.0, 1.0, m10)));
    col += params.dim.rgb * (0.35 * (1.0 - smoothstep(0.0, 1.0, m50)));

    // Over-depth zone tint and the crush line.
    if depth > params.crush_depth_m {
        col += params.danger.rgb * 0.03;
    }
    let crush = abs(depth - params.crush_depth_m) * px_per_m;
    col += params.danger.rgb * line(crush, 0.8);

    // Thermocline bands: amber, shimmering along their length.
    for (var i = 0u; i < params.thermocline_count; i++) {
        let d = abs(depth - params.thermoclines[i]) * px_per_m;
        let wave = sin(px.x * 0.35 + f32(params.frame) * 0.12 + f32(i) * 1.7);
        let ripple = sin(px.x * 0.11 - f32(params.frame) * 0.05);
        let shimmer = 0.45 + 0.35 * wave * ripple + 0.2 * hash(vec2<u32>(u32(px.x) / 3u, i));
        col += params.amber.rgb * line(d, 0.6 + 0.6 * ripple * ripple) * shimmer * 0.7;
    }

    // Edge markers: a thermocline off the strip, above or below. A shimmering
    // amber edge and a chevron pointing at it (the label gives the distance).
    let mid_x = trace_w * 0.5;
    if params.marker_above != 0u {
        let shimmer = 0.6 + 0.4 * sin(px.x * 0.35 + f32(params.frame) * 0.12);
        col += params.amber.rgb * (line(px.y, 0.8) * shimmer * 0.7 + chevron(px.x - mid_x, px.y) * 0.9);
    }
    if params.marker_below != 0u {
        let y = size.y - px.y;
        let shimmer = 0.6 + 0.4 * sin(px.x * 0.35 - f32(params.frame) * 0.12);
        col += params.amber.rgb * (line(y, 0.8) * shimmer * 0.7 + chevron(px.x - mid_x, y) * 0.9);
    }

    // The trace: the samples this pixel column covers.
    if px.x < trace_w && params.sample_count > 0u {
        let s_per_px = params.history_s / trace_w;
        let age_lo = (trace_w - px.x - 1.0) * s_per_px;
        let age_hi = (trace_w - px.x) * s_per_px;
        let period = max(params.sample_period_s, 1.0e-3);
        let last = i32(params.sample_count) - 1;
        let k0 = clamp(i32(floor((age_lo - params.newest_age_s) / period)), 0, last);
        let k1 = clamp(i32(ceil((age_hi - params.newest_age_s) / period)), 0, last);
        let oldest = textureLoad(trace, vec2<i32>(last, 0), 0).w % SOFT_FLOOR;
        if age_lo <= oldest + period {
            var c_lo = 1.0e9;
            var c_hi = -1.0e9;
            var f_lo = 1.0e9;
            var f_hi = -1.0e9;
            var s_lo = 1.0e9;
            var s_hi = -1.0e9;
            var has_c = false;
            var has_f = false;
            var soft = false;
            for (var k = k0; k <= min(k1, k0 + MAX_SCAN); k++) {
                let t = textureLoad(trace, vec2<i32>(k, 0), 0);
                if t.x > OPEN {
                    c_lo = min(c_lo, t.x);
                    c_hi = max(c_hi, t.x);
                    has_c = true;
                }
                if t.y < -OPEN {
                    f_lo = min(f_lo, t.y);
                    f_hi = max(f_hi, t.y);
                    has_f = true;
                    soft = t.w >= SOFT_FLOOR;
                }
                s_lo = min(s_lo, t.z);
                s_hi = max(s_hi, t.z);
            }
            let hatch = step(fract((px.x + px.y) / 6.0), 0.2);
            let newest_part = px.x > trace_w * 0.85;
            // The sub's own depth history.
            let sd = band_dist(depth, s_lo, s_hi) * px_per_m;
            col += params.dim.rgb * 0.9 * (1.0 - smoothstep(0.0, 1.0, sd));
            if has_c {
                var tint = params.green.rgb;
                if ceiling_warn && newest_part {
                    tint = params.amber.rgb * flicker;
                }
                if depth < c_lo {
                    col += params.dim.rgb * (0.08 + 0.24 * hatch);
                }
                col += tint * line(band_dist(depth, c_lo, c_hi) * px_per_m, 0.9);
            }
            if has_f {
                var tint = params.green.rgb;
                if floor_warn && newest_part {
                    tint = params.amber.rgb * flicker;
                }
                if soft {
                    if depth > f_hi {
                        col += params.dim.rgb * 0.08;
                    }
                    col += tint * soft_band(depth, f_lo, f_hi, px_per_m, px);
                } else {
                    if depth > f_hi {
                        col += params.dim.rgb * (0.08 + 0.24 * hatch);
                    }
                    col += tint * line(band_dist(depth, f_lo, f_hi) * px_per_m, 0.9);
                }
            }
        }
    }

    // Echo blips: a tick where (and when) each return was heard, and one in
    // the caret column, fading over their lifetime.
    for (var i = 0u; i < params.blip_count; i++) {
        let b = params.blips[i];
        let fade = clamp(1.0 - b.y / max(params.blip_lifetime_s, 1.0e-3), 0.0, 1.0);
        let dy = abs(depth - b.x) * px_per_m;
        let x_heard = trace_w * (1.0 - b.y / max(params.history_s, 1.0e-3));
        let in_trace = band_dist(px.x, x_heard - 7.0, x_heard);
        let in_caret = band_dist(px.x, trace_w + 2.0, trace_w + 9.0);
        let ticks = line(max(dy, 0.0), 0.7) * (1.0 - smoothstep(0.0, 1.5, min(in_trace, in_caret)));
        // A soft echo comes back weak.
        col += params.green.rgb * ticks * fade * fade * select(1.2, 0.4, b.w > 0.5);
    }

    // Caret column: separator, caret, v_z vector.
    if px.x >= trace_w && px.x < ahead_x0 {
        let caret_y = (params.depth_m - params.range_top_m) * px_per_m;
        let warn = ceiling_warn || floor_warn;
        // The caret takes the tint of the water it is in.
        var tint = mix(params.green.rgb, params.warm.rgb, 0.6);
        if is_cold(i32(params.water_layer)) {
            tint = mix(params.green.rgb, params.cold.rgb, 0.75);
        }
        if warn {
            tint = params.amber.rgb * flicker;
        }
        // A left-pointing triangle with its tip at the trace edge.
        let cx = px.x - (trace_w + 1.0);
        let cy = abs(px.y - caret_y);
        let tri = cx >= 0.0 && cx <= 10.0 && cy <= cx * 0.55;
        if tri {
            col += tint;
        }
        // The v_z vector: from the caret to where it will be in `vz_vector_s`.
        let vx = trace_w + 0.5 * (ahead_x0 - trace_w) + 3.0;
        let end_y = caret_y + params.v_z_mps * params.vz_vector_s * px_per_m;
        let vd = band_dist(px.y, min(caret_y, end_y), max(caret_y, end_y));
        let along = line(abs(px.x - vx), 0.6) * (1.0 - smoothstep(0.0, 1.0, vd));
        col += tint * along * 0.9;
        // Arrow head: a short bar at the end.
        let head = line(abs(px.y - end_y), 0.6) * (1.0 - smoothstep(3.0, 4.0, abs(px.x - vx)));
        if abs(params.v_z_mps) * params.vz_vector_s * px_per_m > 2.0 {
            col += tint * head * 0.9;
        }
    }
    // The depth of Moss's leg: a bright bar across the caret column, with
    // notched ends; off the scale, a chevron at the edge it lies beyond.
    if params.leg_on != 0u && px.x >= trace_w && px.x < ahead_x0 {
        let leg_y = (params.leg_depth_m - params.range_top_m) * px_per_m;
        let mid = 0.5 * (trace_w + ahead_x0);
        if leg_y < 0.0 {
            col += params.green.rgb * chevron(px.x - mid, px.y);
        } else if leg_y > size.y {
            col += params.green.rgb * chevron(px.x - mid, size.y - px.y);
        } else {
            let bar = line(abs(px.y - leg_y), 0.8);
            let edge = min(px.x - trace_w, ahead_x0 - px.x);
            let notch = (1.0 - smoothstep(2.0, 3.0, edge)) * (1.0 - smoothstep(3.0, 4.0, abs(px.y - leg_y)));
            col += params.green.rgb * max(bar, notch);
        }
    }

    // The look-ahead: the ceiling and floor ahead of the bow, as the last
    // ping saw them. Dimmer as it ages; blank where no return has come back.
    if px.x >= ahead_x0 {
        if params.leg_on != 0u {
            // The leg's depth carried across, dashed: where Moss wants the
            // sub against what is ahead.
            let leg_d = abs(depth - params.leg_depth_m) * px_per_m;
            col += params.green.rgb * 0.45 * line(leg_d, 0.6) * step(fract(px.x / 8.0), 0.5);
        }
        let ahead_w = max(size.x - ahead_x0, 1.0);
        let m_per_px = max(params.ahead_scale_m, 1.0e-3) / ahead_w;
        let r = (px.x - ahead_x0) * m_per_px + params.ahead_advanced_m;
        let fade = clamp(1.0 - params.ahead_age_s / max(params.ahead_lifetime_s, 1.0e-3), 0.0, 1.0);
        let bright = 0.3 + 0.7 * fade;
        let hatch = step(fract((px.x + px.y) / 6.0), 0.2);
        let blocked = params.ahead_blocked_m >= 0.0;
        if blocked && r >= params.ahead_blocked_m {
            // Rock across the way: a wall, and nothing known behind it.
            col += params.dim.rgb * (0.08 + 0.24 * hatch) * bright;
            col += params.green.rgb * line(abs(r - params.ahead_blocked_m) / m_per_px, 0.9) * bright;
        } else if params.ahead_count > 0u && r > 0.0 {
            let spacing = max(params.ahead[0].x, 1.0e-3);
            let last = i32(params.ahead_count) - 1;
            let i = i32(round(r / spacing)) - 1;
            if i >= 0 && i <= last {
                let a = params.ahead[i];
                let b = params.ahead[min(i + 1, last)];
                if a.y > OPEN {
                    var hi = a.y;
                    var lo = a.y;
                    if b.y > OPEN {
                        lo = min(a.y, b.y);
                        hi = max(a.y, b.y);
                    }
                    if depth < lo {
                        col += params.dim.rgb * (0.08 + 0.24 * hatch) * bright;
                    }
                    col += params.green.rgb * line(band_dist(depth, lo, hi) * px_per_m, 0.9) * bright;
                }
                if a.z < -OPEN {
                    var hi = a.z;
                    var lo = a.z;
                    if b.z < -OPEN {
                        lo = min(a.z, b.z);
                        hi = max(a.z, b.z);
                    }
                    if a.w > 0.5 {
                        if depth > hi {
                            col += params.dim.rgb * 0.08 * bright;
                        }
                        col += params.green.rgb * soft_band(depth, lo, hi, px_per_m, px) * bright;
                    } else {
                        if depth > hi {
                            col += params.dim.rgb * (0.08 + 0.24 * hatch) * bright;
                        }
                        col += params.green.rgb * line(band_dist(depth, lo, hi) * px_per_m, 0.9) * bright;
                    }
                }
            }
        }
    }

    // Separators: the strip's left edge, the trace / caret border and the
    // caret / look-ahead border.
    col += params.dim.rgb * 0.8 * line(px.x, 0.5);
    col += params.dim.rgb * 0.3 * line(abs(px.x - trace_w), 0.3);
    col += params.dim.rgb * 0.3 * line(abs(px.x - ahead_x0), 0.3);

    // Scanlines and a little noise, like the scope.
    let scan = 0.88 + 0.12 * cos(px.y * 3.14159265);
    let noise = (hash(vec2<u32>(u32(px.x), u32(px.y))) - 0.5) * 0.03;
    col = col * scan + params.dim.rgb * noise;
    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
