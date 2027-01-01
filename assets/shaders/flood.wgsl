// The sea breaking into the cabin (Q351): a film of simulated water over the
// live cockpit. `crates/pinger/src/console/flood.rs` plays it.
//
// Every frame of the film holds, from top to bottom:
//   768 x 432  the water's own light, sRGB
//   384 x 216  how far left or right each pixel looks through the water,
//              beside the same up and down (128: straight ahead)
//   768 x 432  how much of the cockpit's light comes through
// So the water bends the cockpit as it is now, not one that was filmed. As the
// film goes, all of it eases off: a cross-fade would show two cockpits.
//
// Self-contained (no `#import`).

// keep in sync with pinger::console::flood::FloodParams (16 bytes)
struct FloodParams {
    // How far the film is over the picture, 0-1.
    amount: f32,
    // The dark over everything, 0-1.
    black: f32,
    // 1: as filmed, -1: mirrored.
    side: f32,
    _pad: f32,
};

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;
@group(0) @binding(2) var film: texture_2d<f32>;
@group(0) @binding(3) var<uniform> params: FloodParams;

// keep in sync with pinger::console::flood::{FRAME, REACH}
const FRAME: vec2<f32> = vec2<f32>(768.0, 1080.0);
const REACH: f32 = 0.5;

// The film at `uv` of the part that starts at `corner` and is `size` pixels.
fn part(uv: vec2<f32>, corner: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let p = corner + clamp(uv * size, vec2<f32>(0.5), size - 0.5);
    return textureSampleLevel(film, smooth_sampler, p / FRAME, 0.0).rgb;
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let at = vec2<f32>(select(uv.x, 1.0 - uv.x, params.side < 0.0), uv.y);
    let light = pow(part(at, vec2<f32>(0.0, 0.0), vec2<f32>(768.0, 432.0)), vec3<f32>(2.2));
    let bend = vec2<f32>(
        part(at, vec2<f32>(0.0, 432.0), vec2<f32>(384.0, 216.0)).g,
        part(at, vec2<f32>(384.0, 432.0), vec2<f32>(384.0, 216.0)).g,
    ) * 255.0 / 127.0 - 128.0 / 127.0;
    let clear = part(at, vec2<f32>(0.0, 648.0), vec2<f32>(768.0, 432.0)).g;
    // The film is a JPEG: what is all but straight ahead is straight ahead.
    let d = sign(bend) * max(abs(bend) - 0.02, vec2<f32>(0.0)) * REACH * vec2<f32>(params.side, 1.0) * params.amount;
    let seen = textureSampleLevel(picture, smooth_sampler, clamp(uv + d, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
    // Water takes the red out of what shines through it.
    let through = pow(vec3<f32>(mix(1.0, clear, params.amount)), vec3<f32>(1.6, 0.95, 0.9));
    return vec4<f32>(seen * through + light * params.amount * (1.0 - params.black), 1.0);
}
