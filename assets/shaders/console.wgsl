// The cockpit console (Q270): gunmetal panels with bevels and screws,
// recessed screens with bezels, engraved title plates. A `Material2d`
// fragment shader on a full-screen quad drawn by its own camera before the
// CRT (`crates/pinger/src/console/backdrop.rs`); the instruments draw over
// it.
//
// Self-contained (no `#import`): Bevy's 2D mesh pipeline supplies the vertex
// stage; this file declares only the fragment input it reads (`uv` at
// location 2 of Bevy's `VertexOutput`) and its material binding at group 2.
//
// Everything comes from the uniform: the palette's colours and the layout's
// rects in physical pixels (y down). Nothing reads the clock: the console
// does not move.

// keep in sync with pinger::console::backdrop::ConsoleParams (976 bytes)
struct ConsoleParams {
    console: vec4<f32>,
    edge: vec4<f32>,
    shadow: vec4<f32>,
    plate: vec4<f32>,
    face: vec4<f32>,
    resolution: vec2<f32>,
    panel_count: u32,
    screen_count: u32,
    plate_count: u32,
    scale: f32,
    _pad0: u32,
    _pad1: u32,
    panels: array<vec4<f32>, 8>,
    panel_sizes: array<vec4<f32>, 8>,
    screens: array<vec4<f32>, 24>,
    screen_bezels: array<vec4<f32>, 6>,
    plates: array<vec4<f32>, 8>,
};

@group(2) @binding(0) var<uniform> params: ConsoleParams;

struct FragmentIn {
    @builtin(position) position: vec4<f32>,
    @location(2) uv: vec2<f32>,
}

// PCG hash → [0, 1).
fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn hash2(p: vec2<i32>) -> f32 {
    return f32(pcg(u32(p.x) ^ pcg(u32(p.y) + 0x9e3779b9u)) >> 8u) * (1.0 / 16777216.0);
}

// Value noise, smooth.
fn vnoise(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash2(i);
    let b = hash2(i + vec2<i32>(1, 0));
    let c = hash2(i + vec2<i32>(0, 1));
    let d = hash2(i + vec2<i32>(1, 1));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Signed distance to a rounded rect `r` (min.xy, max.xy) with corner radius `k`.
fn sd_rect(p: vec2<f32>, r: vec4<f32>, k: f32) -> f32 {
    let c = 0.5 * (r.xy + r.zw);
    let h = 0.5 * (r.zw - r.xy) - vec2<f32>(k);
    let q = abs(p - c) - h;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - k;
}

// Coverage of the inside of a distance field, anti-aliased over one pixel.
fn cover(d: f32) -> f32 {
    return 1.0 - smoothstep(-0.5, 0.5, d);
}

// Brushed metal: fine horizontal streaks and a slow mottle.
fn brushed(p: vec2<f32>, s: f32) -> f32 {
    let streak = vnoise(vec2<f32>(p.x / (40.0 * s), p.y / (0.9 * s)));
    let mottle = vnoise(p / (180.0 * s));
    return 0.85 + 0.12 * streak + 0.10 * mottle;
}

// A screw head of radius `rad` at `c`: domed, with a slot at angle `a`.
fn screw(p: vec2<f32>, c: vec2<f32>, rad: f32, a: f32, col: vec3<f32>) -> vec3<f32> {
    let d = length(p - c);
    if d > rad + 1.5 {
        return col;
    }
    // A dark countersink ring, then the dome lit from the top left.
    var out = mix(col, params.shadow.rgb, cover(d - rad - 1.0) * 0.8);
    let n = (p - c) / max(rad, 1.0);
    let light = clamp(0.55 - 0.45 * dot(n, vec2<f32>(0.6, 0.8)), 0.0, 1.0);
    let head = mix(params.console.rgb * 0.8, params.edge.rgb * 1.15, light);
    let dir = vec2<f32>(cos(a), sin(a));
    let across = abs(dot(p - c, vec2<f32>(-dir.y, dir.x)));
    let slot = (1.0 - smoothstep(0.08 * rad, 0.08 * rad + 1.0, across)) * step(d, 0.8 * rad);
    out = mix(out, mix(head, params.shadow.rgb, slot * 0.85), cover(d - rad));
    return out;
}

@fragment
fn fragment(in: FragmentIn) -> @location(0) vec4<f32> {
    let p = in.uv * params.resolution;
    let s = max(params.scale, 0.5);

    // The cabin behind the console: near black, faintly brushed.
    var col = params.shadow.rgb * brushed(p, s);

    // Panels: a soft drop shadow, the plate, its bevel and four screws.
    for (var i = 0u; i < min(params.panel_count, 8u); i = i + 1u) {
        let r = params.panels[i];
        let k = params.panel_sizes[i];
        let d = sd_rect(p, r, k.x);
        // Drop shadow below and right.
        let ds = sd_rect(p - vec2<f32>(2.0, 3.0) * s, r, k.x);
        col = mix(col, params.shadow.rgb * 0.4, (1.0 - smoothstep(0.0, 6.0 * s, ds)) * 0.6 * step(0.0, d));
        if d < 1.0 {
            let h = clamp((p.y - r.y) / max(r.w - r.y, 1.0), 0.0, 1.0);
            // Lit from above: brighter at the top, falling off down the panel.
            var plate = params.console.rgb * brushed(p, s) * (1.12 - 0.24 * h);
            // Bevel: lit along the top and left edges, shaded along the
            // bottom and right.
            let to_left = p.x - r.x;
            let to_right = r.z - p.x;
            let to_top = p.y - r.y;
            let to_bottom = r.w - p.y;
            let edge = min(min(to_left, to_right), min(to_top, to_bottom));
            if edge < k.y {
                let w = 1.0 - edge / max(k.y, 1.0);
                if to_top <= edge + 0.01 || to_left <= edge + 0.01 {
                    plate = mix(plate, params.edge.rgb, 0.55 * w);
                } else {
                    plate = mix(plate, params.shadow.rgb, 0.55 * w);
                }
            }
            // An engraved groove inside the edge: a dark cut with a lit
            // lower lip.
            let g = edge - 2.2 * k.y;
            plate = mix(plate, params.shadow.rgb, 0.45 * (1.0 - smoothstep(0.0, 0.9 * s, abs(g))));
            plate = mix(plate, params.edge.rgb, 0.22 * (1.0 - smoothstep(0.0, 0.9 * s, abs(g - 1.2 * s))));
            // Screws in the corners.
            let inset = 2.4 * k.z + k.y;
            let corners = array<vec2<f32>, 4>(
                vec2<f32>(r.x + inset, r.y + inset),
                vec2<f32>(r.z - inset, r.y + inset),
                vec2<f32>(r.x + inset, r.w - inset),
                vec2<f32>(r.z - inset, r.w - inset),
            );
            for (var j = 0u; j < 4u; j = j + 1u) {
                let a = 6.2831853 * hash2(vec2<i32>(i32(i * 4u + j), 17));
                plate = screw(p, corners[j], k.z, a, plate);
            }
            col = mix(col, plate, cover(d));
        }
    }

    // Screens: a recess with a dark bezel (shadowed at the top, a lit lip at
    // the bottom), then the navy glass, a little brighter in the middle.
    for (var i = 0u; i < min(params.screen_count, 24u); i = i + 1u) {
        let r = params.screens[i];
        let b = params.screen_bezels[i / 4u][i % 4u];
        let corner = max(0.6 * b, 1.0);
        let d = sd_rect(p, r, corner);
        if d < b + 1.0 {
            let h = clamp((p.y - (r.y - b)) / max(r.w - r.y + 2.0 * b, 1.0), 0.0, 1.0);
            let rim = mix(params.shadow.rgb * 1.2, params.console.rgb * 0.75, h);
            let lip = (1.0 - smoothstep(0.0, 1.2 * s, abs(d - b + 0.8 * s))) * step(0.6, h);
            var bezel = mix(rim, params.edge.rgb * 0.8, lip * 0.7);
            col = mix(col, bezel, cover(d - b));
            let c = 0.5 * (r.xy + r.zw);
            let half = max(0.5 * (r.zw - r.xy), vec2<f32>(1.0));
            let q = (p - c) / half;
            var glass = params.face.rgb * (1.15 - 0.3 * dot(q, q) * 0.5);
            // Recessed: the bezel's shadow falls on the glass along its top
            // and left edges.
            let from_top = p.y - r.y;
            let from_left = p.x - r.x;
            let shade = max(
                1.0 - smoothstep(0.0, 1.6 * b, from_top),
                0.6 * (1.0 - smoothstep(0.0, 1.1 * b, from_left)),
            );
            glass = glass * (1.0 - 0.55 * shade);
            col = mix(col, glass, cover(d));
        }
    }

    // Title plates: dark, inset (shadowed at the top, lit along the bottom).
    for (var i = 0u; i < min(params.plate_count, 8u); i = i + 1u) {
        let r = params.plates[i];
        let k = min(3.0 * s, 0.25 * (r.w - r.y));
        let d = sd_rect(p, r, k);
        if d < 2.0 * s {
            let h = clamp((p.y - r.y) / max(r.w - r.y, 1.0), 0.0, 1.0);
            let ring = mix(params.shadow.rgb, params.edge.rgb * 0.9, smoothstep(0.3, 1.0, h));
            col = mix(col, ring, cover(d - 1.2 * s));
            col = mix(col, params.plate.rgb * (1.1 - 0.2 * h), cover(d));
        }
    }
    return vec4<f32>(col, 1.0);
}
