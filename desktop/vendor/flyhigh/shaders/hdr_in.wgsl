// An HDR frame's analysis view, the 8-bit sRGB picture every pass in levels reads, and the frame in the render's
// encoding where that is not the frame's own (copy); hdr.wgsl appended
struct P { w: u32, h: u32, copy: u32, _a: u32 };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var ana: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var work: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var<uniform> p: P;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= p.w || gid.y >= p.h) { return; }
    let q = vec2<i32>(gid.xy);
    let l = dec(hp.enc, textureLoad(src, q, 0).rgb, hp.white);
    textureStore(ana, q, vec4<f32>(view(l), 1.0));
    if (p.copy != 0u) { textureStore(work, q, vec4<f32>(enc(hp.wdom, l, hp.wwhite), 1.0)); }
}
