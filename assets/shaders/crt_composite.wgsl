// CRT composite (P1-07): the phosphor display texture → the screen, as an old
// PPI sonar scope. A `Material2d` fragment shader on a full-screen quad drawn
// by its own camera (`crates/pinger/src/crt/mod.rs`).
//
// Self-contained (no `#import`): Bevy's 2D mesh pipeline supplies the vertex
// stage; this file declares only the fragment inputs it reads (`uv` at
// location 2 of Bevy's `VertexOutput`, and the pixel position) and its own
// material bindings at group 2 (`MATERIAL_2D_BIND_GROUP_INDEX`, pinned by
// `crates/pinger/tests/crt.rs`).
//
// Layout: the scope tube fills the left `scope_fraction` of the screen; the
// right strip stays black for the fathometer (P2-11). Inside the tube a round
// PPI shows `view_cells` cells across, centred on `view_centre`, north up
// (`rotation` 0).
//
// Line map (Rust mirror in `crates/pinger/src/crt/mapping.rs`):
//
// | Rust (`crt::mapping`)  | WGSL                 |
// |------------------------|----------------------|
// | `scope_coords`         | `scope_coords`       |
// | `barrel`               | `barrel`             |
// | `rotate`               | `rotate`             |
// | `ppi_offset`           | `ppi_offset`         |
// | `logical_to_storage`   | `logical_to_storage` |
// | `tone`                 | `tone`               |
//
// Display texture channels (P1-06): r = green persistence (walls and open
// water), g = amber, b = the green persistence of a creature's outline, shown
// in the contact colour (Q303). Effects, all 0 = clean image:
// curvature, scanlines, vignette, glow (bright-pass, 4 taps), noise floor,
// flicker, graticule. Noise and flicker hash the frame counter and a seed
// from the run seed: reproducible, never wall-clock.
//
// Passive ambient sweep (P2-18, `crates/pinger/src/crt/passive.rs`): in a
// dive, faint dots (an R8 texture of displayed brightness centred on the PPI
// centre, `texel_cells` per texel) and a one-pixel beam line from the centre
// out to the range, both blended into the green channel by `max` so a ping's
// glow over a dot does not add up. `texel_cells` 0 switches it off.
//
// Bearing ring and sweep smear (P5-06, `crates/pinger/src/crt/bearing.rs`):
// what the hydrophone hears, as phosphor. The ring is a set of arcs just
// inside the PPI rim, one per lit bearing sector (persistence per sector,
// `sector_count` 0: no ring), plus a faint track; the smear is up to 16
// streaks from the PPI centre along heard bearings, tapering to dark at the
// sweep's range. Both go through the green tone curve and blend by `max`.

// keep in sync with pinger::crt::params::CrtParams (224 bytes)
struct CrtParams {
    green: vec4<f32>,
    amber: vec4<f32>,
    contact: vec4<f32>,
    face: vec4<f32>,
    origin_wrapped: vec2<i32>,
    grid_size: u32,
    frame: u32,
    view_centre: vec2<f32>,
    view_cells: f32,
    rotation: f32,
    resolution: vec2<f32>,
    scope_fraction: f32,
    ppi_radius: f32,
    green_gain: f32,
    amber_gain: f32,
    contact_gain: f32,
    curvature: f32,
    scanline_intensity: f32,
    scanline_period_px: f32,
    vignette_intensity: f32,
    glow_intensity: f32,
    glow_threshold: f32,
    glow_radius_cells: f32,
    noise_intensity: f32,
    flicker_intensity: f32,
    graticule_intensity: f32,
    ring_spacing_cells: f32,
    seed: u32,
    overlay_alpha: f32,
    sub_forward: vec2<f32>,
    sub_half_length_cells: f32,
    sub_half_beam_cells: f32,
    sub_intensity: f32,
    tick_step_deg: f32,
    tick_major_deg: f32,
    tick_length: f32,
    condensation_strength: f32,
    condensation_noise_scale: f32,
    condensation_reach: f32,
    _pad_crt: f32,
}

// keep in sync with pinger::crt::passive::PassiveParams (32 bytes)
struct PassiveParams {
    bearing: f32,
    range_cells: f32,
    line: f32,
    texel_cells: f32,
    half: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

// keep in sync with pinger::crt::bearing::BearingParams (592 bytes)
struct BearingParams {
    sectors: array<vec4<f32>, 18>,
    smears: array<vec4<f32>, 16>,
    sector_count: u32,
    smear_count: u32,
    ring_radius: f32,
    ring_width_px: f32,
    arc_fill: f32,
    track: f32,
    _pad0: u32,
    _pad1: u32,
    // Linear RGB of sounds from across a thermocline (the fathometer's tint
    // of the water layers next to the sub's).
    layer_tint: vec4<f32>,
}

@group(2) @binding(0) var<uniform> params: CrtParams;
@group(2) @binding(1) var phosphor: texture_2d<f32>;
// Presentation overlay (pinger::crt::CrtOverlay), same storage order as `phosphor`.
@group(2) @binding(2) var overlay: texture_2d<f32>;
// Passive ambient sweep (pinger::crt::passive): beam and dot texture.
@group(2) @binding(3) var<uniform> passive: PassiveParams;
@group(2) @binding(4) var passive_dots: texture_2d<f32>;
// Bearing ring and sweep smear (pinger::crt::bearing).
@group(2) @binding(5) var<uniform> bearings: BearingParams;

struct FragmentIn {
    @builtin(position) position: vec4<f32>,
    @location(2) uv: vec2<f32>,
}

const TAU: f32 = 6.28318530718;

// uv → scope coordinates [-1, 1]², y up. `ok` is false in the right strip.
struct Scope {
    c: vec2<f32>,
    ok: bool,
}

fn scope_coords(uv: vec2<f32>, scope_fraction: f32) -> Scope {
    let c = vec2<f32>(uv.x / scope_fraction * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    return Scope(c, uv.x <= scope_fraction);
}

fn barrel(c: vec2<f32>, curvature: f32, aspect: f32) -> vec2<f32> {
    let d = c * vec2<f32>(aspect, 1.0);
    let r2 = dot(d, d) / (aspect * aspect + 1.0);
    return c * (1.0 + curvature * r2);
}

fn rotate(v: vec2<f32>, angle: f32) -> vec2<f32> {
    let s = sin(angle);
    let c = cos(angle);
    return vec2<f32>(c * v.x - s * v.y, s * v.x + c * v.y);
}

// Cells from the PPI centre (x east, y north). `ok` is false outside the circle.
struct Ppi {
    offset: vec2<f32>,
    radius: f32,
    ok: bool,
}

fn ppi_offset(c: vec2<f32>, aspect: f32, ppi_radius: f32, view_cells: f32, rotation: f32) -> Ppi {
    let p = c * vec2<f32>(aspect, 1.0);
    let r = length(p);
    return Ppi(rotate(p / ppi_radius * (view_cells * 0.5), rotation), r, r <= ppi_radius);
}

// Logical cell → storage texel (ADR 0003). `ok` is false outside the window.
struct Texel {
    s: vec2<i32>,
    ok: bool,
}

fn logical_to_storage(logical: vec2<f32>, origin_wrapped: vec2<i32>, n: u32) -> Texel {
    let l = vec2<i32>(floor(logical));
    let ni = i32(n);
    let ok = l.x >= 0 && l.y >= 0 && l.x < ni && l.y < ni;
    // Both terms in 0..n: the sum is in 0..2n, so `%` is a wrap.
    let s = (origin_wrapped + clamp(l, vec2<i32>(0), vec2<i32>(ni - 1))) % vec2<i32>(ni);
    return Texel(s, ok);
}

fn tone(x: f32, gain: f32) -> f32 {
    return 1.0 - exp(-gain * max(x, 0.0));
}

// Phosphor brightness (green, amber, contact) after the tone curve at a logical position.
fn phosphor_at(logical: vec2<f32>) -> vec3<f32> {
    let t = logical_to_storage(logical, params.origin_wrapped, params.grid_size);
    if !t.ok {
        return vec3<f32>(0.0);
    }
    let v = textureLoad(phosphor, t.s, 0);
    return vec3<f32>(
        tone(v.r, params.green_gain),
        tone(v.g, params.amber_gain),
        tone(v.b, params.contact_gain),
    );
}

fn palette(b: vec3<f32>) -> vec3<f32> {
    return params.green.rgb * b.x + params.amber.rgb * b.y + params.contact.rgb * b.z;
}

// PCG hash (Jarzynski & Olano 2020) → [0, 1).
fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn hash01(v: u32) -> f32 {
    return f32(pcg(v) >> 8u) * (1.0 / 16777216.0);
}

// Anti-aliased line of half-width `w` at distance `d`.
fn line(d: f32, w: f32) -> f32 {
    return 1.0 - smoothstep(0.5 * w, 1.5 * w, abs(d));
}

// Passive sweep brightness (after the tone curve) at `offset` cells from the
// PPI centre (x east, y north): the dot texture and the beam line.
fn passive_at(offset: vec2<f32>, cells_per_px: f32) -> f32 {
    if passive.texel_cells <= 0.0 {
        return 0.0;
    }
    var b = 0.0;
    let side = i32(2u * passive.half);
    let t = vec2<i32>(floor(offset / passive.texel_cells)) + vec2<i32>(i32(passive.half));
    if t.x >= 0 && t.y >= 0 && t.x < side && t.y < side {
        b = textureLoad(passive_dots, t, 0).r;
    }
    if passive.line > 0.0 {
        let dir = vec2<f32>(sin(passive.bearing), cos(passive.bearing));
        let along = dot(offset, dir);
        let across = offset.x * dir.y - offset.y * dir.x;
        let on = select(0.0, 1.0, along >= 0.0 && along <= passive.range_cells);
        b = max(b, passive.line * on * line(across / cells_per_px, 1.0));
    }
    return b;
}

// Sweep smear brightness (after the tone curve) at `offset` cells from the
// PPI centre: the brightest streak there, as (green, layer tint). A streak
// with a negative persistence came across a thermocline: dashed, in the tint
// of the water layer beyond it.
fn smear_at(offset: vec2<f32>, cells_per_px: f32) -> vec2<f32> {
    var b = vec2<f32>(0.0);
    for (var i = 0u; i < min(bearings.smear_count, 16u); i = i + 1u) {
        let s = bearings.smears[i];
        let dir = vec2<f32>(sin(s.x), cos(s.x));
        let along = dot(offset, dir);
        let across = offset.x * dir.y - offset.y * dir.x;
        if along >= 0.0 && along <= s.y && s.y > 0.0 {
            let p = abs(s.z) * (1.0 - along / s.y);
            let v = tone(p, params.green_gain) * line(across / cells_per_px, 2.0 * s.w);
            if s.z < 0.0 {
                b.y = max(b.y, v * step(fract(along / (10.0 * cells_per_px)), 0.6));
            } else {
                b.x = max(b.x, v);
            }
        }
    }
    return b;
}

// Bearing ring brightness (after the tone curve) at `offset` cells from the
// PPI centre, `from_ring_px` pixels from the ring's radius, as (green,
// layer tint). A sector with a negative persistence is lit by a sound from
// across a thermocline: the tint of the water layer beyond it, with a gap in
// the middle of the arc.
fn ring_at(offset: vec2<f32>, from_ring_px: f32) -> vec2<f32> {
    let n = min(bearings.sector_count, 72u);
    if n == 0u {
        return vec2<f32>(0.0);
    }
    let radial = line(from_ring_px, bearings.ring_width_px);
    if radial <= 0.0 {
        return vec2<f32>(0.0);
    }
    // Compass bearing in sectors (sector k centred on k sectors).
    let turn = atan2(offset.x, offset.y) / TAU;
    let pos = (turn - floor(turn)) * f32(n);
    let nearest = round(pos);
    let k = u32(nearest) % n;
    let off = abs(pos - nearest);
    let half = 0.5 * bearings.arc_fill;
    let ends = 1.0 - smoothstep(half - 0.06, half, off);
    let raw = bearings.sectors[k / 4u][k % 4u];
    let track = tone(bearings.track, params.green_gain) * radial;
    if raw < 0.0 {
        let gap = smoothstep(0.06, 0.1, off);
        return vec2<f32>(track, tone(-raw * ends * gap, params.green_gain) * radial);
    }
    return vec2<f32>(tone(max(raw * ends, bearings.track), params.green_gain) * radial, 0.0);
}

@fragment
fn fragment(in: FragmentIn) -> @location(0) vec4<f32> {
    let res = params.resolution;
    let aspect = res.x * params.scope_fraction / res.y;
    let scope = scope_coords(in.uv, params.scope_fraction);
    let c = barrel(scope.c, params.curvature, aspect);
    // One pixel in scope coordinates (vertical), for anti-aliased edges and lines.
    let px = 2.0 / res.y;
    let face = select(0.0, 1.0, scope.ok) * (1.0 - smoothstep(1.0 - px, 1.0, max(abs(c.x), abs(c.y))));
    if face <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    let ppi = ppi_offset(c, aspect, params.ppi_radius, params.view_cells, params.rotation);
    let inside = select(0.0, 1.0, ppi.ok);
    let logical = params.view_centre + ppi.offset;

    // Phosphor (with the passive sweep in green), palette, glow.
    var lit = phosphor_at(logical);
    var tinted = 0.0;
    if ppi.ok {
        let cells_per_px = params.view_cells / (params.ppi_radius * res.y);
        lit.x = max(lit.x, passive_at(ppi.offset, cells_per_px));
        let smear = smear_at(ppi.offset, cells_per_px);
        let from_ring_px = (ppi.radius - params.ppi_radius * bearings.ring_radius) / px;
        let ring = ring_at(ppi.offset, from_ring_px);
        lit.x = max(lit.x, max(smear.x, ring.x));
        tinted = max(smear.y, ring.y);
    }
    // The unlit glass (Q270): deep navy, a little darker off the PPI.
    var colour = (palette(lit) + bearings.layer_tint.rgb * tinted) * inside
        + params.face.rgb * (0.55 + 0.45 * inside);
    if params.glow_intensity > 0.0 && ppi.ok {
        let r = params.glow_radius_cells;
        let k = vec3<f32>(params.glow_threshold);
        var bright = vec3<f32>(0.0);
        bright += max(phosphor_at(logical + vec2<f32>(r, 0.0)) - k, vec3<f32>(0.0));
        bright += max(phosphor_at(logical - vec2<f32>(r, 0.0)) - k, vec3<f32>(0.0));
        bright += max(phosphor_at(logical + vec2<f32>(0.0, r)) - k, vec3<f32>(0.0));
        bright += max(phosphor_at(logical - vec2<f32>(0.0, r)) - k, vec3<f32>(0.0));
        colour += palette(bright) * (0.25 * params.glow_intensity);
    }

    // Presentation overlay (e.g. the sandbox's materials), same mapping as the phosphor.
    if params.overlay_alpha > 0.0 && ppi.ok {
        let t = logical_to_storage(logical, params.origin_wrapped, params.grid_size);
        if t.ok {
            let o = textureLoad(overlay, t.s, 0);
            colour = mix(colour, o.rgb, o.a * params.overlay_alpha);
        }
    }

    // Graticule: PPI rim, range rings, centre cross (lines one pixel wide).
    if params.graticule_intensity > 0.0 {
        let cells_per_px = params.view_cells / (params.ppi_radius * res.y);
        let d = length(ppi.offset);
        let ring = d - params.ring_spacing_cells * round(d / params.ring_spacing_cells);
        let local = rotate(ppi.offset, -params.rotation);
        var g = max(line(ring / cells_per_px, 1.0), max(line(local.x / cells_per_px, 1.0), line(local.y / cells_per_px, 1.0))) * inside;
        g = max(g, line((ppi.radius - params.ppi_radius) / px, 1.5));
        // Bearing ticks inside the rim (world bearings: 0 north, clockwise),
        // a long one every `tick_major_deg`.
        if params.tick_step_deg > 0.0 && d > 0.0 {
            let deg = degrees(atan2(ppi.offset.x, ppi.offset.y));
            let at = params.tick_step_deg * round(deg / params.tick_step_deg);
            let across_px = radians(deg - at) * d / cells_per_px;
            var length_share = params.tick_length;
            if params.tick_major_deg > 0.0
                && abs(at - params.tick_major_deg * round(at / params.tick_major_deg)) < 0.5 * params.tick_step_deg {
                length_share = 2.0 * params.tick_length;
            }
            let share = d / (0.5 * params.view_cells);
            // Short marks need more light than the long lines to read.
            g = max(g, 3.0 * line(across_px, 1.5) * step(1.0 - length_share, share) * inside);
        }
        colour += params.green.rgb * (g * params.graticule_intensity);
    }

    // The sub at the centre, to scale (Q256): the hull's outline (an ellipse,
    // as the hull is in the vessel model) and a heading line one hull length
    // out from the bow.
    if params.sub_intensity > 0.0 && params.sub_half_length_cells > 0.0 && ppi.ok {
        let cells_per_px = params.view_cells / (params.ppi_radius * res.y);
        let f = params.sub_forward;
        let along = dot(ppi.offset, f);
        let across = dot(ppi.offset, vec2<f32>(f.y, -f.x));
        let a = params.sub_half_length_cells;
        let b = max(params.sub_half_beam_cells, 1e-3);
        let q = vec2<f32>(along / a, across / b);
        let e = length(q);
        // Distance to the ellipse, first order: (e - 1) / |grad e|.
        let grad = length(vec2<f32>(q.x / a, q.y / b)) / max(e, 1e-4);
        let hull = line((e - 1.0) / max(grad, 1e-4) / cells_per_px, 1.0);
        let ahead = step(a, along) * step(along, 3.0 * a);
        let heading_line = line(across / cells_per_px, 1.0) * ahead;
        colour += params.green.rgb * (max(hull, heading_line) * params.sub_intensity);
    }

    // Noise floor: sparse speckle (cubed hash) per pixel and frame, seeded;
    // dimmer on the glass outside the PPI.
    let pix = vec2<u32>(in.position.xy);
    let h = hash01(pix.x ^ pcg(pix.y ^ pcg(params.frame ^ pcg(params.seed))));
    colour += params.green.rgb * (h * h * h * params.noise_intensity * (0.35 + 0.65 * inside));

    // Scanlines follow the curved face.
    let y_px = (1.0 - c.y) * 0.5 * res.y;
    let scan = 1.0 - params.scanline_intensity * (0.5 + 0.5 * cos(TAU * y_px / params.scanline_period_px));

    // Vignette: darker towards the corners (r2 = 1 at a corner).
    let d = c * vec2<f32>(aspect, 1.0);
    let r2 = dot(d, d) / (aspect * aspect + 1.0);
    let vignette = clamp(1.0 - params.vignette_intensity * r2, 0.0, 1.0);

    // Flicker: one seeded value per frame for the whole screen.
    let flicker = 1.0 - params.flicker_intensity * hash01(params.frame ^ pcg(params.seed ^ 0x9e3779b9u));

    // Condensation fog (Q288): a frosted edge creeping in from the border
    // when the cabin is cold.
    var condensation_mask = 0.0;
    if params.condensation_strength > 0.0 && scope.ok {
        let from_edge = min(min(min(
            c.x + 1.0, 1.0 - c.x), c.y + 1.0), 1.0 - c.y);
        let reach = params.condensation_reach;
        let edge = 1.0 - smoothstep(0.0, reach, from_edge);
        let noise_cell = vec2<u32>(floor(in.position.xy / params.condensation_noise_scale));
        let nh = hash01(noise_cell.x ^ pcg(noise_cell.y ^ pcg(params.seed ^ 0xac1dd1e9u)));
        let noise = 0.75 + 0.25 * nh;
        condensation_mask = edge * noise * params.condensation_strength;
    }
    colour = mix(colour, params.face.rgb, condensation_mask * 0.85);

    // Reflections live on the curved glass in front of the phosphor, so
    // scanlines do not cut them. Keep the central field clear. Scaling by
    // curvature also removes them with the player's CRT-effects setting.
    let edge_glass = smoothstep(0.55, 1.0, max(abs(c.x), abs(c.y)));
    let overhead = exp(-28.0 * pow(c.y - 0.83 + 0.12 * c.x, 2.0));
    let side = exp(-90.0 * pow(c.x + 0.91 + 0.07 * c.y, 2.0))
        * (1.0 - smoothstep(0.25, 0.95, abs(c.y)));
    let glass_light = mix(params.face.rgb, vec3<f32>(0.16), 0.35);
    let reflection = glass_light * (params.curvature * 3.5 * (overhead + 0.25 * side) * edge_glass);
    return vec4<f32>((colour * (scan * vignette * flicker) + reflection) * face, 1.0);
}
