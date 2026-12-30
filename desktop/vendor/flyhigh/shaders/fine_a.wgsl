enable f16;
// The image half of the fine block's input, one pass instead of four warps and two lumas: both frames' E8 images
// warped by the flow (as warp.wgsl) and their luma (as luma.wgsl) into [8][h][w]: A 0..3, B 3..6, luma A 6, luma B 7
struct Par { h: u32, w: u32, ia0: u32, ib0: u32, fa0: u32, fb0: u32, fs: f32, isa: f32, isb: f32, ls: f32, _b: u32, _c: u32 };
@group(0) @binding(0) var<storage, read> ia: array<f16>;
@group(0) @binding(1) var<storage, read> ib: array<f16>;
@group(0) @binding(2) var<storage, read> flow: array<f16>;
@group(0) @binding(3) var<storage, read_write> outp: array<f16>;
@group(0) @binding(4) var<uniform> pp: Par;

fn clampi(v: i32, lo: i32, hi: i32) -> i32 { return max(lo, min(v, hi)); }

struct Tap { i00: u32, i01: u32, i10: u32, i11: u32, ax: f32, ay: f32 };

fn tap(f0: u32, x: u32, y: u32) -> Tap {
    let fx = f32(flow[(f0 * pp.h + y) * pp.w + x]) * pp.fs;
    let fy = f32(flow[((f0 + 1u) * pp.h + y) * pp.w + x]) * pp.fs;
    let gx = f32(x) + fx; let gy = f32(y) + fy;
    let x0 = i32(floor(gx)); let y0 = i32(floor(gy));
    let ax = gx - f32(x0); let ay = gy - f32(y0);
    let x0c = clampi(x0, 0, i32(pp.w) - 1); let x1c = clampi(x0 + 1, 0, i32(pp.w) - 1);
    let y0c = clampi(y0, 0, i32(pp.h) - 1); let y1c = clampi(y0 + 1, 0, i32(pp.h) - 1);
    return Tap(u32(y0c) * pp.w + u32(x0c), u32(y0c) * pp.w + u32(x1c), u32(y1c) * pp.w + u32(x0c),
               u32(y1c) * pp.w + u32(x1c), ax, ay);
}

fn blend(v00: f32, v01: f32, v10: f32, v11: f32, t: Tap, s: f32) -> f16 {
    let top = v00 * (1.0 - t.ax) + v01 * t.ax; let bot = v10 * (1.0 - t.ax) + v11 * t.ax;
    return f16((top * (1.0 - t.ay) + bot * t.ay) * s);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x; let y = gid.y;
    if (x >= pp.w || y >= pp.h) { return; }
    let plane = pp.h * pp.w; let p = y * pp.w + x;
    let ta = tap(pp.fa0, x, y);
    let tb = tap(pp.fb0, x, y);
    var va: array<f32, 3>;
    var vb: array<f32, 3>;
    for (var c = 0u; c < 3u; c = c + 1u) {
        let ba = (c + pp.ia0) * plane;
        let a = blend(f32(ia[ba + ta.i00]), f32(ia[ba + ta.i01]), f32(ia[ba + ta.i10]), f32(ia[ba + ta.i11]), ta, pp.isa);
        let bb = (c + pp.ib0) * plane;
        let b = blend(f32(ib[bb + tb.i00]), f32(ib[bb + tb.i01]), f32(ib[bb + tb.i10]), f32(ib[bb + tb.i11]), tb, pp.isb);
        outp[c * plane + p] = a;
        outp[(3u + c) * plane + p] = b;
        // luma.wgsl reads the stored f16; a compiler may drop f32(f16(x)) as a round trip, quantizeToF16 it keeps
        va[c] = quantizeToF16(f32(a));
        vb[c] = quantizeToF16(f32(b));
    }
    // the expression of luma.wgsl, its scale included
    outp[6u * plane + p] = f16((0.299 * va[2] + 0.587 * va[1] + 0.114 * va[0]) * pp.ls);
    outp[7u * plane + p] = f16((0.299 * vb[2] + 0.587 * vb[1] + 0.114 * vb[0]) * pp.ls);
}
