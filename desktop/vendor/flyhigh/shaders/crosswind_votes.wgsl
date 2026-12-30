// crosswind_cost.wgsl averaged over 5 x 5 cells (dst), and each cell's votes on the hypotheses (for where one beats
// the network's motion by f0, against where it loses by f0) averaged over 2 a + 1 cells along x (vfor, vagainst).
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> cands: array<vec4<f32>, 2>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var vfor: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var vagainst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var<uniform> p: P;

// a tile row of cells, and a at most: REGION of motion_fix.rs
const W = 64;
const R = 16;
// the votes of the tile's 4 rows from R before it to R after: bits 0, 1 for hypothesis 1, 2; bits 2, 3 against
var<workgroup> votes: array<u32, 4 * (W + 2 * R)>;

@compute @workgroup_size(64, 4)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    if (cands[0].z < 0.5 && cands[1].z < 0.5) { return; }
    let hi = vec2<i32>(i32(p.w2) - 1, i32(p.h2) - 1);
    let x0 = i32(wg.x) * W - R;
    let y = i32(wg.y * 4u + lid.y);
    let row = i32(lid.y) * (W + 2 * R);
    for (var k = i32(lid.x); k < W + 2 * R; k += W) {
        let u = vec2<i32>(x0 + k, y);
        let c = clamp(u, vec2<i32>(0), hi);
        var s = vec4<f32>(0.0);
        for (var j = -2; j <= 2; j++) { for (var i = -2; i <= 2; i++) {
            s += textureLoad(src, clamp(c + vec2<i32>(i, j), vec2<i32>(0), hi), 0);
        } }
        s = s / 25.0;
        if (k >= R && k < R + W && all(u == c)) { textureStore(dst, c, s); }
        let m = vec2<f32>(s.x);
        let f = select(vec2<u32>(0u), vec2<u32>(1u, 2u), s.yz + p.f0 < m);
        let a = select(vec2<u32>(0u), vec2<u32>(4u, 8u), m + p.f0 < s.yz);
        votes[row + k] = f.x | f.y | a.x | a.y;
    }
    workgroupBarrier();
    let c = vec2<i32>(x0 + R + i32(lid.x), y);
    if (any(c > hi)) { return; }
    let r = i32(p.a);
    var n = vec4<u32>(0u);
    for (var i = -r; i <= r; i++) {
        let v = votes[row + R + i32(lid.x) + i];
        n += (vec4<u32>(v) >> vec4<u32>(0u, 1u, 2u, 3u)) & vec4<u32>(1u);
    }
    let d = f32(2 * r + 1);
    textureStore(vfor, c, vec4<f32>(f32(n.x), f32(n.y), 0.0, 0.0) / d);
    textureStore(vagainst, c, vec4<f32>(f32(n.z), f32(n.w), 0.0, 0.0) / d);
}
