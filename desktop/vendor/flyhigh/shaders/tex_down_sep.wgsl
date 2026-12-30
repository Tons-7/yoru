enable f16;
// tex_down.wgsl's antialiased downscale as two passes of its separable weights inside one workgroup: each input row
// the tile needs is filtered across once into shared memory, then the tile's pixels filter those rows down. Far fewer
// texture reads and weights than the 2D window per pixel (5 + 5 against 25 at 1080p to 480 lines, 9 + 9 against 81 at
// 264). The same weights, summed in another order: not bit-identical to tex_down.wgsl.
struct P { w: u32, h: u32, iw: u32, ih: u32, ow: u32, oh: u32, _a: u32, _b: u32 };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> outp: array<f16>;
@group(0) @binding(2) var<uniform> p: P;

const TW: u32 = 16u; const TH: u32 = 8u;
const MAX_ROWS: u32 = 48u;   // the host takes tex_down.wgsl where a tile needs more input rows
// per input row of the tile and output column: the weighted sum across (rgb) and the sum of its weights (w)
var<workgroup> across: array<vec4<f32>, MAX_ROWS * TW>;

fn span(o: u32, scale: f32, fs: f32, n: u32) -> vec3<f32> {
    let c = (f32(o) + 0.5) * scale;
    return vec3<f32>(f32(max(0, i32(floor(c - fs + 0.5)))), f32(min(i32(n), i32(floor(c + fs + 0.5)))), c);
}

@compute @workgroup_size(16, 8, 1)
fn main(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>,
        @builtin(local_invocation_index) li: u32) {
    let sh = f32(p.ih) / f32(p.oh); let sw = f32(p.iw) / f32(p.ow);
    let fsh = max(sh, 1.0); let fsw = max(sw, 1.0);
    let ox0 = wid.x * TW; let oy0 = wid.y * TH;
    let y_lo = i32(span(oy0, sh, fsh, p.ih).x);
    let y_hi = i32(span(min(oy0 + TH - 1u, p.oh - 1u), sh, fsh, p.ih).y);
    let rows = u32(y_hi - y_lo);
    for (var e = li; e < rows * TW; e += TW * TH) {
        let r = e / TW; let c = e % TW;
        let ox = min(ox0 + c, p.ow - 1u);
        let sx = span(ox, sw, fsw, p.iw);
        let ty = min(y_lo + i32(r), i32(p.h) - 1);
        var acc = vec3<f32>(0.0); var norm = 0.0;
        for (var x = i32(sx.x); x < i32(sx.y); x++) {
            let wx = max(0.0, 1.0 - abs((f32(x) + 0.5 - sx.z) / fsw));
            acc += textureLoad(src, vec2<i32>(min(x, i32(p.w) - 1), ty), 0).rgb * wx; norm += wx;
        }
        across[e] = vec4<f32>(acc, norm);
    }
    workgroupBarrier();
    let ox = ox0 + lid.x; let oy = oy0 + lid.y;
    if (ox >= p.ow || oy >= p.oh) { return; }
    let sy = span(oy, sh, fsh, p.ih);
    var acc = vec3<f32>(0.0); var norm = 0.0;
    // within the tile's rows: where a bound is exactly whole, the compiler may round it here and for the tile above
    // one row apart, and the row past them was never filled
    for (var y = max(i32(sy.x), y_lo); y < min(i32(sy.y), y_hi); y++) {
        let wy = max(0.0, 1.0 - abs((f32(y) + 0.5 - sy.z) / fsh));
        let a = across[u32(y - y_lo) * TW + lid.x];
        acc += a.rgb * wy; norm += a.w * wy;
    }
    let v = acc / norm;
    let plane = p.oh * p.ow; let o = oy * p.ow + ox;
    outp[o] = f16(v.b); outp[plane + o] = f16(v.g); outp[2u * plane + o] = f16(v.r);
}
