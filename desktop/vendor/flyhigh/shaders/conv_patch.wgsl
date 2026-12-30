enable f16;
// conv_tiled.wgsl over a patch of outputs (16x4, 8x8) instead of a 64-pixel row strip: the input patch and its border
// are staged once per CC input channels (IH x IW values a channel) and every tap reads it from shared memory, where
// the row strip gathers each (ci, tap) column from the tensor. Same bindings, B layout, split-K and epilogue; each
// output sums the same K = ci * 9 + tap terms in the same order with the same fma. The result is bit-equal to tconv's
// on an RTX 5070 Ti (Vulkan, D3D12) and on a Radeon 890M under D3D12; on the 890M under Vulkan a few values are a
// rounding step off (6 of the 1.6 million the GPU test compares).
// The host derives the variants by rewriting the TX/TY/PW/PH and S lines below (gpu/pipeline.rs); at most 14 KiB of
// shared (WebGPU default 16).
struct P { cin: u32, h: u32, w: u32, hout: u32, wout: u32, stride: u32, pad: u32, k: u32, kp: u32, n: u32, np: u32, m: u32, cinp: u32, ksplit: u32, residual: u32, zskip: u32 };
@group(0) @binding(0) var<storage, read> inp: array<f16>;          // [cin][h][w]
@group(0) @binding(1) var<storage, read> Bw: array<vec4<f16>>;     // [kp][np] row-major, np % 4 == 0
@group(0) @binding(2) var<storage, read> bias: array<f16>;
@group(0) @binding(3) var<storage, read> slope: array<f16>;
@group(0) @binding(4) var<storage, read_write> outp: array<f16>;   // [n][hout][wout] = [n][m]
@group(0) @binding(5) var<uniform> p: P;
@group(0) @binding(6) var<storage, read_write> part: array<f32>;   // split-K partials [z][n][m] (p.ksplit > 1)
@group(0) @binding(7) var<storage, read> res: array<f16>;          // fused residual (p.residual == 1)

const TX: u32 = 16u; const TY: u32 = 16u; const PW: u32 = 16u; const PH: u32 = 4u;   // TX = PW / 4 * PH
const S: u32 = 1u;                                 // the stride (1 or 2)
const TN: u32 = TY * 4u;
const CC: u32 = 4u;                                // input channels staged at once
const IW: u32 = (PW - 1u) * S + 3u; const IH: u32 = (PH - 1u) * S + 3u;
const IW4: u32 = (IW + 3u) / 4u;                   // vec4 per patch row (the row padded to a multiple of 4)
const NT: u32 = TX * TY;
var<workgroup> Xs: array<vec4<f32>, CC * IH * IW4>; // [ci][y][x/4] input patch with its border, zeros outside
var<workgroup> Bs: array<vec4<f32>, CC * 9u * TY>;  // [k][n/4]: 4 consecutive channels
var<private> acc: array<vec4<f32>, 4>;

// the 3 taps (ky, 0..2) of one input channel for this thread's 4 outputs; xq = the vec4 of the row under output c,
// bq = the B row of tap (ky, 0); `on` leaves taps out (the split's K range, tconv's skipped tiles)
fn taps3(xq: u32, bq: u32, ty: u32, on: vec3<bool>) {
    let q0 = Xs[xq]; let q1 = Xs[xq + 1u];
    var a0: vec4<f32>; var a1: vec4<f32>; var a2: vec4<f32>;
    if (S == 1u) {
        a0 = q0; a1 = vec4<f32>(q0.yzw, q1.x); a2 = vec4<f32>(q0.zw, q1.xy);
    } else {
        let q2 = Xs[xq + 2u];
        a0 = vec4<f32>(q0.xz, q1.xz); a1 = vec4<f32>(q0.yw, q1.yw); a2 = vec4<f32>(q0.z, q1.xz, q2.x);
    }
    if (on.x) { step4(a0, Bs[bq + ty]); }
    if (on.y) { step4(a1, Bs[bq + TY + ty]); }
    if (on.z) { step4(a2, Bs[bq + 2u * TY + ty]); }
}
// the input at column xi of the row that starts at rb; 0 outside the row or past the patch (`ok`)
fn ld(rb: u32, xi: i32, ok: bool) -> f32 {
    if (!ok || xi < 0 || xi >= i32(p.w)) { return 0.0; }
    return f32(inp[rb + u32(xi)]);
}
fn step4(a: vec4<f32>, b: vec4<f32>) {
    acc[0] = fma(a, vec4<f32>(b.x), acc[0]);
    acc[1] = fma(a, vec4<f32>(b.y), acc[1]);
    acc[2] = fma(a, vec4<f32>(b.z), acc[2]);
    acc[3] = fma(a, vec4<f32>(b.w), acc[3]);
}

// f16 round of the activation, then the residual add (bit-equal to the unfused path)
fn fin(r: f32, idx: u32) -> f16 {
    let h = f16(r);
    if (p.residual == 1u) { return h + res[idx]; }
    return h;
}
// 4 outputs of channel co at row oy, columns ox.. (the row may end inside them)
fn store4(co: u32, oy: u32, ox: u32, acc: vec4<f32>) {
    if (co >= p.n || oy >= p.hout || ox >= p.wout) { return; }
    let bv = f32(bias[co]); let sl = f32(slope[co]);
    let v = acc + vec4<f32>(bv);
    let r = select(sl * v, v, v > vec4<f32>(0.0));
    let base = co * p.m + oy * p.wout + ox;
    outp[base] = fin(r.x, base);
    if (ox + 1u < p.wout) { outp[base + 1u] = fin(r.y, base + 1u); }
    if (ox + 2u < p.wout) { outp[base + 2u] = fin(r.z, base + 2u); }
    if (ox + 3u < p.wout) { outp[base + 3u] = fin(r.w, base + 3u); }
}
fn store_part(z: u32, co: u32, oy: u32, ox: u32, acc: vec4<f32>) {
    if (co >= p.n || oy >= p.hout || ox >= p.wout) { return; }
    let base = (z * p.n + co) * p.m + oy * p.wout + ox;
    part[base] = acc.x;
    if (ox + 1u < p.wout) { part[base + 1u] = acc.y; }
    if (ox + 2u < p.wout) { part[base + 2u] = acc.z; }
    if (ox + 3u < p.wout) { part[base + 3u] = acc.w; }
}

@compute @workgroup_size(TX * TY)
fn main(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let n0 = wid.x * TN;
    let tx = lid.x % TX; let ty = lid.x / TX;
    let pcols = (p.wout + PW - 1u) / PW;
    let py = wid.y / pcols; let pxi = wid.y - py * pcols;
    let oy0 = py * PH; let ox0 = pxi * PW;
    let iy0 = i32(oy0 * S) - i32(p.pad); let ix0 = i32(ox0 * S) - i32(p.pad);
    let r = tx / (PW / 4u); let c = (tx - r * (PW / 4u)) * 4u;   // this thread's 4 outputs: row r, columns c..c+3
    acc = array<vec4<f32>, 4>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    // the K range of this split, in tconv's 16-wide K tiles; k >= p.k only meets zero weights and inputs
    let kt_count = p.kp / 16u;
    let ksplit = max(p.ksplit, 1u);
    let per = (kt_count + ksplit - 1u) / ksplit;
    let kt0 = wid.z * per; let kt1 = min(kt0 + per, kt_count);
    let klo = kt0 * 16u; let khi = min(kt1 * 16u, p.k);
    // tconv's skipped K tiles (inputs known to be zero): fma(0, w, acc) = acc, so leaving out any of them is bit-exact
    let zlo = (p.zskip & 0xffffu) * 16u; let zhi = (p.zskip >> 16u) * 16u;
    let n_ok = n0 + ty * 4u < p.n;
    let ci_end = (khi + 8u) / 9u;
    let x0 = c * S / 4u;
    for (var ci0: u32 = klo / 9u; ci0 < ci_end; ci0 = ci0 + CC) {
        let ka = max(klo, ci0 * 9u); let kb = min(khi, (ci0 + CC) * 9u);
        if (ka >= zlo && kb <= zhi) { continue; }
        for (var e: u32 = lid.x; e < CC * IH * IW4; e = e + NT) {
            let cl = e / (IH * IW4); let q = e - cl * (IH * IW4);
            let yy = q / IW4; let xx = (q - yy * IW4) * 4u;
            let yi = iy0 + i32(yy); let ci = ci0 + cl;
            var v = vec4<f32>(0.0);
            if (ci < p.cin && yi >= 0 && yi < i32(p.h)) {
                let rb = (ci * p.h + u32(yi)) * p.w; let xi = ix0 + i32(xx);
                // component by component as tconv's gather4: FXC cannot write a vector element chosen by a loop
                v = vec4<f32>(ld(rb, xi, xx < IW), ld(rb, xi + 1, xx + 1u < IW),
                              ld(rb, xi + 2, xx + 2u < IW), ld(rb, xi + 3, xx + 3u < IW));
            }
            Xs[e] = v;
        }
        for (var e: u32 = lid.x; e < CC * 9u * TY; e = e + NT) {
            let kk = e / TY; let nq = e - kk * TY;
            let k = ci0 * 9u + kk;
            var b = vec4<f32>(0.0);
            if (k < p.kp) { b = vec4<f32>(Bw[(k * p.np + n0 + nq * 4u) >> 2u]); }
            Bs[e] = b;
        }
        workgroupBarrier();
        // all-padding output channels still stage their share (barriers), they just skip the FMAs
        if (n_ok) {
            let full = ka == ci0 * 9u && kb == (ci0 + CC) * 9u && (kb <= zlo || ka >= zhi);
            for (var cl: u32 = 0u; cl < CC; cl = cl + 1u) {
                for (var ky: u32 = 0u; ky < 3u; ky = ky + 1u) {
                    let xq = (cl * IH + r * S + ky) * IW4 + x0;
                    let kr = (ci0 + cl) * 9u + ky * 3u;   // k of tap (ky, 0)
                    if (full) {
                        taps3(xq, (kr - ci0 * 9u) * TY, ty, vec3<bool>(true));
                    } else {
                        let k = vec3<u32>(kr, kr + 1u, kr + 2u);
                        let in_split = (k >= vec3<u32>(ka)) & (k < vec3<u32>(kb));
                        let on = in_split & ((k < vec3<u32>(zlo)) | (k >= vec3<u32>(zhi)));
                        if (any(on)) { taps3(xq, (kr - ci0 * 9u) * TY, ty, on); }
                    }
                }
            }
        }
        workgroupBarrier();
    }
    let acc0 = acc[0]; let acc1 = acc[1]; let acc2 = acc[2]; let acc3 = acc[3];
    let oy = oy0 + r; let ox = ox0 + c;
    let nb = n0 + ty * 4u;
    if (ksplit > 1u) {
        store_part(wid.z, nb, oy, ox, acc0); store_part(wid.z, nb + 1u, oy, ox, acc1);
        store_part(wid.z, nb + 2u, oy, ox, acc2); store_part(wid.z, nb + 3u, oy, ox, acc3);
    } else {
        store4(nb, oy, ox, acc0); store4(nb + 1u, oy, ox, acc1);
        store4(nb + 2u, oy, ox, acc2); store4(nb + 3u, oy, ox, acc3);
    }
}
