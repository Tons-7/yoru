// FH_Vernier, 3 of 3: the shifts averaged over 5 x 5 cells (one cell's is half noise) and added to the
// correction so far (xy; zw the quarter level's part). None where fewer than a quarter of the window counts or on a
// cell that stands still (f0); on the last step (b = 1) none under motion below f1 where the half level took it back.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var solved: texture_2d<f32>;
@group(0) @binding(1) var corr: texture_2d<f32>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var terms: texture_2d<f32>;   // vernier_products.wgsl's second of level a
@group(0) @binding(4) var samp: sampler;
@group(0) @binding(5) var motion: texture_2d<f32>;   // crosswind_grow.wgsl
@group(0) @binding(6) var<uniform> p: P;

// the tile's cells from 2 before it to 2 after
var<workgroup> tile: array<vec4<f32>, 144>;

@compute @workgroup_size(8, 8)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>,
        @builtin(local_invocation_index) lane: u32) {
    let hi = vec2<i32>(i32(p.w2) - 1, i32(p.h2) - 1);
    let o = vec2<i32>(wg.xy * 8u) - 2;
    for (var k = lane; k < 144u; k += 64u) {
        tile[k] = textureLoad(solved, clamp(o + vec2<i32>(i32(k % 12u), i32(k / 12u)), vec2<i32>(0), hi), 0);
    }
    workgroupBarrier();
    let c = vec2<i32>(wg.xy * 8u + lid.xy);
    if (any(c > hi)) { return; }
    var sum = vec2<f32>(0.0); var n = 0.0;
    for (var j = 0u; j < 5u; j++) { for (var i = 0u; i < 5u; i++) {
        let v = tile[(lid.y + j) * 12u + lid.x + i];
        sum += v.xy * v.z; n += v.w;
    } }
    // the cell's own points: one of the quarter level, the 2 x 2 under it of the half level
    var own = textureLoad(terms, c, 0);
    if (p.a == 1u) {
        own = textureSampleLevel(terms, samp, vec2<f32>(c * 2 + 1) / vec2<f32>(textureDimensions(terms)), 0.0);
    }
    let was = textureLoad(corr, c, 0);
    var d = was.xy;
    // FH_Pin keeps a still overlay by the warped frames' disagreement on it, which the shift would take away
    if (n > 6.25 && own.z > p.f0 * own.y) { d += sum / n; }
    let q = select(was.zw, d - was.xy, p.a == 2u);
    if (p.b == 1u && dot(q, was.xy - q) < 0.0) {
        // where the network's motion is small its error is too: a coarse shift the first half-level step takes back
        // is the quarter level's aliasing; over larger motion the finer level only trims what the coarse one found
        let m = textureLoad(motion, c, 0);
        if (length(m.zw - m.xy) < p.f1) { d = vec2<f32>(0.0); }
    }
    textureStore(dst, c, vec4<f32>(d, q));
}
