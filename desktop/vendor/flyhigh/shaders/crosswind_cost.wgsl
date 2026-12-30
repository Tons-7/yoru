// What each motion leaves of the frames' difference at a quarter-grid cell: the network's (r), the vertical and the
// horizontal shift (g, b; 1 where none), none at all (a). Quarter-level luma: at the half level, half a texel of
// misplacement on bold text costs as much as a wrong motion.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var maps: texture_2d_array<f32>;   // pack_maps.wgsl
@group(0) @binding(1) var pa: texture_2d<f32>;   // plane_high.wgsl, quarter level: r the luma
@group(0) @binding(2) var pb: texture_2d<f32>;
@group(0) @binding(3) var ha: texture_2d<f32>;   // plane_high.wgsl, half level: g the high-passed luma
@group(0) @binding(4) var hb: texture_2d<f32>;
@group(0) @binding(5) var samp: sampler;
@group(0) @binding(6) var<storage, read> cands: array<vec4<f32>, 2>;
@group(0) @binding(7) var dst: texture_storage_2d<rgba16float, write>;
// per hypothesis (r, g): what it leaves of the high-passed half-level luma over 5 x 5 points 1.5 texels apart against
// what is there, about 1.4 for unrelated texture, 0 below f0 of it; at the quarter level a shift 2 z px off still fits
@group(0) @binding(8) var fine: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var<uniform> p: P;

// as render_tex.wgsl reads them
const EDGE_Q: f32 = 4.0;
// the network's motion to A and to B at frame position x, frame pixels
fn flow_at(x: vec2<f32>) -> vec4<f32> {
    let grid = vec2<f32>(f32(p.wq), f32(p.hq));
    let q = clamp((x + 0.5) * grid / vec2<f32>(f32(p.wp), f32(p.hp)) - 0.5, vec2<f32>(EDGE_Q), grid - 1.0 - EDGE_Q);
    return textureSampleLevel(maps, samp, (q + 0.5) / grid, 0, 0.0) * vec4<f32>(p.fsx, p.fsy, p.fsx, p.fsy);
}
fn luma(t: texture_2d<f32>, x: vec2<f32>) -> f32 {
    return textureSampleLevel(t, samp, (x + 0.5) * 0.25 / p.z / vec2<f32>(f32(p.w2), f32(p.h2)), 0.0).r;
}
fn high(t: texture_2d<f32>, x: vec2<f32>) -> f32 {
    return textureSampleLevel(t, samp, (x + 0.5) * 0.5 / p.z / vec2<f32>(f32(p.w1), f32(p.h1)), 0.0).g;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= p.w2 || id.y >= p.h2 || (cands[0].z < 0.5 && cands[1].z < 0.5)) { return; }
    // the cell's centre, frame px
    let x = (vec2<f32>(id.xy) + 0.5) * 4.0 * p.z - 0.5;
    let f = flow_at(x);
    var o = array<f32, 4>(abs(luma(pa, x + f.xy) - luma(pb, x + f.zw)), 1.0, 1.0, abs(luma(pa, x) - luma(pb, x)));
    var fits = array<f32, 2>(0.0, 0.0);
    for (var k = 0u; k < 2u; k++) {
        let c = cands[k];
        if (c.z < 0.5) { continue; }
        o[k + 1u] = abs(luma(pa, x - p.t * c.xy) - luma(pb, x + (1.0 - p.t) * c.xy));
        var left = 0.0; var there = 0.0;
        for (var j = -2; j <= 2; j++) { for (var i = -2; i <= 2; i++) {
            let q = x + vec2<f32>(f32(i), f32(j)) * 3.0 * p.z;
            let a = high(ha, q - p.t * c.xy); let b = high(hb, q + (1.0 - p.t) * c.xy);
            left += abs(a - b); there += 0.5 * (abs(a) + abs(b));
        } }
        if (there > 25.0 * p.f0) { fits[k] = left / there; }
    }
    textureStore(dst, vec2<i32>(id.xy), vec4<f32>(o[0], o[1], o[2], o[3]));
    textureStore(fine, vec2<i32>(id.xy), vec4<f32>(fits[0], fits[1], 0.0, 0.0));
}
