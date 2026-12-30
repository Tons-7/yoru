// The frame's luma at the half level, 1 / (2 z) of its size: the mean of every 2 z x 2 z block, from z x z bilinear
// samples at the centres of its 2 x 2 blocks.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var<uniform> p: P;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= p.w1 || id.y >= p.h1) { return; }
    let z = u32(p.z);
    var c = vec3<f32>(0.0);
    for (var j = 0u; j < z; j++) { for (var i = 0u; i < z; i++) {
        let uv = (vec2<f32>((id.xy * z + vec2<u32>(i, j)) * 2u) + 1.0) / vec2<f32>(f32(p.w), f32(p.h));
        c += textureSampleLevel(src, samp, uv, 0.0).rgb;
    } }
    c = c / f32(z * z);
    textureStore(dst, vec2<i32>(id.xy), vec4<f32>(dot(c, vec3<f32>(0.299, 0.587, 0.114)), 0.0, 0.0, 0.0));
}
