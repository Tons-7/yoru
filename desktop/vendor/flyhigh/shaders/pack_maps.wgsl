enable f16;
// The quarter-cell maps of the fast render as the three layers of a texture: flow (4), visibility (3, the fourth
// class or 0), residual (3, 0; pack_maps_pick in pipeline.rs puts the coherent pick in place of the 0). The render
// reads each with one sample of the hardware's bilinear filter instead of four loads and the arithmetic per
// interpolated channel, which on GPUs with few shader cores cost more than its texture reads.
struct P { hq: u32, wq: u32, f0: u32, v0: u32, nv: u32, _a: u32, _b: u32, _c: u32 };   // nv: visibility classes, 3 or 4
@group(0) @binding(0) var<storage, read> flow_tq: array<f16>;
@group(0) @binding(1) var<storage, read> vis_tq: array<f16>;
@group(0) @binding(2) var<storage, read> R_t: array<f16>;
@group(0) @binding(3) var maps: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(4) var<uniform> p: P;

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let plane = p.hq * p.wq; let o = gid.x;
    if (o >= plane) { return; }
    let f = p.f0 * plane + o; let v = p.v0 * plane + o;
    let c = vec2<i32>(i32(o % p.wq), i32(o / p.wq));
    textureStore(maps, c, 0, vec4<f32>(f32(flow_tq[f]), f32(flow_tq[f + plane]), f32(flow_tq[f + 2u * plane]),
                                       f32(flow_tq[f + 3u * plane])));
    var v3 = 0.0;
    if (p.nv == 4u) { v3 = f32(vis_tq[v + 3u * plane]); }
    textureStore(maps, c, 1, vec4<f32>(f32(vis_tq[v]), f32(vis_tq[v + plane]), f32(vis_tq[v + 2u * plane]), v3));
    textureStore(maps, c, 2, vec4<f32>(f32(R_t[o]), f32(R_t[o + plane]), f32(R_t[o + 2u * plane]), 0.0));
}
