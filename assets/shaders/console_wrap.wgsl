// The console folded round the pilot (Q336): one full-screen pass after the
// UI. The upper row leans over, the BTR and the fathometer turn in, and the
// sonar between them is copied pixel for pixel.
// `crates/pinger/src/console/wrap.rs` works out the geometry.
//
// Self-contained (no `#import`): Bevy's `FullscreenMaterial` supplies the
// vertex stage (`uv` at location 0), the picture so far, a sampler this pass
// does not need, and the uniform.

// keep in sync with pinger::console::wrap::ConsoleWrap (288 bytes)
struct WrapParams {
    resolution: vec2<f32>,
    amount: f32,
    scale: f32,
    centre: vec4<f32>,
    recess: vec4<f32>,
    src: array<vec4<f32>, 3>,
    shade: array<vec4<f32>, 3>,
    inverse: array<vec4<f32>, 9>,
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

@fragment
fn fragment(in: FragmentIn) -> @location(0) vec4<f32> {
    let p = in.position.xy;

    // The part that faces the pilot: untouched.
    let c = params.centre;
    if p.x >= c.x && p.x < c.z && p.y >= c.y && p.y < c.w {
        return vec4<f32>(texel(vec2<i32>(floor(p))), 1.0);
    }

    // Behind the panels: the dark of the hull, a little light from above.
    let q = p / max(params.resolution, vec2<f32>(1.0));
    var col = params.recess.rgb * (0.55 - 0.35 * q.y);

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
            col = mix(col, sample_at(at) * light, cover);
        }
    }
    return vec4<f32>(col, 1.0);
}
