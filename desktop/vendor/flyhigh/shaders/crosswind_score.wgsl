// How many of frame A's textured points find their own value in B at a shift: 2 a + 1 vertical shifts, then as
// many horizontal (half-level texels), S of one axis a workgroup on a chunk of points. Points that find it in place
// say nothing: rows that repeat match a row away. A sum of differences fails here: a card's edge outweighs its text.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var pa: texture_2d<f32>;   // plane_high.wgsl, half level: g the high-passed luma
@group(0) @binding(1) var pb: texture_2d<f32>;
// per shift and chunk the points that follow it, then per chunk the textured points that changed in place
@group(0) @binding(2) var<storage, read_write> counts: array<u32>;
@group(0) @binding(3) var<uniform> p: P;

// points a shift: a 128 x 64 grid; chunks and S as motion_fix.rs dispatches them
const N = 8192u;
const CHUNKS = 8u;
const S = 8u;
var<workgroup> sums: array<array<u32, 256>, S + 1u>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let n = 2u * p.a + 1u;
    let groups = (n + S - 1u) / S;
    let vertical = wg.x < groups;
    let first = (wg.x % groups) * S;
    let size = vec2<i32>(i32(p.w1), i32(p.h1));
    var h = array<u32, S>(); var t = 0u;
    for (var i = wg.y * (N / CHUNKS) + lane; i < (wg.y + 1u) * (N / CHUNKS); i += 256u) {
        // jittered, so a periodic picture cannot fall between the grid's rows every time
        let jit = vec2<f32>(f32((i * 13u) % 17u), f32((i * 11u) % 13u)) / vec2<f32>(17.0, 13.0);
        let q = vec2<i32>((vec2<f32>(f32(i % 128u), f32(i / 128u)) + jit) / vec2<f32>(128.0, 64.0) * vec2<f32>(size));
        let a = textureLoad(pa, q, 0).g;
        let same = p.f1 + p.f2 * abs(a);
        if (abs(a) <= p.f0 || abs(a - textureLoad(pb, q, 0).g) < same) { continue; }
        t += 1u;
        for (var s = 0u; s < S; s++) {
            let k = i32(first + s) - i32(p.a);
            let r = q + select(vec2<i32>(k, 0), vec2<i32>(0, k), vertical);
            if (first + s < n && all(r >= vec2<i32>(0)) && all(r < size) && abs(a - textureLoad(pb, r, 0).g) < same) {
                h[s] += 1u;
            }
        }
    }
    for (var s = 0u; s < S; s++) { sums[s][lane] = h[s]; }
    sums[S][lane] = t;
    workgroupBarrier();
    for (var st = 128u; st > 0u; st >>= 1u) {
        if (lane < st) { for (var s = 0u; s <= S; s++) { sums[s][lane] += sums[s][lane + st]; } }
        workgroupBarrier();
    }
    let at = select(n, 0u, vertical) + first + lane;
    if (lane < S && first + lane < n) { counts[at * CHUNKS + wg.y] = sums[lane][0]; }
    if (lane == S && wg.x == 0u) { counts[2u * n * CHUNKS + wg.y] = sums[S][0]; }
}
