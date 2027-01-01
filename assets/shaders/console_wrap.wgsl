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

// keep in sync with pinger::console::wrap::ConsoleWrap (560 bytes)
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

// The last small bubbles of the flood, out of focus like those of its film:
// one in some cells of `cell` pixels, `soft` cells wide, each column of them
// going up at its own pace, about `speed` cells a second.
fn specks(p: vec2<f32>, t: f32, cell: f32, speed: f32, soft: f32) -> f32 {
    let x = p.x / cell + 0.3 * sin(0.7 * t);
    let column = hash2(vec2<i32>(i32(floor(x)), 7919));
    let y = p.y / cell + speed * (0.5 + column.x) * t + 100.0 * column.y;
    let r = hash2(vec2<i32>(i32(floor(x)), i32(floor(y))));
    let at = fract(vec2<f32>(x, y)) - vec2<f32>(0.5) - (0.5 - soft) * (2.0 * fract(r * 16.0) - 1.0);
    return (1.0 - smoothstep(0.2 * soft, soft, length(at))) * r.x * r.x * step(0.45, r.y);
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

    // Under water, once the torrent has cleared (`flood.wgsl` is the torrent):
    // the view swims, and only its upper part has any light left.
    let wet = params.water.x;
    let u = p.x / size.y;
    let v = p.y / size.y;
    let at = p + wet * size.y * vec2<f32>(
        0.005 * sin(19.0 * v + 3.1 * t) + 0.002 * sin(47.0 * v - 5.0 * t),
        0.004 * sin(15.0 * u + 2.3 * t),
    );

    var col: vec3<f32>;
    let apart = params.water.z;
    if apart > 0.25 {
        let d = apart * vec2<f32>(1.0, 0.22 * sin(0.9 * t));
        col = 0.5 * (view(at + d) + view(at - d));
    } else {
        col = view(at);
    }

    if wet > 0.0 {
        let b = 0.9 * specks(p, t, 0.022 * size.y, 1.6, 0.13) + 0.8 * specks(p + 900.0, t, 0.05 * size.y, 1.1, 0.14)
            + 0.28 * specks(p + 2100.0, t, 0.13 * size.y, 0.8, 0.30);
        let sunk = col * mix(vec3<f32>(0.5, 0.9, 1.0), vec3<f32>(0.1, 0.42, 0.55), smoothstep(0.0, 0.7, v))
            + vec3<f32>(0.001, 0.010, 0.014) + vec3<f32>(0.10, 0.13, 0.14) * b * (1.0 - 0.7 * smoothstep(0.1, 0.9, v));
        col = mix(col, sunk, wet);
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
