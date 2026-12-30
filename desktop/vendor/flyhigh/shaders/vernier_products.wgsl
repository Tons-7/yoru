// FH_Vernier, 1 of 3: the shift that best cancels the two warped frames' difference around a point is a 2 x 2
// least-squares problem. Its terms per point of level a (1 half, 2 quarter), times GAIN so half floats hold them:
// gx gx, gx gy, gy gy, gx r | gy r, r r, r r in place. High-passed planes: a change of light is no motion.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var motion: texture_2d<f32>;   // crosswind_grow.wgsl
@group(0) @binding(1) var corr: texture_2d<f32>;   // the correction so far, frame pixels, quarter grid
@group(0) @binding(2) var pa: texture_2d<f32>;   // plane_high.wgsl of the level: g the high-passed luma
@group(0) @binding(3) var pb: texture_2d<f32>;
@group(0) @binding(4) var samp: sampler;
@group(0) @binding(5) var d0: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var d1: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var<uniform> p: P;

const GAIN: f32 = 4096.0;

fn plane(t: texture_2d<f32>, x: vec2<f32>, s: f32, size: vec2<f32>) -> f32 {
    return textureSampleLevel(t, samp, ((x + 0.5) / s) / size, 0.0).g;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = select(vec2<u32>(p.w1, p.h1), vec2<u32>(p.w2, p.h2), p.a == 2u);
    if (id.x >= size.x || id.y >= size.y) { return; }
    // frame px per texel of the level
    let s = f32(1u << p.a) * p.z;
    let fs = vec2<f32>(size);
    // the point's centre in frame pixels
    let x = (vec2<f32>(id.xy) + 0.5) * s - 0.5;
    let quarter = vec2<f32>(f32(p.w2), f32(p.h2));
    let uvq = ((x + 0.5) * 0.25 / p.z) / quarter;
    let m = textureSampleLevel(motion, samp, uvq, 0.0);
    let d = textureSampleLevel(corr, samp, uvq, 0.0).xy;
    let xa = x + m.xy - p.t * d; let xb = x + m.zw + (1.0 - p.t) * d;
    let a0 = plane(pa, xa, s, fs); let b0 = plane(pb, xb, s, fs);
    let ex = vec2<f32>(s, 0.0); let ey = vec2<f32>(0.0, s);
    let gx = 0.5 * (p.t * (plane(pa, xa + ex, s, fs) - plane(pa, xa - ex, s, fs))
        + (1.0 - p.t) * (plane(pb, xb + ex, s, fs) - plane(pb, xb - ex, s, fs)));
    let gy = 0.5 * (p.t * (plane(pa, xa + ey, s, fs) - plane(pa, xa - ey, s, fs))
        + (1.0 - p.t) * (plane(pb, xb + ey, s, fs) - plane(pb, xb - ey, s, fs)));
    let r = b0 - a0;
    let r0 = textureLoad(pb, vec2<i32>(id.xy), 0).g - textureLoad(pa, vec2<i32>(id.xy), 0).g;
    textureStore(d0, vec2<i32>(id.xy), vec4<f32>(gx * gx, gx * gy, gy * gy, gx * r) * GAIN);
    textureStore(d1, vec2<i32>(id.xy), vec4<f32>(gy * r, r * r, r0 * r0, 0.0) * GAIN);
}
