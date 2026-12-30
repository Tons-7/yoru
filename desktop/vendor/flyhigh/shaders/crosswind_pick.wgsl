// The hypothesis a cell takes: its shift (frame px x, y), 1, its number + 1. One holds a region with the share f1 of
// its votes and f2 times the votes against below them. A cell keeps the network's motion where the hypothesis leaves
// more than f3 and the network's less, or leaves more than f4 of its fine texture: the shift is not exact there.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var cost: texture_2d<f32>;   // crosswind_votes.wgsl's averaged costs
@group(0) @binding(1) var vfor: texture_2d<f32>;   // the votes over the region (crosswind_votes, crosswind_box)
@group(0) @binding(2) var vagainst: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> cands: array<vec4<f32>, 2>;
@group(0) @binding(4) var fine: texture_2d<f32>;   // crosswind_cost.wgsl's fine
@group(0) @binding(5) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var<uniform> p: P;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= p.w2 || id.y >= p.h2 || (cands[0].z < 0.5 && cands[1].z < 0.5)) { return; }
    let c = vec2<i32>(id.xy);
    let s4 = textureLoad(cost, c, 0);
    let f2 = textureLoad(vfor, c, 0).xy; let a2 = textureLoad(vagainst, c, 0).xy; let t2 = textureLoad(fine, c, 0).xy;
    var s = array<f32, 2>(s4.y, s4.z); var fits = array<f32, 2>(t2.x, t2.y);
    var vf = array<f32, 2>(f2.x, f2.y); var va = array<f32, 2>(a2.x, a2.y);
    var best = 0.0; var pick = vec4<f32>(0.0);
    for (var k = 0u; k < 2u; k++) {
        let cd = cands[k];
        let score = vf[k] - p.f2 * va[k];
        let wrong = s4.x + p.f0 < s[k] && s[k] > p.f3;
        if (cd.z > 0.5 && vf[k] > p.f1 && score > best && !wrong && fits[k] <= p.f4) {
            best = score; pick = vec4<f32>(cd.xy, 1.0, f32(k) + 1.0);
        }
    }
    textureStore(dst, c, pick);
}
