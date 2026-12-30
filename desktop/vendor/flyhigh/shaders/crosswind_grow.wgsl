// crosswind_pick.wgsl with what the regions imply (dst): x, y the shift, z 1 when taken, w the mix (1 both sources, 2
// A alone, 3 B alone). A cell whose place in one source lies outside its region takes the other alone; the strip
// beside a region where the frames differ in place (f0) and one place of the two lies in it joins the same way.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var pick: texture_2d<f32>;
@group(0) @binding(1) var cost: texture_2d<f32>;
@group(0) @binding(2) var<storage, read> cands: array<vec4<f32>, 2>;
@group(0) @binding(3) var maps: texture_2d_array<f32>;   // pack_maps.wgsl
@group(0) @binding(4) var samp: sampler;
@group(0) @binding(5) var dst: texture_storage_2d<rgba16float, write>;
// with a != 0, for FH_Vernier: the pair's motion at the middle, frame px (to A in xy, to B in zw), the
// hypothesis' shift where one was taken, the network's elsewhere
@group(0) @binding(6) var motion: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var<uniform> p: P;

// as render_tex.wgsl reads them
const EDGE_Q: f32 = 4.0;

// whether the cell at frame position x took hypothesis number k + 1
fn took(x: vec2<f32>, k: f32) -> bool {
    let q = clamp(vec2<i32>(floor((x + 0.5) * 0.25 / p.z)), vec2<i32>(0), vec2<i32>(i32(p.w2) - 1, i32(p.h2) - 1));
    let v = textureLoad(pick, q, 0);
    return v.z > 0.5 && v.w == k;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= p.w2 || id.y >= p.h2) { return; }
    let c = vec2<i32>(id.xy);
    let x = (vec2<f32>(id.xy) + 0.5) * 4.0 * p.z - 0.5;
    var o = vec4<f32>(0.0);
    // crosswind_pick.wgsl writes nothing then
    if (cands[0].z > 0.5 || cands[1].z > 0.5) {
        let me = textureLoad(pick, c, 0);
        if (me.z > 0.5) {
            let a = took(x - p.t * me.xy, me.w); let b = took(x + (1.0 - p.t) * me.xy, me.w);
            var mode = 1.0;
            if (a && !b) { mode = 2.0; }
            if (b && !a) { mode = 3.0; }
            o = vec4<f32>(me.xy, 1.0, mode);
        } else if (textureLoad(cost, c, 0).w > p.f0) {
            for (var k = 0u; k < 2u; k++) {
                let cd = cands[k];
                if (cd.z > 0.5 && dot(cd.xy, cd.xy) > p.f1 * p.f1 && o.z < 0.5) {
                    let a = took(x - p.t * cd.xy, f32(k) + 1.0); let b = took(x + (1.0 - p.t) * cd.xy, f32(k) + 1.0);
                    if (a != b) { o = vec4<f32>(cd.xy, 1.0, select(3.0, 2.0, a)); }
                }
            }
        }
    }
    textureStore(dst, c, o);
    if (p.a == 0u) { return; }
    if (o.z > 0.5) {
        textureStore(motion, c, vec4<f32>(-p.t * o.xy, (1.0 - p.t) * o.xy));
        return;
    }
    let grid = vec2<f32>(f32(p.wq), f32(p.hq));
    let q = clamp((x + 0.5) * grid / vec2<f32>(f32(p.wp), f32(p.hp)) - 0.5, vec2<f32>(EDGE_Q), grid - 1.0 - EDGE_Q);
    let m = textureSampleLevel(maps, samp, (q + 0.5) / grid, 0, 0.0) * vec4<f32>(p.fsx, p.fsy, p.fsx, p.fsy);
    textureStore(motion, c, m);
}
