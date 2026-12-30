// A capture's repeat test (stream/classify.rs, `HeldTest::exact`): whether any channel of any pixel in the region
// changed by more than the noise level between the two frames
struct Par {
    gw: u32, gh: u32, floor: u32, cut: u32, flash: u32, luma: u32, flip: u32, cells_w: u32,
    taps: u32, step: f32, cell_taps: u32, cell_step: f32, pick: f32, cell_pick: f32, noise: u32, _a: u32,
    region: vec4<u32>, pixels: vec4<u32>,
};
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> stats: array<atomic<u32>, 16>;
@group(0) @binding(3) var<uniform> pp: Par;

var<workgroup> most: atomic<u32>;
var<workgroup> skip: u32;

// a workgroup takes 64 x 64 pixels; the largest change is exact only up to the first one over the noise
@compute @workgroup_size(16, 16, 1)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    if (lane == 0u) {
        skip = u32(atomicLoad(&stats[12]) > pp.noise);
    }
    if (workgroupUniformLoad(&skip) != 0u) { return; }
    var m = 0u;
    for (var y = 0u; y < 4u; y++) {
        for (var x = 0u; x < 4u; x++) {
            let p = pp.pixels.xy + wg.xy * 64u + vec2<u32>(x, y) * 16u + lid.xy;
            if (all(p < pp.pixels.zw)) {
                let d = abs(textureLoad(tex_a, p, 0).rgb - textureLoad(tex_b, p, 0).rgb);
                // rgba8 frames differ by whole levels; an HDR frame's least change counts at noise 0
                m = max(m, u32(ceil(max(d.r, max(d.g, d.b)) * 255.0 - 0.001)));
            }
        }
    }
    atomicMax(&most, m);
    workgroupBarrier();
    if (lane == 0u) {
        atomicMax(&stats[12], atomicLoad(&most));
    }
}
