// pack_maps.wgsl's maps with FH_Crosswind and FH_Vernier folded in, for the render to read instead.
// A taken cell gets the hypothesis' motion, visibility of both sources or of the one that sees the place, no in-place
// class, and a pick that stands aside (0.5) or names that source.
struct P { w: u32, h: u32, w1: u32, h1: u32, w2: u32, h2: u32, wq: u32, hq: u32, wp: u32, hp: u32, a: u32, b: u32, fsx: f32, fsy: f32, t: f32, vs: f32, f0: f32, f1: f32, f2: f32, f3: f32, f4: f32, f5: f32, z: f32 };
@group(0) @binding(0) var maps: texture_2d_array<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var pick: texture_2d<f32>;   // crosswind_grow.wgsl
@group(0) @binding(3) var corr: texture_2d<f32>;   // vernier_smooth.wgsl, frame pixels
@group(0) @binding(4) var dst: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(5) var<uniform> p: P;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= p.wq || id.y >= p.hq) { return; }
    let c = vec2<i32>(id.xy);
    // the cell's centre in frame pixels, as render_tex.wgsl places the cells
    let x = (vec2<f32>(id.xy) + 0.5) * vec2<f32>(f32(p.wp), f32(p.hp)) / vec2<f32>(f32(p.wq), f32(p.hq)) - 0.5;
    let quarter = vec2<f32>(f32(p.w2), f32(p.h2));
    let cell = clamp(vec2<i32>(floor((x + 0.5) * 0.25 / p.z)), vec2<i32>(0), vec2<i32>(i32(p.w2) - 1, i32(p.h2) - 1));
    let me = textureLoad(pick, cell, 0);
    let d = textureSampleLevel(corr, samp, ((x + 0.5) * 0.25 / p.z) / quarter, 0.0).xy;
    let fs = vec4<f32>(p.fsx, p.fsy, p.fsx, p.fsy);
    var flow = textureLoad(maps, c, 0, 0);
    var vis = textureLoad(maps, c, 1, 0);
    var res = textureLoad(maps, c, 2, 0);
    if (me.z > 0.5) {
        flow = vec4<f32>(-p.t * me.xy, (1.0 - p.t) * me.xy) / fs;
        var v = vec3<f32>(0.0, 0.0, 6.0); var pk = 0.5;
        if (me.w == 2.0) { v = vec3<f32>(8.0, -8.0, -8.0); pk = 1.0; }
        if (me.w == 3.0) { v = vec3<f32>(-8.0, 8.0, -8.0); pk = 0.0; }
        vis = vec4<f32>(v, -30.0) / p.vs;
        res = vec4<f32>(0.0, 0.0, 0.0, pk);
    }
    flow += vec4<f32>(-p.t * d, (1.0 - p.t) * d) / fs;
    textureStore(dst, c, 0, flow);
    textureStore(dst, c, 1, vis);
    textureStore(dst, c, 2, res);
}
