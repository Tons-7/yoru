enable f16;
// Fused render: Q-res flow/vis/R upsampled, A/B warped, visibility blend + residual; one thread per output pixel
// pp.decisive (NetOpts::render_flags): bit 0 the trusted frame where the warped frames disagree, bit 1 the still
// test (keep still pixels), bit 4 the fourth visibility class, bit 5 maps of the middle moved to phase t
// unchanged pairs before the still test (static variant) believes a pixel stayed
const STILL_RUN: f32 = 3.0;
// the still test leaves flat patches out (deviation of the sources' mean grey over 3 x 3, 0..1): a thin thing that
// crosses a flat background in one step shows none of itself at its middle place in either source
const STILL_TEX: f32 = 0.02;
struct Par { H: u32, W: u32, hq: u32, wq: u32, f0: u32, v0: u32, fsx: f32, fsy: f32, vs: f32, cubic: u32, min_age: u32, decisive: u32, t: f32, _a: u32, _b: u32, _c: u32 };   // flow_tq / vis_tq may be views; fsx/fsy: flow scale per axis
@group(0) @binding(0) var<storage, read> A: array<f16>;
@group(0) @binding(1) var<storage, read> B: array<f16>;
@group(0) @binding(2) var<storage, read> flow_tq: array<f16>;
@group(0) @binding(3) var<storage, read> vis_tq: array<f16>;
@group(0) @binding(4) var<storage, read> R_t: array<f16>;
@group(0) @binding(5) var<storage, read_write> outp: array<f16>;
@group(0) @binding(6) var<uniform> pp: Par;

// motion and visibility are read this many quarter cells in from the border, where the network's own are unreliable
const EDGE_Q: f32 = 4.0;
fn bil4(v00: f32, v01: f32, v10: f32, v11: f32, fx: f32, fy: f32) -> f32 {
    return (v00 * (1.0 - fx) + v01 * fx) * (1.0 - fy) + (v10 * (1.0 - fx) + v11 * fx) * fy;
}
// `s` scales the motion within the flow scale: at 1 the product is the flow scale itself, bit for bit
fn qflow(ch: u32, y0: u32, y1: u32, x0: u32, x1: u32, fx: f32, fy: f32, s: f32) -> f32 {
    let b = (ch + pp.f0) * pp.hq * pp.wq; let w = pp.wq;
    return bil4(f32(flow_tq[b + y0 * w + x0]), f32(flow_tq[b + y0 * w + x1]), f32(flow_tq[b + y1 * w + x0]), f32(flow_tq[b + y1 * w + x1]), fx, fy) * (select(pp.fsy, pp.fsx, (ch & 1u) == 0u) * s);
}
// motion at quarter-cell position (mx, my), in frame pixels: x, y to A, z, w to B
fn flow_at(mx: f32, my: f32) -> vec4<f32> {
    let y0 = i32(floor(my)); let x0 = i32(floor(mx)); let fy = my - f32(y0); let fx = mx - f32(x0);
    let ya = u32(max(0, min(y0, i32(pp.hq) - 1))); let yb = u32(max(0, min(y0 + 1, i32(pp.hq) - 1)));
    let xa = u32(max(0, min(x0, i32(pp.wq) - 1))); let xb = u32(max(0, min(x0 + 1, i32(pp.wq) - 1)));
    return vec4<f32>(qflow(0u, ya, yb, xa, xb, fx, fy, 1.0), qflow(1u, ya, yb, xa, xb, fx, fy, 1.0),
                     qflow(2u, ya, yb, xa, xb, fx, fy, 1.0), qflow(3u, ya, yb, xa, xb, fx, fy, 1.0));
}
fn qvis(ch: u32, y0: u32, y1: u32, x0: u32, x1: u32, fx: f32, fy: f32) -> f32 {
    let b = (ch + pp.v0) * pp.hq * pp.wq; let w = pp.wq;
    return bil4(f32(vis_tq[b + y0 * w + x0]), f32(vis_tq[b + y0 * w + x1]), f32(vis_tq[b + y1 * w + x0]), f32(vis_tq[b + y1 * w + x1]), fx, fy) * pp.vs;
}
fn qr(ch: u32, y0: u32, y1: u32, x0: u32, x1: u32, fx: f32, fy: f32) -> f32 {
    let b = ch * pp.hq * pp.wq; let w = pp.wq;
    return bil4(f32(R_t[b + y0 * w + x0]), f32(R_t[b + y0 * w + x1]), f32(R_t[b + y1 * w + x0]), f32(R_t[b + y1 * w + x1]), fx, fy);
}
fn wa_s(ch: u32, y0: u32, y1: u32, x0: u32, x1: u32, ax: f32, ay: f32) -> f32 {
    let b = ch * pp.H * pp.W; let w = pp.W;
    return bil4(f32(A[b + y0 * w + x0]), f32(A[b + y0 * w + x1]), f32(A[b + y1 * w + x0]), f32(A[b + y1 * w + x1]), ax, ay);
}
fn wb_s(ch: u32, y0: u32, y1: u32, x0: u32, x1: u32, ax: f32, ay: f32) -> f32 {
    let b = ch * pp.H * pp.W; let w = pp.W;
    return bil4(f32(B[b + y0 * w + x0]), f32(B[b + y0 * w + x1]), f32(B[b + y1 * w + x0]), f32(B[b + y1 * w + x1]), ax, ay);
}
// Keys cubic convolution, a = -0.75 (PyTorch bicubic): taps at distances 1+t, t, 1-t, 2-t
fn cub1(x: f32) -> f32 { let a = -0.75; return ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0; }   // |x| <= 1
fn cub2(x: f32) -> f32 { let a = -0.75; return ((a * x - 5.0 * a) * x + 8.0 * a) * x - 4.0 * a; }   // 1 < |x| < 2
fn cubw(t: f32) -> vec4<f32> { return vec4<f32>(cub2(t + 1.0), cub1(t), cub1(1.0 - t), cub2(2.0 - t)); }
// 1 on the frame (pixel centres 0 .. W - 1), down to 0 a pixel beyond it, where a sample repeats the edge
fn inside(gx: f32, gy: f32) -> f32 {
    return clamp(min(min(gx, f32(pp.W) - 1.0 - gx), min(gy, f32(pp.H) - 1.0 - gy)) + 1.0, 0.0, 1.0);
}
fn clampx(v: i32) -> u32 { return u32(max(0, min(v, i32(pp.W) - 1))); }
fn clampy(v: i32) -> u32 { return u32(max(0, min(v, i32(pp.H) - 1))); }
// one bicubic row: WGSL forbids storage-pointer params, so A and B each get a copy
fn rowa(base: u32, yy: u32, px: i32, cx: vec4<f32>) -> f32 {
    return f32(A[base + yy + clampx(px - 1)]) * cx.x + f32(A[base + yy + clampx(px)]) * cx.y
         + f32(A[base + yy + clampx(px + 1)]) * cx.z + f32(A[base + yy + clampx(px + 2)]) * cx.w;
}
fn rowb(base: u32, yy: u32, px: i32, cx: vec4<f32>) -> f32 {
    return f32(B[base + yy + clampx(px - 1)]) * cx.x + f32(B[base + yy + clampx(px)]) * cx.y
         + f32(B[base + yy + clampx(px + 1)]) * cx.z + f32(B[base + yy + clampx(px + 2)]) * cx.w;
}
fn wa_cub(ch: u32, gx: f32, gy: f32) -> f32 {
    let base = ch * pp.H * pp.W; let w = pp.W;
    let px = i32(floor(gx)); let py = i32(floor(gy));
    let cx = cubw(gx - f32(px)); let cy = cubw(gy - f32(py));   // unrolled: no dynamic vector index (portable to all WGSL backends)
    return rowa(base, clampy(py - 1) * w, px, cx) * cy.x + rowa(base, clampy(py) * w, px, cx) * cy.y
         + rowa(base, clampy(py + 1) * w, px, cx) * cy.z + rowa(base, clampy(py + 2) * w, px, cx) * cy.w;
}
fn wb_cub(ch: u32, gx: f32, gy: f32) -> f32 {
    let base = ch * pp.H * pp.W; let w = pp.W;
    let px = i32(floor(gx)); let py = i32(floor(gy));
    let cx = cubw(gx - f32(px)); let cy = cubw(gy - f32(py));
    return rowb(base, clampy(py - 1) * w, px, cx) * cy.x + rowb(base, clampy(py) * w, px, cx) * cy.y
         + rowb(base, clampy(py + 1) * w, px, cx) * cy.z + rowb(base, clampy(py + 2) * w, px, cx) * cy.w;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x; let y = gid.y;
    if (x >= pp.W || y >= pp.H) { return; }
    let sh = f32(pp.hq) / f32(pp.H); let sw = f32(pp.wq) / f32(pp.W);
    var iy = (f32(y) + 0.5) * sh - 0.5; var ix = (f32(x) + 0.5) * sw - 0.5;
    var my = clamp(iy, EDGE_Q, f32(pp.hq) - 1.0 - EDGE_Q); var mx = clamp(ix, EDGE_Q, f32(pp.wq) - 1.0 - EDGE_Q);
    // bit 5 as render_tex.wgsl's linear_t: what is at this pixel at phase t stood (t - 0.5) of its motion away from
    // it at the middle, and its maps are there (two fixed-point steps)
    let ta = select(1.0, 2.0 * pp.t, (pp.decisive & 32u) != 0u); let tb = 2.0 - ta;
    if (ta != 1.0) {
        for (var i = 0; i < 2; i++) {
            let f = flow_at(mx, my);
            iy = (f32(y) - (pp.t - 0.5) * (f.w - f.y) + 0.5) * sh - 0.5;
            ix = (f32(x) - (pp.t - 0.5) * (f.z - f.x) + 0.5) * sw - 0.5;
            my = clamp(iy, EDGE_Q, f32(pp.hq) - 1.0 - EDGE_Q); mx = clamp(ix, EDGE_Q, f32(pp.wq) - 1.0 - EDGE_Q);
        }
    }
    let qy0 = i32(floor(iy)); let qx0 = i32(floor(ix));
    let qfy = iy - f32(qy0); let qfx = ix - f32(qx0);
    let qy0c = u32(max(0, min(qy0, i32(pp.hq) - 1))); let qy1c = u32(max(0, min(qy0 + 1, i32(pp.hq) - 1)));
    let qx0c = u32(max(0, min(qx0, i32(pp.wq) - 1))); let qx1c = u32(max(0, min(qx0 + 1, i32(pp.wq) - 1)));

    let my0 = i32(floor(my)); let mx0 = i32(floor(mx)); let mfy = my - f32(my0); let mfx = mx - f32(mx0);
    let m_y0 = u32(max(0, min(my0, i32(pp.hq) - 1))); let m_y1 = u32(max(0, min(my0 + 1, i32(pp.hq) - 1)));
    let m_x0 = u32(max(0, min(mx0, i32(pp.wq) - 1))); let m_x1 = u32(max(0, min(mx0 + 1, i32(pp.wq) - 1)));
    let f0 = qflow(0u, m_y0, m_y1, m_x0, m_x1, mfx, mfy, ta);
    let f1 = qflow(1u, m_y0, m_y1, m_x0, m_x1, mfx, mfy, ta);
    let f2 = qflow(2u, m_y0, m_y1, m_x0, m_x1, mfx, mfy, tb);
    let f3 = qflow(3u, m_y0, m_y1, m_x0, m_x1, mfx, mfy, tb);
    let v0 = qvis(0u, m_y0, m_y1, m_x0, m_x1, mfx, mfy);
    let v1 = qvis(1u, m_y0, m_y1, m_x0, m_x1, mfx, mfy);
    let v2 = qvis(2u, m_y0, m_y1, m_x0, m_x1, mfx, mfy);
    let m = max(v0, max(v1, v2));
    let e0 = exp(v0 - m); let e1 = exp(v1 - m); let e2 = exp(v2 - m); let s = e0 + e1 + e2;
    var wa_w = (e0 + 0.5 * e2) / s; var wb_w = (e1 + 0.5 * e2) / s;
    if (ta != 1.0) {
        wa_w = wa_w * (2.0 - ta); wb_w = wb_w * (2.0 - tb);
        let wn = max(wa_w + wb_w, 1e-6); wa_w = wa_w / wn; wb_w = wb_w / wn;
    }
    // the fourth class, in place: its share of the four goes from the warped blend to the unwarped sources mixed by t
    var wp = 0.0;
    if ((pp.decisive & 16u) != 0u) {
        let v3 = qvis(3u, m_y0, m_y1, m_x0, m_x1, mfx, mfy);
        let m4 = max(m, v3);
        let e3 = exp(v3 - m4);
        wp = e3 / (s * exp(m - m4) + e3);
    }

    let gxa = f32(x) + f0; let gya = f32(y) + f1;
    let gxb = f32(x) + f2; let gyb = f32(y) + f3;
    // at a panning edge one source looks beyond the frame; the other one shows what is there
    let ka = inside(gxa, gya); let kb = inside(gxb, gyb);
    var rk_edge = 1.0;
    if (min(ka, kb) < 1.0 && wa_w * ka + wb_w * kb > 1e-4) {
        let n = wa_w * ka + wb_w * kb; wa_w = wa_w * ka / n; wb_w = wb_w * kb / n; rk_edge = min(ka, kb);
    }
    let axx0 = i32(floor(gxa)); let axy0 = i32(floor(gya));
    let aax = gxa - f32(axx0); let aay = gya - f32(axy0);
    let ax0 = u32(max(0, min(axx0, i32(pp.W) - 1))); let ax1 = u32(max(0, min(axx0 + 1, i32(pp.W) - 1)));
    let ay0 = u32(max(0, min(axy0, i32(pp.H) - 1))); let ay1 = u32(max(0, min(axy0 + 1, i32(pp.H) - 1)));
    let bxx0 = i32(floor(gxb)); let bxy0 = i32(floor(gyb));
    let bax = gxb - f32(bxx0); let bay = gyb - f32(bxy0);
    let bx0 = u32(max(0, min(bxx0, i32(pp.W) - 1))); let bx1 = u32(max(0, min(bxx0 + 1, i32(pp.W) - 1)));
    let by0 = u32(max(0, min(bxy0, i32(pp.H) - 1))); let by1 = u32(max(0, min(bxy0 + 1, i32(pp.H) - 1)));

    let cubic = pp.cubic != 0u;
    var ca = vec3<f32>(0.0); var cb = vec3<f32>(0.0); var cr = vec3<f32>(0.0);
    for (var c: u32 = 0u; c < 3u; c = c + 1u) {
        var wa: f32; var wb: f32;
        if (cubic) {
            wa = wa_cub(c, gxa, gya);
            wb = wb_cub(c, gxb, gyb);
        } else {
            wa = wa_s(c, ay0, ay1, ax0, ax1, aax, aay);
            wb = wb_s(c, by0, by1, bx0, bx1, bax, bay);
        }
        ca[c] = wa; cb[c] = wb; cr[c] = qr(c, qy0c, qy1c, qx0c, qx1c, qfx, qfy);
    }
    var bwa = wa_w; var bwb = wb_w; var rk = rk_edge;
    var stillw = 0.0;
    var own = vec3<f32>(0.0);
    if ((pp.decisive & 2u) != 0u) {
        var es = 0.0; var s1 = 0.0; var s2 = 0.0;
        // the weight is zero once es reaches 0.03 or the warped difference; es only grows, so the first row can decide
        var open = true;
        // still hook
        for (var dy = -1; dy <= 1 && open; dy++) {
            for (var dx = -1; dx <= 1; dx++) {
                let yy = u32(clamp(i32(y) + dy, 0, i32(pp.H) - 1)); let xx = u32(clamp(i32(x) + dx, 0, i32(pp.W) - 1));
                var g = 0.0;
                for (var c: u32 = 0u; c < 3u; c = c + 1u) {
                    let i = (c * pp.H + yy) * pp.W + xx;
                    es += abs(f32(A[i]) - f32(B[i]));
                    g += f32(A[i]) + f32(B[i]);
                }
                s1 += g / 6.0; s2 += g * g / 36.0;
            }
            if (dy == -1) { open = es / 27.0 < min(dot(abs(ca - cb), vec3<f32>(1.0 / 3.0)), 0.03); }
        }
        if (open) {
            es = es / 27.0;
            for (var c: u32 = 0u; c < 3u; c = c + 1u) {
                let i = (c * pp.H + y) * pp.W + x;
                own[c] = 0.5 * (f32(A[i]) + f32(B[i]));
            }
            let ef = dot(abs(ca - cb), vec3<f32>(1.0 / 3.0));
            let sd = sqrt(max(s2 / 9.0 - s1 * s1 / 81.0, 0.0));
            stillw = clamp((ef - es) / 0.04, 0.0, 1.0) * select(0.0, 1.0, es < 0.03)
                * clamp((sd - STILL_TEX) / STILL_TEX, 0.0, 1.0);
        }
    }
    if ((pp.decisive & 1u) != 0u) {
        let k = clamp((dot(abs(ca - cb), vec3<f32>(1.0 / 3.0)) - 0.04) / 0.08, 0.0, 1.0);
        let pa = select(0.0, 1.0, wa_w >= wb_w);
        bwa = mix(wa_w, pa, k); bwb = mix(wb_w, 1.0 - pa, k); rk = rk_edge * (1.0 - k);
    }
    // static hook
    var mv = ca * bwa + cb * bwb + cr * rk;
    if (wp > 0.0) {
        var ownt = vec3<f32>(0.0);
        for (var c: u32 = 0u; c < 3u; c = c + 1u) {
            let i = (c * pp.H + y) * pp.W + x;
            ownt[c] = mix(f32(A[i]), f32(B[i]), pp.t);
        }
        mv = mix(mv, ownt, wp);
    }
    let o = clamp(mix(mv, own, stillw), vec3<f32>(0.0), vec3<f32>(1.0));
    for (var c: u32 = 0u; c < 3u; c = c + 1u) {
        outp[(c * pp.H + y) * pp.W + x] = f16(o[c]);
    }
}
