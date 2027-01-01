// The console folded round the pilot (Q336): one full-screen pass after the
// UI. The upper row leans over, the BTR and the fathometer turn in, and the
// sonar between them is copied pixel for pixel.
// `crates/pinger/src/console/wrap.rs` works out the geometry.
//
// When the pilot dies (Q351) the same pass draws the end of the cockpit: the
// screens going out, the cabin lamp and the red light, the water, the eyes
// closing. Air that is critical lights the red light before that.
// `crates/pinger/src/death_scene.rs` says what is on when. Nothing in
// it flickers (photosensitivity).
//
// Self-contained (no `#import`): Bevy's `FullscreenMaterial` supplies the
// vertex stage (`uv` at location 0), the picture so far, a sampler this pass
// does not need, and the uniform.

// keep in sync with pinger::console::wrap::ConsoleWrap (576 bytes)
struct WrapParams {
    resolution: vec2<f32>,
    amount: f32,
    scale: f32,
    centre: vec4<f32>,
    recess: vec4<f32>,
    src: array<vec4<f32>, 3>,
    shade: array<vec4<f32>, 3>,
    inverse: array<vec4<f32>, 9>,
    screens: array<vec4<f32>, 11>,
    power: array<vec4<f32>, 3>,
    light: vec4<f32>,
    water: vec4<f32>,
    shake: vec4<f32>,
    breach: vec4<f32>,
};

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@group(0) @binding(2) var<uniform> params: WrapParams;

struct FragmentIn {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

fn texel(p: vec2<i32>) -> vec3<f32> {
    let top = vec2<i32>(textureDimensions(picture)) - vec2<i32>(1);
    return textureLoad(picture, clamp(p, vec2<i32>(0), top), 0).rgb;
}

// Catmull-Rom weights: lettering stays crisp where it is turned.
fn weights(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return vec4<f32>(
        -0.5 * t3 + t2 - 0.5 * t,
        1.5 * t3 - 2.5 * t2 + 1.0,
        -1.5 * t3 + 2.0 * t2 + 0.5 * t,
        0.5 * t3 - 0.5 * t2,
    );
}

fn sample_at(p: vec2<f32>) -> vec3<f32> {
    let q = p - 0.5;
    let base = floor(q);
    let f = q - base;
    let wx = weights(f.x);
    let wy = weights(f.y);
    let o = vec2<i32>(base) - vec2<i32>(1);
    var sum = vec3<f32>(0.0);
    for (var j = 0; j < 4; j = j + 1) {
        var row = vec3<f32>(0.0);
        for (var i = 0; i < 4; i = i + 1) {
            row += texel(o + vec2<i32>(i, j)) * wx[i];
        }
        sum += row * wy[j];
    }
    return max(sum, vec3<f32>(0.0));
}

const RED: vec3<f32> = vec3<f32>(1.0, 0.045, 0.02);

// A screen going out (`on` 1 to 0) in the glass `r`: the picture falls to a
// line, the line to a dot.
fn tube(at: vec2<f32>, r: vec4<f32>, on: f32) -> vec3<f32> {
    // Dark glass, with a little of the red light in it.
    var col = params.recess.rgb * 0.25 + RED * 0.005 * params.light.y;
    if on <= 0.0 {
        return col;
    }
    let c = 0.5 * (r.xy + r.zw);
    let h = 0.5 * (r.zw - r.xy);
    let tall = smoothstep(0.35, 1.0, on);
    let wide = smoothstep(0.0, 0.35, on);
    let squeeze = vec2<f32>(max(wide, 0.002), max(tall * tall, 0.003));
    let d = (at - c) / squeeze;
    if abs(d.x) < h.x && abs(d.y) < h.y {
        col += sample_at(c + d) * min(1.0 / sqrt(squeeze.y), 2.0);
    }
    let off = abs(at.y - c.y) / (1.5 * params.scale + 0.45 * h.y * squeeze.y);
    let along = 1.0 - smoothstep(0.8, 1.0, abs(at.x - c.x) / max(h.x * squeeze.x, params.scale));
    let line = exp(-off * off) * along * (1.0 - tall) * (1.0 - tall);
    return col + vec3<f32>(0.35, 0.85, 0.9) * line * smoothstep(0.0, 0.2, on);
}

// `got`, seen at `at` on the flat console, in the light that is left.
fn lit(at: vec2<f32>, got: vec3<f32>) -> vec3<f32> {
    if params.light.w <= 0.0 {
        return got;
    }
    for (var k = 0; k < 11; k = k + 1) {
        let r = params.screens[k];
        if at.x >= r.x && at.x < r.z && at.y >= r.y && at.y < r.w {
            let on = params.power[k / 4][k % 4];
            if on >= 1.0 {
                return got;
            }
            return tube(at, r, on);
        }
    }
    // The metal: the cabin lamp, and a red one over the pilot's head.
    let grey = dot(got, vec3<f32>(0.2126, 0.7152, 0.0722));
    let q = at / max(params.resolution, vec2<f32>(1.0));
    let fall = 1.0 - 0.7 * smoothstep(0.1, 1.1, distance(q, vec2<f32>(0.5, -0.1)));
    return got * params.light.x + RED * grey * params.light.y * 2.6 * fall;
}

// What is seen at `p`, in pixels of the target.
fn view(p: vec2<f32>) -> vec3<f32> {
    if params.amount <= 0.0 {
        return lit(p, texel(vec2<i32>(floor(p))));
    }
    // The part that faces the pilot: untouched.
    let c = params.centre;
    if p.x >= c.x && p.x < c.z && p.y >= c.y && p.y < c.w {
        return lit(p, texel(vec2<i32>(floor(p))));
    }

    // Behind the panels: the dark of the hull, a little light from above.
    let q = p / max(params.resolution, vec2<f32>(1.0));
    var col = params.recess.rgb * (0.55 - 0.35 * q.y);
    if params.light.w > 0.0 {
        col = col * params.light.x + RED * 0.02 * params.light.y * (1.0 - q.y);
    }

    for (var k = 0; k < 3; k = k + 1) {
        let h = vec3<f32>(p, 1.0);
        let z = dot(params.inverse[3 * k + 2].xyz, h);
        let at = vec2<f32>(
            dot(params.inverse[3 * k].xyz, h),
            dot(params.inverse[3 * k + 1].xyz, h),
        ) / z;
        let r = params.src[k];
        // Pixels inside the face, for a smooth edge.
        let inside = min(min(at.x - r.x, r.z - at.x), min(at.y - r.y, r.w - at.y));
        let cover = clamp(inside + 0.5, 0.0, 1.0);
        if cover > 0.0 {
            let uv = clamp((at - r.xy) / (r.zw - r.xy), vec2<f32>(0.0), vec2<f32>(1.0));
            let s = params.shade[k];
            let light = mix(s.x, s.y, uv.x) * mix(s.z, s.w, uv.y);
            col = mix(col, lit(at, sample_at(at)) * light, cover);
        }
    }
    return col;
}

fn hash2(p: vec2<i32>) -> vec2<f32> {
    var v = (vec2<u32>(p) * 1664525u) + 1013904223u;
    v.x += v.y * 1664525u;
    v.y += v.x * 1664525u;
    v = v ^ (v >> vec2<u32>(16u));
    v.x += v.y * 1664525u;
    v.y += v.x * 1664525u;
    v = v ^ (v >> vec2<u32>(16u));
    return vec2<f32>(v >> vec2<u32>(8u)) * (1.0 / 16777216.0);
}

// Bubbles going up, in cells of `cell` pixels at `speed` cells a second.
fn bubbles(p: vec2<f32>, t: f32, cell: f32, speed: f32) -> f32 {
    let q = p / cell + vec2<f32>(0.0, speed * t);
    let id = vec2<i32>(floor(q));
    let r = hash2(id);
    if r.x > 0.34 {
        return 0.0;
    }
    let sway = 0.12 * sin(3.0 * t + 40.0 * r.y);
    let at = fract(q) - vec2<f32>(0.3 + 0.4 * r.y + sway, 0.5);
    let size = 0.05 + 0.42 * r.x;
    let d = length(at) / size;
    // A rim, lit from above.
    return (smoothstep(0.65, 0.95, d) - smoothstep(0.95, 1.1, d)) * (0.55 - 0.45 * at.y / size);
}

// Smooth noise, 0-1.
fn noise(p: vec2<f32>) -> f32 {
    let b = vec2<i32>(floor(p));
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let top = mix(hash2(b).x, hash2(b + vec2<i32>(1, 0)).x, w.x);
    let low = mix(hash2(b + vec2<i32>(0, 1)).x, hash2(b + vec2<i32>(1, 1)).x, w.x);
    return mix(top, low, w.y);
}

fn fbm(p: vec2<f32>) -> f32 {
    return 0.5 * noise(p) + 0.25 * noise(2.03 * p + 17.3) + 0.15 * noise(4.1 * p + 51.7)
        + 0.1 * noise(8.3 * p + 93.1);
}

// Rounded heaps with dark creases between them, 0-1: froth.
fn heaps(p: vec2<f32>) -> f32 {
    // Each layer is turned against the last: no grid shows.
    let a = mat2x2<f32>(0.80, 0.60, -0.60, 0.80) * p;
    let b = mat2x2<f32>(0.28, 0.96, -0.96, 0.28) * p;
    let c = mat2x2<f32>(-0.45, 0.89, -0.89, -0.45) * p;
    let sum = 0.46 * abs(2.0 * noise(a) - 1.0) + 0.27 * abs(2.0 * noise(2.1 * b + 31.7) - 1.0)
        + 0.17 * abs(2.0 * noise(4.3 * c + 11.3) - 1.0) + 0.10 * abs(2.0 * noise(9.1 * a + 71.9) - 1.0);
    return clamp(1.5 * sum + 0.08, 0.0, 1.0);
}

// White water at `p` (in heights), driven upwards: how much air is in it, and
// how it catches the light, both 0-1.
fn churn(p: vec2<f32>, t: f32) -> vec2<f32> {
    let swirl = vec2<f32>(fbm(2.4 * p + vec2<f32>(0.0, 2.3 * t)), fbm(2.4 * p + vec2<f32>(40.0, -1.7 * t)));
    let sheets = fbm(vec2<f32>(4.5 * p.x + 0.8 * t, 3.6 * p.y + 2.9 * t) + 1.1 * (swirl - 0.5));
    // Two flights of froth through each other, so that it boils.
    let q = p + 0.10 * (swirl - 0.5);
    let near = heaps(vec2<f32>(7.0 * q.x + 1.3 * t, 7.0 * q.y + 6.5 * t));
    let back = heaps(vec2<f32>(11.0 * q.x - 2.1 * t, 11.0 * q.y + 4.2 * t) + 57.0);
    let up = p + vec2<f32>(0.0, 0.42 * t);
    let fizz = 0.5 * noise(mat2x2<f32>(88.0, 66.0, -66.0, 88.0) * up)
        + 0.5 * noise(mat2x2<f32>(60.0, -170.0, 170.0, 60.0) * up);
    let froth = 0.62 * max(near, back) + 0.38 * min(near, back);
    return vec2<f32>(0.55 * sheets + 0.35 * froth + 0.10 * fizz, 0.20 * sheets + 0.66 * froth + 0.14 * fizz);
}

// A jet out of a hole at `hole` along `dir`, `come` (0-1) of the way across:
// how much white there is at `p`. In heights.
fn jet(p: vec2<f32>, hole: vec2<f32>, dir: vec2<f32>, come: f32, t: f32) -> f32 {
    if come <= 0.0 {
        return 0.0;
    }
    let far = dot(p - hole, dir);
    if far < -0.02 {
        return 0.0;
    }
    // It falls as it flies, and spreads.
    let d = max(far, 0.0);
    let q = p - hole - vec2<f32>(0.0, 0.13 * d * d);
    let off = dot(q, vec2<f32>(-dir.y, dir.x));
    let wide = 0.014 + 0.15 * d;
    let x = off / wide;
    let streaks = fbm(vec2<f32>(3.5 * d - 15.0 * t, 5.0 * x + 30.0 * hole.x));
    let torn = fbm(vec2<f32>(16.0 * d - 34.0 * t, 11.0 * x));
    let body = exp(-1.3 * x * x) * (1.25 - 0.35 * min(d, 1.6));
    let front = 1.0 - smoothstep(2.2 * come - 0.35, 2.2 * come, d);
    return clamp(body * (0.15 + 1.05 * streaks + 0.65 * torn) - 0.10, 0.0, 0.97) * front;
}

// Drops flung across the view, in cells of `cell` heights.
fn drops(p: vec2<f32>, t: f32, cell: f32, speed: vec2<f32>) -> f32 {
    let q = (p - speed * t) / cell;
    let r = hash2(vec2<i32>(floor(q)));
    if r.x > 0.13 {
        return 0.0;
    }
    let along = normalize(speed);
    let d = fract(q) - vec2<f32>(0.5) + 0.3 * (r.y - 0.5);
    let a = dot(d, along);
    let b = dot(d, vec2<f32>(-along.y, along.x));
    return (1.0 - smoothstep(0.2, 1.0, length(vec2<f32>(2.2 * a, 20.0 * b)) * (0.8 + 6.0 * r.x))) * (0.3 + 0.7 * r.y);
}

@fragment
fn fragment(in: FragmentIn) -> @location(0) vec4<f32> {
    var p = in.position.xy;
    if params.light.w <= 0.0 {
        return vec4<f32>(view(p), 1.0);
    }
    let size = max(params.resolution, vec2<f32>(1.0));
    let t = params.water.y;
    p += params.shake.xy;

    // The water: its surface heaves, and the view swims under it.
    let u = p.x / size.y;
    let heave = 0.011 * sin(5.0 * u + 4.1 * t) + 0.006 * sin(13.0 * u - 6.3 * t)
        + 0.0025 * sin(37.0 * u + 9.0 * t);
    let foam = params.breach.w;
    let h = p / size.y;
    // A torrent throws its surface about.
    var surge = 0.0;
    if foam > 0.0 {
        surge = foam * (0.16 * (fbm(vec2<f32>(2.6 * u - 1.1 * t, 1.9 * t)) - 0.5)
            + 0.07 * (fbm(vec2<f32>(11.0 * u + 2.0 * t, 5.0 * t)) - 0.5));
    }
    let under = (p.y - params.water.x) / size.y + heave + surge;
    var at = p;
    if under > 0.0 {
        let deep = smoothstep(0.0, 0.06, under);
        let v = p.y / size.y;
        at += size.y * deep * vec2<f32>(
            0.005 * sin(19.0 * v + 3.1 * t) + 0.002 * sin(47.0 * v - 5.0 * t),
            0.004 * sin(15.0 * u + 2.3 * t),
        );
    }

    var col: vec3<f32>;
    let apart = params.water.z;
    if apart > 0.25 {
        let d = apart * vec2<f32>(1.0, 0.22 * sin(0.9 * t));
        col = 0.5 * (view(at + d) + view(at - d));
    } else {
        col = view(at);
    }

    if under > 0.0 {
        let b = bubbles(p, t, 0.05 * size.y, 7.0) + 0.7 * bubbles(p + 900.0, t, 0.026 * size.y, 9.0);
        col = col * mix(vec3<f32>(0.5, 0.9, 1.0), vec3<f32>(0.1, 0.42, 0.55), smoothstep(0.0, 0.7, under));
        col += vec3<f32>(0.001, 0.010, 0.014) + vec3<f32>(0.05, 0.11, 0.13) * b * (1.0 - smoothstep(0.1, 0.9, under));
    }
    // Light caught along the surface.
    let edge = under * size.y / (1.4 * params.scale);
    let broken = 0.55 + 0.45 * sin(23.0 * u + 3.0 * t) * sin(7.0 * u - 2.0 * t);
    let glint = broken * exp(-edge * edge) + 0.12 * exp(-50.0 * under) * step(0.0, under);
    col += (vec3<f32>(0.06, 0.15, 0.17) + RED * 0.16 * params.light.y) * glint * (1.0 - foam);

    // The sea bursting in: jets, spray and white water, all of it torn so
    // fine that no large part of the view goes light and dark by turns.
    if params.breach.x + params.breach.y + params.breach.z + foam > 0.0 {
        let wide = size.x / size.y;
        let white = vec3<f32>(0.62, 0.74, 0.77) * (0.55 + 0.45 * params.light.x) + RED * 0.10 * params.light.y;
        let shade = vec3<f32>(0.05, 0.17, 0.21);
        // Above the water.
        let dry = 1.0 - smoothstep(-0.02, 0.05, under);
        if dry > 0.0 {
            let a = jet(h, vec2<f32>(wide - 0.02, 0.34), normalize(vec2<f32>(-1.0, 0.10)), params.breach.x, t);
            let b = jet(h, vec2<f32>(0.02, 0.33), normalize(vec2<f32>(1.0, -0.08)), params.breach.y, t + 3.0);
            let c = jet(h, vec2<f32>(0.60 * wide, 0.0), normalize(vec2<f32>(-0.22, 1.0)), params.breach.z, t + 7.0);
            let jets = 1.0 - (1.0 - a) * (1.0 - b) * (1.0 - c);
            let force = (params.breach.x + params.breach.y + params.breach.z) / 3.0;
            let mist = force * clamp(1.5 * fbm(vec2<f32>(3.0 * h.x + 5.0 * t, 3.0 * h.y - 1.5 * t)) - 0.38, 0.0, 1.0);
            let flung = drops(h, t, 0.045, vec2<f32>(-2.3, 0.5)) * params.breach.x
                + drops(h + 7.0, t, 0.06, vec2<f32>(1.9, 0.7)) * params.breach.y
                + drops(h + 3.0, t, 0.03, vec2<f32>(-0.5, 2.1)) * params.breach.z;
            col = mix(col, white, dry * clamp(jets + 0.55 * mist + 0.6 * flung, 0.0, 0.96));
        }
        // Under it, and its crest thrown up over it.
        if foam > 0.0 && under > -0.12 {
            let c = churn(h, t);
            // Solid at the surface; further down, and as it clears, the
            // dark shows between the sheets.
            let crest = smoothstep(-0.08, 0.02, under + 0.26 * (c.x - 0.5));
            let thin = mix(0.70, 0.20, foam) + 0.10 * smoothstep(0.0, 0.9, under);
            let cover = crest * smoothstep(thin, thin + 0.2, c.x) * smoothstep(0.0, 0.35, foam);
            // The light comes from above, and does not reach far.
            let deep = mix(1.05, 0.34, smoothstep(0.0, 0.9, under));
            let lit_foam = mix(shade, white * 1.15, smoothstep(0.12, 0.80, c.y)) * deep;
            col = mix(col, lit_foam, 0.95 * cover);
        }
    }

    // The eyes close: a soft oval that shrinks to nothing.
    let shut = params.water.w;
    if shut > 0.0 {
        let q = (in.position.xy / size - vec2<f32>(0.5, 0.56)) * vec2<f32>(1.7, 1.9);
        let open = mix(2.3, 0.0, shut);
        col *= (1.0 - smoothstep(0.45 * open, open, length(q))) * (1.0 - 0.5 * shut);
    }
    return vec4<f32>(col * (1.0 - params.light.z), 1.0);
}
