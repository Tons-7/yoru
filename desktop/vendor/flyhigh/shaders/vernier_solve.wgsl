// FH_Vernier, 2 of 3: the terms summed around each quarter-grid cell (5 x 5 quarter points, 8 x 8 half
// points) and solved: the shift in frame px, its weight, 1 when it counts. Over the cap f1 it is no sub-pixel error.
// The weight is the share of the window's difference the shift explains, from f2 to f3; f3 <= f2: no gate.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var s0: texture_2d<f32>;
@group(0) @binding(1) var s1: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var<uniform> p: P;

const GAIN: f32 = 4096.0;
// the tile's window: 12 x 12 quarter points from 2 before it, or 11 x 11 samples of 2 x 2 half points
var<workgroup> t0: array<vec4<f32>, 144>;
var<workgroup> t1: array<vec4<f32>, 144>;

@compute @workgroup_size(8, 8)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>,
        @builtin(local_invocation_index) lane: u32) {
    let hi = vec2<i32>(i32(p.w2) - 1, i32(p.h2) - 1);
    let o = vec2<i32>(wg.xy * 8u);
    let side = select(11u, 12u, p.a == 2u);
    for (var k = lane; k < side * side; k += 64u) {
        let q = o + vec2<i32>(i32(k % side), i32(k / side));
        if (p.a == 2u) {
            let r = clamp(q - 2, vec2<i32>(0), hi);
            t0[k] = textureLoad(s0, r, 0); t1[k] = textureLoad(s1, r, 0);
        } else {
            // the cell's own 2 x 2 points of the half level and three more on every side
            let uv = (vec2<f32>(q * 2) - 2.0) / vec2<f32>(f32(p.w1), f32(p.h1));
            t0[k] = textureSampleLevel(s0, samp, uv, 0.0); t1[k] = textureSampleLevel(s1, samp, uv, 0.0);
        }
    }
    workgroupBarrier();
    let c = o + vec2<i32>(lid.xy);
    if (any(c > hi)) { return; }
    var a0 = vec4<f32>(0.0); var a1 = vec4<f32>(0.0); var n = 0.0;
    let w = select(4u, 5u, p.a == 2u);
    for (var j = 0u; j < w; j++) { for (var i = 0u; i < w; i++) {
        let k = (lid.y + j) * side + lid.x + i;
        a0 += t0[k]; a1 += t1[k]; n += 1.0;
    } }
    a0 = a0 / (n * GAIN); a1 = a1 / (n * GAIN);
    let gxx = a0.x + p.f0; let gxy = a0.y; let gyy = a0.z + p.f0;
    let bx = a0.w; let by = a1.x; let rr = a1.y;
    let det = gxx * gyy - gxy * gxy;
    // in the level's pixels
    let d = -vec2<f32>(gyy * bx - gxy * by, gxx * by - gxy * bx) / det;
    let s = f32(1u << p.a) * p.z;
    let ok = select(0.0, 1.0, max(abs(d.x), abs(d.y)) * s <= p.f1);
    var wgt = ok;
    if (p.f3 > p.f2) {
        let rho = max(-(bx * d.x + by * d.y), 0.0) / (rr + 1e-6);
        wgt = ok * clamp((rho - p.f2) / (p.f3 - p.f2), 0.0, 1.0);
    }
    // none where it does not count: vernier_smooth weighs it by 0, and a near-singular window's shift lies past f16's
    // range, which some devices store as inf
    textureStore(dst, c, select(vec4<f32>(0.0), vec4<f32>(d * s, wgt, ok), ok > 0.5));
}
