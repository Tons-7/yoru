// The pair's hypotheses: the best vertical and the best horizontal shift (frame px x, y; 1 when it counts; its
// score). A shift counts with the share f0 of the points behind it and f1 above the mean of all; f2: how far the
// scores' peak lies from the best shift (in steps of a half-level texel, 2 z px) before the pixels between are taken.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
// crosswind_score.wgsl's counts, a shift's 8 chunks in two vectors
@group(0) @binding(0) var<storage, read> counts: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read_write> cands: array<vec4<f32>, 2>;
@group(0) @binding(2) var<uniform> p: P;

// fewer textured points than this that changed in place are no evidence of a shift
const MOVED = 256u;
// the scores, 2 (2 REACH + 1) of motion_fix.rs
var<workgroup> s: array<f32, 258>;

fn total(i: u32) -> u32 {
    let c = counts[2u * i] + counts[2u * i + 1u];
    return c.x + c.y + c.z + c.w;
}

@compute @workgroup_size(256)
fn main(@builtin(local_invocation_index) lane: u32) {
    let n = 2u * p.a + 1u;
    let t = max(total(2u * n), MOVED);
    // one thread's chain of loads from memory takes longer than the whole search
    for (var i = lane; i < 2u * n; i += 256u) { s[i] = f32(total(i)) / f32(t); }
    workgroupBarrier();
    if (lane >= 2u) { return; }
    let ax = lane;
    var mean = 0.0; var best = 0u; var top = -1.0;
    for (var i = 0u; i < n; i++) {
        let v = s[ax * n + i];
        mean += v;
        // a shift of a texel either way is standing still to this search
        if (abs(i32(i) - i32(p.a)) > 1 && v > top) { top = v; best = i; }
    }
    mean = mean / f32(n);
    var k = f32(i32(best) - i32(p.a)) * 2.0 * p.z;
    if (best > 0u && best + 1u < n) {
        let lo = s[ax * n + best - 1u]; let hi = s[ax * n + best + 1u];
        let bend = lo - 2.0 * top + hi;
        let peak = abs(0.5 * (lo - hi) / bend);
        // up to half a step, z pixels
        if (bend < 0.0 && peak > p.f2) { k += select(-1.0, 1.0, hi > lo) * clamp(round(peak * 2.0 * p.z), 1.0, p.z); }
    }
    let ok = select(0.0, 1.0, top >= p.f0 && top >= mean + p.f1);
    cands[ax] = select(vec4<f32>(k, 0.0, ok, top), vec4<f32>(0.0, k, ok, top), ax == 0u);
}
