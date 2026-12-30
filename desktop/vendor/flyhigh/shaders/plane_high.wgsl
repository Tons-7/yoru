// A luma plane (a x b): r the luma, g the luma less its mean over 8 x 8. The same box for both frames keeps a whole
// shift equal under it; a band taken from a coarser level stays with the frame's grid and pulls a fit to no motion.
// `with_next` also writes the luma at half the plane's size, the next level's.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var<uniform> p: P;
// `with_next`'s own: the steps bind the params last
@group(0) @binding(3) var next: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var<uniform> pn: P;

// the box's sample (2, 2): the mean of the 2 x 2 pixels from this one
fn plane(id: vec2<u32>, size: vec2<u32>) -> f32 {
    let fs = vec2<f32>(size);
    let c = vec2<f32>(id);
    var s = 0.0; var mid = 0.0;
    // the pixels 4 before to 3 after on each axis: four samples a row, each the mean of two pixels
    for (var j = 0; j < 4; j++) { for (var i = 0; i < 4; i++) {
        let q = c + vec2<f32>(f32(i), f32(j)) * 2.0 - 3.5;
        let v = textureSampleLevel(src, samp, (q + 0.5) / fs, 0.0).r;
        s += v;
        if (i == 2 && j == 2) { mid = v; }
    } }
    let l = textureLoad(src, vec2<i32>(id), 0).r;
    textureStore(dst, vec2<i32>(id), vec4<f32>(l, l - s / 16.0, 0.0, 0.0));
    return mid;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= p.a || id.y >= p.b) { return; }
    plane(id.xy, vec2<u32>(p.a, p.b));
}

@compute @workgroup_size(8, 8)
fn with_next(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= pn.a || id.y >= pn.b) { return; }
    let mid = plane(id.xy, vec2<u32>(pn.a, pn.b));
    if (all(id.xy % 2u == vec2<u32>(0u))) { textureStore(next, vec2<i32>(id.xy / 2u), vec4<f32>(mid, 0.0, 0.0, 0.0)); }
}
