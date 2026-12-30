// The mean of two quarter-grid textures (x, y) over 2 a + 1 cells along y.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var s0: texture_2d<f32>;
@group(0) @binding(1) var s1: texture_2d<f32>;
@group(0) @binding(2) var<storage, read> cands: array<vec4<f32>, 2>;
@group(0) @binding(3) var d0: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var d1: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var<uniform> p: P;

// a tile column of cells, and a at most: REGION of motion_fix.rs
const H = 32;
const R = 16;
// the tile's 8 columns from R before it to R after: s0 in xy, s1 in zw
var<workgroup> col: array<vec4<f32>, 8 * (H + 2 * R)>;

@compute @workgroup_size(8, 32)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>,
        @builtin(local_invocation_index) lane: u32) {
    if (cands[0].z < 0.5 && cands[1].z < 0.5) { return; }
    let hi = vec2<i32>(i32(p.w2) - 1, i32(p.h2) - 1);
    let y0 = i32(wg.y) * H - R;
    for (var k = i32(lane); k < 8 * (H + 2 * R); k += 256) {
        let q = clamp(vec2<i32>(i32(wg.x) * 8 + k % 8, y0 + k / 8), vec2<i32>(0), hi);
        col[k] = vec4<f32>(textureLoad(s0, q, 0).xy, textureLoad(s1, q, 0).xy);
    }
    workgroupBarrier();
    let c = vec2<i32>(i32(wg.x * 8u + lid.x), y0 + R + i32(lid.y));
    if (any(c > hi)) { return; }
    let r = i32(p.a);
    var a = vec4<f32>(0.0);
    for (var i = -r; i <= r; i++) { a += col[(R + i32(lid.y) + i) * 8 + i32(lid.x)]; }
    let n = f32(2 * r + 1);
    textureStore(d0, c, vec4<f32>(a.xy, 0.0, 0.0) / n);
    textureStore(d1, c, vec4<f32>(a.zw, 0.0, 0.0) / n);
}
