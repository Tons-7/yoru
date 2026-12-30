enable f16;
// Static protection: 1 where a pixel changed between the sources, per pixel and per 8 x 8 tile (keep_static_near.wgsl)
struct P { w: u32, h: u32, wp: u32, hp: u32, thr: f32, min_age: f32, use_mask: u32, planes: u32 };
@group(0) @binding(0) var<storage, read> a: array<f16>;
@group(0) @binding(1) var<storage, read> b: array<f16>;
@group(0) @binding(2) var<storage, read_write> outp: array<f16>;
@group(0) @binding(3) var<uniform> p: P;
@group(0) @binding(4) var<storage, read_write> pix: array<f16>;   // per pixel of the w x h plane

var<workgroup> changed: atomic<u32>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>,
        @builtin(local_invocation_index) li: u32) {
    if (li == 0u) { atomicStore(&changed, 0u); }
    workgroupBarrier();
    if (gid.x < p.w && gid.y < p.h) {
        let plane = p.hp * p.wp;
        let o = gid.y * p.wp + gid.x;
        var d = 0.0;
        for (var c = 0u; c < 3u; c++) { d = max(d, abs(f32(a[c * plane + o]) - f32(b[c * plane + o]))); }
        pix[gid.y * p.w + gid.x] = f16(select(0.0, 1.0, d >= p.thr));
        if (d >= p.thr) { atomicOr(&changed, 1u); }
    }
    workgroupBarrier();
    if (li == 0u) { outp[wid.y * ((p.w + 7u) / 8u) + wid.x] = f16(f32(atomicLoad(&changed))); }
}
