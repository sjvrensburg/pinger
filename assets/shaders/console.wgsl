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
    // Fine machining sits under uneven oxidised paint; it is anchored to
    // the physical panel, never crawling with the simulation clock.
    let grain = hash2(vec2<i32>(floor(p / s)));
    let scratches = smoothstep(0.78, 0.96,
        vnoise(vec2<f32>(p.x / (65.0 * s), p.y / (0.45 * s))));
    return 0.65 + 0.32 * streak + 0.20 * mottle + 0.05 * grain + 0.14 * scratches;
}

// A screw head of radius `rad` at `c`: domed, with a slot at angle `a`.
fn screw(p: vec2<f32>, c: vec2<f32>, rad: f32, a: f32, col: vec3<f32>) -> vec3<f32> {
    let d = length(p - c);
    if d > rad + 4.0 {
        return col;
    }
    // A dark countersink ring, then the dome lit from the top left.
    let seat = 1.0 - smoothstep(rad, rad + 4.0, d);
    var out = mix(col, params.shadow.rgb * 0.25, seat * 0.95);
    let xy = (p - c) / max(rad, 1.0);
    let n = normalize(vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.01))));
    let lamp = normalize(vec3<f32>(-0.45, -0.65, 0.8));
    let diffuse = max(dot(n, lamp), 0.0);
    let glint = pow(max(reflect(-lamp, n).z, 0.0), 20.0);
    let head = params.console.rgb * 0.35
        + params.edge.rgb * (0.9 * diffuse + 0.65 * glint);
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
            var plate = params.console.rgb * brushed(p, s) * (1.75 - 0.95 * h);
            // Bevel: lit along the top and left edges, shaded along the
            // bottom and right.
            let to_left = p.x - r.x;
            let to_right = r.z - p.x;
            let to_top = p.y - r.y;
            let to_bottom = r.w - p.y;
            let edge = min(min(to_left, to_right), min(to_top, to_bottom));
            var normal = vec3<f32>(0.0, 0.0, 1.0);
            let bevel_width = max(2.4 * k.y, 4.0 * s);
            if edge < bevel_width {
                let slope = 1.8 * (1.0 - edge / bevel_width);
                if to_top <= edge + 0.01 { normal.y = -slope; }
                if to_bottom <= edge + 0.01 { normal.y = slope; }
                if to_left <= edge + 0.01 { normal.x = -slope; }
                if to_right <= edge + 0.01 { normal.x = slope; }
                normal = normalize(normal);
            }
            let lamp = normalize(vec3<f32>(-0.35, -0.55, 0.8));
            plate *= 0.32 + 0.9 * max(dot(normal, lamp), 0.0);
            let specular = pow(max(reflect(-lamp, normal).z, 0.0), 26.0);
            plate += params.edge.rgb * (0.45 * specular);
            // An engraved groove inside the edge: a dark cut with a lit
            // lower lip.
            let g = edge - 2.2 * k.y;
            plate = mix(plate, params.shadow.rgb, 0.45 * (1.0 - smoothstep(0.0, 0.9 * s, abs(g))));
            plate = mix(plate, params.edge.rgb, 0.22 * (1.0 - smoothstep(0.0, 0.9 * s, abs(g - 1.2 * s))));
            // Rounded panel relief: a broad overhead reflection
            // and a contact shadow near the lower edge give the metal thickness.
            let local = (p - r.xy) / max(r.zw - r.xy, vec2<f32>(1.0));
            let sheen = exp(-18.0 * pow(local.y + 0.16 * local.x - 0.18, 2.0));
            plate += params.edge.rgb * (0.24 * sheen);
            let seam = 1.0 - smoothstep(k.y, 5.0 * k.y, edge);
            let patina = vnoise(p / (22.0 * s));
            plate *= 1.0 - 0.45 * seam * patina;
            // Sparse exposed metal along handled edges, never over a readout.
            let wear = smoothstep(0.64, 0.88, vnoise(p / (3.0 * s)));
            let edge_wear = (1.0 - smoothstep(0.0, 2.5 * s, abs(edge - k.y))) * wear;
            plate = mix(plate, params.edge.rgb * 1.1, 0.50 * edge_wear);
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
        // Contact shadow belongs to the existing recess, without moving it.
        let contact = (1.0 - smoothstep(b, b + 6.0 * s, d)) * step(b, d);
        col *= 1.0 - 0.40 * contact;
        if d < b + 1.0 {
            let h = clamp((p.y - (r.y - b)) / max(r.w - r.y + 2.0 * b, 1.0), 0.0, 1.0);
            let rim = mix(params.shadow.rgb * 0.35, params.console.rgb * 1.2, h * h);
            let lip = (1.0 - smoothstep(0.0, 1.2 * s, abs(d - b + 0.8 * s))) * step(0.6, h);
            var bezel = mix(rim, params.edge.rgb * 1.25, lip * 0.95);
            col = mix(col, bezel, cover(d - b));
            let c = 0.5 * (r.xy + r.zw);
            let half = max(0.5 * (r.zw - r.xy), vec2<f32>(1.0));
            let q = (p - c) / half;
            var glass = params.face.rgb * (1.05 - 0.5 * dot(q, q) * 0.5);
            // Recessed: the bezel's shadow falls on the glass along its top
            // and left edges.
            let from_top = p.y - r.y;
            let from_left = p.x - r.x;
            let shade = max(
                1.0 - smoothstep(0.0, 2.8 * b, from_top),
                0.6 * (1.0 - smoothstep(0.0, 1.8 * b, from_left)),
            );
            glass = glass * (1.0 - 0.80 * shade);
            // A soft grazing reflection on the upper glass, not a bright
            // stripe through the readings. The rim remains the same size.
            let reflection = exp(-18.0 * pow(q.y + 0.72 + 0.18 * q.x, 2.0));
            let glint = exp(-95.0 * pow(q.y + 0.91 + 0.14 * q.x, 2.0));
            let fresnel = 0.35 + 0.65 * pow(max(abs(q.x), abs(q.y)), 3.0);
            glass += params.edge.rgb * fresnel * (0.10 * reflection + 0.045 * glint);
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
