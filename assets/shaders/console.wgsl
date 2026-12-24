// The cockpit console (Q270, Q334): matte painted panels under one overhead
// lamp, screens in cast frames that glow onto the paint, engraved title plates. A `Material2d`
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

// Matte, slightly orange-peeled paint over metal. Anchored to the panel,
// never crawling with the simulation clock.
fn paint(p: vec2<f32>, s: f32) -> f32 {
    let mottle = vnoise(p / (110.0 * s));
    let peel = vnoise(p / (2.2 * s));
    let grain = hash2(vec2<i32>(floor(p / s)));
    return 0.88 + 0.16 * mottle + 0.07 * peel + 0.05 * grain;
}

// The cabin's one lamp hangs over the console: a pool of light at the top
// middle that dies away towards the sides and the bottom corners.
fn lamp_at(p: vec2<f32>) -> f32 {
    let q = (p / params.resolution - vec2<f32>(0.5, 0.0)) * vec2<f32>(1.35, 0.95);
    return 0.30 + 0.95 * exp(-2.1 * dot(q, q));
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
    let head = (params.console.rgb * 0.30
        + params.edge.rgb * (0.55 * diffuse + 0.55 * glint)) * lamp_at(c);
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

    let light = lamp_at(p);
    // The cabin behind the console: near black.
    var col = params.shadow.rgb * paint(p, s) * (0.5 + 0.7 * light);

    // Panels: a drop shadow, the painted plate, its rounded edge and four
    // screws. The upper row stands upright under the lamp; the lower row is a
    // desk that slopes towards the pilot, in the shade of the row above it.
    for (var i = 0u; i < min(params.panel_count, 8u); i = i + 1u) {
        let r = params.panels[i];
        let k = params.panel_sizes[i];
        let d = sd_rect(p, r, k.x);
        let ds = sd_rect(p - vec2<f32>(0.0, 4.0) * s, r, k.x);
        col = mix(col, params.shadow.rgb * 0.15, (1.0 - smoothstep(0.0, 9.0 * s, ds)) * 0.85 * step(0.0, d));
        if d < 1.0 {
            let desk = smoothstep(0.10, 0.20, r.y / params.resolution.y);
            let to_left = p.x - r.x;
            let to_right = r.z - p.x;
            let to_top = p.y - r.y;
            let to_bottom = r.w - p.y;
            let edge = min(min(to_left, to_right), min(to_top, to_bottom));
            let h = clamp(to_top / max(r.w - r.y, 1.0), 0.0, 1.0);
            // An upright plate darkens downwards; the desk catches the lamp
            // just below its top, then turns away from it.
            let upright = 1.12 - 0.42 * h;
            let overhang = 1.0 - 0.78 * exp(-to_top / (14.0 * s));
            let sloped = (1.22 - 0.62 * h) * overhang;
            var plate = params.console.rgb * paint(p, s) * (0.80 * light * mix(upright, sloped, desk));
            // The rounded edge: lit along the top, a hint at the sides
            // (stronger on the side turned to the lamp), dark underneath.
            let w = max(1.6 * k.y, 3.0 * s);
            let from_lamp = (p.x / params.resolution.x - 0.5) * 2.0;
            let top_lip = 1.0 - smoothstep(0.0, w, to_top);
            let left_lip = (1.0 - smoothstep(0.0, w, to_left)) * clamp(0.35 + 0.5 * from_lamp, 0.05, 1.0);
            let right_lip = (1.0 - smoothstep(0.0, w, to_right)) * clamp(0.35 - 0.5 * from_lamp, 0.05, 1.0);
            let under = 1.0 - smoothstep(0.0, 1.6 * w, to_bottom);
            plate += params.edge.rgb * (0.42 * light * max(top_lip, max(left_lip, right_lip)));
            plate *= 1.0 - 0.65 * under;
            // Paint worn to bare metal along the handled edges.
            let wear = smoothstep(0.66, 0.90, vnoise(p / (3.0 * s)));
            let edge_wear = (1.0 - smoothstep(0.0, 2.0 * s, abs(edge - k.y))) * wear;
            plate = mix(plate, params.edge.rgb * (0.9 * light), 0.40 * edge_wear);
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

    // Screens: a cast frame standing proud of the panel, its inner walls
    // going down to the navy glass, whose light spills onto the paint.
    for (var i = 0u; i < min(params.screen_count, 24u); i = i + 1u) {
        let r = params.screens[i];
        let b = params.screen_bezels[i / 4u][i % 4u];
        let corner = max(0.6 * b, 1.0);
        let d = sd_rect(p, r, corner);
        // The frame's own shadow on the panel, below it.
        let ds = sd_rect(p - vec2<f32>(0.0, 0.9 * b), r, corner);
        col *= 1.0 - 0.70 * (1.0 - smoothstep(b, b + 6.0 * s, ds)) * step(b, d);
        // The glow of the screen on the metal around it.
        if d > b {
            col += params.face.rgb * (1.1 * exp(-(d - b) / (12.0 * s)));
        }
        if d < b + 1.0 {
            // Four faces, mitred at the corners. The pilot sits in front of
            // the middle of the console and so sees into each recess: the
            // wall on the far side faces them and catches light.
            let c0 = 0.5 * (r.xy + r.zw);
            let h0 = 0.5 * (r.zw - r.xy);
            let o = p - c0;
            let ex = abs(o.x) - h0.x;
            let ey = abs(o.y) - h0.y;
            let across = (0.5 * params.resolution.x - c0.x) / params.resolution.x;
            var outer = 0.0;
            var inner = 0.0;
            if ey > ex {
                outer = select(0.10, 1.15, o.y < 0.0);
                inner = select(1.30, 0.0, o.y < 0.0);
            } else {
                let side = sign(o.x);
                outer = 0.42 + 0.5 * side * across;
                inner = 0.42 - 1.6 * side * across;
            }
            // From the glass (0) to the frame's outer edge (1).
            let t = clamp(d / max(b, 1.0), 0.0, 1.0);
            let crown = exp(-26.0 * pow(t - 0.72, 2.0));
            let shape = mix(clamp(inner, 0.02, 1.3), outer, smoothstep(0.35, 0.75, t));
            var bezel = params.console.rgb * (0.10 + 1.15 * shape) * light;
            bezel += params.edge.rgb * (0.85 * crown * shape * light);
            // The glass lights the walls next to it.
            bezel += params.face.rgb * (0.9 * (1.0 - smoothstep(0.0, 0.6, t)));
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
            // A thin raised rim round a dark plate.
            let ring = params.edge.rgb * (light * mix(0.75, 0.30, h));
            col = mix(col, ring, cover(d - 1.2 * s));
            col = mix(col, params.plate.rgb * (light * (1.05 - 0.25 * h)), cover(d));
        }
    }
    return vec4<f32>(col, 1.0);
}
