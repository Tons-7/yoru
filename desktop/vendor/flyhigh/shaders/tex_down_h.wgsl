enable f16;
// Second pass of tex_down_v.wgsl's downscale: along x from its columns into the network input [3][oh][ow] f16 (BGR).
// The output is small and each pixel sums a long window: 8 threads share a pixel's taps.
struct P { w: u32, h: u32, iw: u32, ih: u32, ow: u32, oh: u32, _a: u32, _b: u32 };
@group(0) @binding(0) var<storage, read> tmp: array<f32>;
@group(0) @binding(1) var<storage, read_write> outp: array<f16>;
@group(0) @binding(2) var<uniform> p: P;
@group(0) @binding(3) var<storage, read> tab: array<u32>;

var<workgroup> part: array<vec3<f32>, 64>;

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let ox = wg.x * 8u + li / 8u; let oy = wg.y; let lane = li % 8u;
    let plane = p.oh * p.iw; let row = oy * p.iw;
    var acc = vec3<f32>(0.0);
    if (ox < p.ow) {
        let e = 3u * (p.oh + ox);
        let start = tab[e]; let count = tab[e + 1u]; let off = tab[e + 2u];
        for (var k = lane; k < count; k += 8u) {
            let i = row + start + k;
            acc += vec3<f32>(tmp[i], tmp[plane + i], tmp[2u * plane + i]) * bitcast<f32>(tab[off + k]);
        }
    }
    part[li] = acc;
    workgroupBarrier();
    for (var s = 4u; s > 0u; s = s >> 1u) {
        if (lane < s) { part[li] += part[li + s]; }
        workgroupBarrier();
    }
    if (lane != 0u || ox >= p.ow) { return; }
    let v = part[li];
    let oplane = p.oh * p.ow; let o = oy * p.ow + ox;
    outp[o] = f16(v.b); outp[oplane + o] = f16(v.g); outp[2u * oplane + o] = f16(v.r);
}
