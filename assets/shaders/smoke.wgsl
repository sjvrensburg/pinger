// Minimal compute kernel that keeps the offline WGSL validation test honest
// until the real shaders land (P1-05). Safe to delete once fdtd_wave_step.wgsl exists.

@group(0) @binding(0) var<storage, read_write> data: array<f32>;

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= arrayLength(&data)) {
        return;
    }
    data[i] = data[i] * 0.5;
}
