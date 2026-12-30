enable f16;
// The fine block's input in one pass instead of two warps, a SAD volume, a concat and the convolution's shift: the
// concat [warped features A, B | warped images A, B | flow | hidden state | luma SAD volume] with each value as
// warp.wgsl, chcopy.wgsl and sad.wgsl make it. Entry `plain` writes it [c][h][w] (f16 pairs, as chcopy), `shifted`
// in the three x-shifted, y-padded copies the direct convolution reads (as xshift3.wgsl).
struct Par { h: u32, w: u32, cf: u32, ctot: u32, cinp: u32, fa0: u32, fb0: u32, f0a: u32,
             f0b: u32, fl0: u32, nfl: u32, h0: u32, nh: u32, radius: u32, span: u32, _a: u32,
             fs: f32, isa: f32, isb: f32, fls: f32, hs: f32, _b: f32, _c: f32, _d: f32 };
@group(0) @binding(0) var<storage, read> fa: array<f16>;
@group(0) @binding(1) var<storage, read> fb: array<f16>;
@group(0) @binding(2) var<storage, read> flow: array<f16>;
@group(0) @binding(3) var<storage, read> hid: array<f16>;
@group(0) @binding(4) var<storage, read> img: array<f16>;   // fine_a: warped images 0..6, lumas 6 and 7
@group(0) @binding(5) var<storage, read_write> outp: array<u32>;
@group(0) @binding(6) var<uniform> pp: Par;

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

fn blend(v00: f32, v01: f32, v10: f32, v11: f32, t: Tap, s: f32) -> f32 {
    let top = v00 * (1.0 - t.ax) + v01 * t.ax; let bot = v10 * (1.0 - t.ax) + v11 * t.ax;
    return f32(f16((top * (1.0 - t.ay) + bot * t.ay) * s));
}

// chcopy scales a view through a packed pair: the same rounding
fn scaled(v: f32, s: f32) -> f32 {
    if (s == 1.0) { return v; }
    return unpack2x16float(pack2x16float(vec2<f32>(v * s, 0.0))).x;
}

fn sad(c: u32, y: u32, x: u32) -> f32 {
    let plane = pp.h * pp.w;
    let dy = i32(c / pp.span) - i32(pp.radius);
    let dx = i32(c % pp.span) - i32(pp.radius);
    let hh = i32(pp.h); let ww = i32(pp.w);
    var acc: f32 = 0.0;
    for (var wy: i32 = -1; wy <= 1; wy = wy + 1) {
        for (var wx: i32 = -1; wx <= 1; wx = wx + 1) {
            let yy = i32(y) + wy; let xx = i32(x) + wx;
            if (yy >= 0 && yy < hh && xx >= 0 && xx < ww) {
                let lav = f32(img[6u * plane + u32(yy) * pp.w + u32(xx)]);
                let syy = max(0, min(yy + dy, hh - 1)); let sxx = max(0, min(xx + dx, ww - 1));
                acc = acc + abs(lav - f32(img[7u * plane + u32(syy) * pp.w + u32(sxx)]));
            }
        }
    }
    return f32(f16(acc / 9.0));
}

fn value(ci: u32, y: u32, x: u32) -> f32 {
    let plane = pp.h * pp.w; let p = y * pp.w + x;
    let e0 = pp.cf; let e1 = 2u * pp.cf; let e2 = e1 + 3u; let e3 = e2 + 3u; let e4 = e3 + pp.nfl; let e5 = e4 + pp.nh;
    if (ci < e0) {
        let t = tap(pp.f0a, x, y); let b = (ci + pp.fa0) * plane;
        return blend(f32(fa[b + t.i00]), f32(fa[b + t.i01]), f32(fa[b + t.i10]), f32(fa[b + t.i11]), t, pp.isa);
    }
    if (ci < e1) {
        let t = tap(pp.f0b, x, y); let b = (ci - e0 + pp.fb0) * plane;
        return blend(f32(fb[b + t.i00]), f32(fb[b + t.i01]), f32(fb[b + t.i10]), f32(fb[b + t.i11]), t, pp.isb);
    }
    if (ci < e2) { return f32(img[(ci - e1) * plane + p]); }
    if (ci < e3) { return f32(img[(3u + ci - e2) * plane + p]); }
    if (ci < e4) { return scaled(f32(flow[(pp.fl0 + ci - e3) * plane + p]), pp.fls); }
    if (ci < e5) { return scaled(f32(hid[(pp.h0 + ci - e4) * plane + p]), pp.hs); }
    return sad(ci - e5, y, x);
}

fn fetch(ci: u32, y: u32, xs: i32) -> f32 {
    if (xs < 0 || xs >= i32(pp.w)) { return 0.0; }
    return value(ci, y, u32(xs));
}

// dispatch: ceil(ctot * h * w / 2 / 256) workgroups in rows of at most 65535
@compute @workgroup_size(256)
fn plain(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let hw2 = pp.h * pp.w / 2u;
    let i = gid.x + gid.y * nwg.x * 256u;
    if (i >= pp.ctot * hw2) { return; }
    let c = i / hw2;
    let e = 2u * (i - c * hw2);
    let y0 = e / pp.w; let y1 = (e + 1u) / pp.w;
    outp[i] = pack2x16float(vec2<f32>(value(c, y0, e - y0 * pp.w), value(c, y1, e + 1u - y1 * pp.w)));
}

// every element is written, padding too: the arena buffer holds a dead tensor's data. A workgroup takes one padded row
// of one channel: each value once into `row` (zero on both sides), then the three shifted copies from there.
// dispatch: (1, h + 2, cinp); w <= ROW
const ROW: u32 = 1024u;
var<workgroup> row: array<f32, 1026>;

@compute @workgroup_size(64)
fn shifted(@builtin(local_invocation_id) lid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
    let yp = wid.y; let ci = wid.z; let t = lid.x;
    let pad = ci >= pp.ctot || yp == 0u || yp == pp.h + 1u;
    for (var x = t; x < pp.w + 2u; x = x + 64u) {
        var v = 0.0;
        if (!pad && x >= 1u && x <= pp.w) { v = value(ci, yp - 1u, x - 1u); }
        row[x] = v;
    }
    workgroupBarrier();
    let pairs = pp.w / 2u;
    for (var k = t; k < 3u * pairs; k = k + 64u) {
        let kx = k / pairs; let j = k - kx * pairs;
        let x = 2u * j;
        let dst = (((kx * pp.cinp + ci) * (pp.h + 2u) + yp) * pp.w + x) / 2u;
        outp[dst] = pack2x16float(vec2<f32>(row[x + kx], row[x + kx + 1u]));
    }
}
