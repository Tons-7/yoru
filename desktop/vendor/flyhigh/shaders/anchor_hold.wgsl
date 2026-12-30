enable f16;
// FH_Anchor per cell of about a pixel of a 1080-line frame: the pairs in which the contours around it stayed in place
// while the world around changed, counted through pairs that change only its value (a digit, an antialiased edge, a
// backing the world shows through). Out: the cells held in this pair, as bits.
struct P { w: u32, h: u32, wp: u32, hp: u32, fw: u32, fh: u32, cell: u32, pscale: u32, tw: u32, th: u32, mw: u32, mh: u32, ux: f32, uy: f32, k: f32, _a: u32 };
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<storage, read> motion: array<f16>;   // anchor_motion.wgsl
@group(0) @binding(4) var<storage, read> changed: array<f16>;   // keep_static_change_tex.wgsl, per 8 x 8 plane tile
@group(0) @binding(5) var<storage, read_write> count: array<f16>;   // [hp][wp], kept between pairs
@group(0) @binding(6) var<storage, read_write> bits: array<u32>;   // [hp][(wp + 31) / 32]
@group(0) @binding(7) var<uniform> p: P;
@group(0) @binding(8) var<storage, read> luma: array<u32>;   // keep_static_change_tex.wgsl, [hp][wp]

// contours: this root mean square of the 3 x 3 Sobel gradient (levels 0..255) over the 5 x 5 window, in both frames
const TEXTURE: f32 = 40.0;
// the gradients' correlation in place from which the contours stayed, under which they are gone, and from which a
// cell counted often enough is held
const STAYED: f32 = 0.8;
const GONE: f32 = 0.5;
const KEPT: f32 = 0.7;
// the root mean square change in place over the window, as a share of the gradient's: a fine still texture (a screen's
// grid filmed) stays while what moves over it changes the picture far more, and is no overlay to hold
const CHANGE: f32 = 1.0;
// lengths are in pixels of a 1080-line frame: k (the frame's lines / 1080) of its own
// the share of the plane changed within RADIUS from which the world moves there
const AROUND: f32 = 0.15;
const RADIUS: f32 = 16.5;
// the world's motion under which nothing is looked for where it went, and the part of it that must go across the
// window's contours (motion along a contour proves nothing)
const MOVING: f32 = 1.0;
const ACROSS: f32 = 1.0;
// the distance between the samples looked for where the world went
const APART: f32 = 3.0;
// the correlation from which what is here is also where the world took it, and the parts of the motion it is looked
// for at, the likeliest first: the motion around is a mean and comes out a little short (anchor_edges.wgsl)
const TAKEN: f32 = 0.7;
const WENT = array<f32, 4>(1.0, 1.1, 0.9, 1.2);
const NEED: f32 = 2.0;
const MOST: f32 = 6.0;
// a pair in which it is also where the world went speaks against it: a pattern the world moved by its own period, which
// the motion around, a mean, misses now and then
const AGAINST: f32 = 2.0;

const LUMA: vec3<f32> = vec3<f32>(76.245, 149.685, 29.07);
// the workgroup's 32 x 8 cells and three around them, and their gradients two around
const LX: u32 = 38u;
const LY: u32 = 14u;
const GX: u32 = 36u;
const GY: u32 = 12u;
// as keep_static_change_tex.wgsl packs them
var<workgroup> lum: array<u32, 532>;
// per gradient: A.B, A.A, B.B, the change in place squared; the x parts squared of both, x times y of both; then
// (the first 32 of a row) those summed along the row over the window
var<workgroup> prod: array<vec4<f32>, 432>;
var<workgroup> prod2: array<vec2<f32>, 432>;
// per row of tiles around the workgroup (up to BAND) and column of its cells: the row's changed shares within RADIUS
// across of the column, weighed by how much of each tile that takes in
const BAND: i32 = 24;
var<workgroup> band: array<f32, 768>;
var<workgroup> rows: array<atomic<u32>, 8>;
// 1: a cell of the workgroup has a count, 2: the world goes across far enough, 4: a tile around changed
var<workgroup> busy: atomic<u32>;
// whether a cell may stay, if enough changed around it
var<workgroup> ask: atomic<u32>;
var<workgroup> go: u32;

// the luma of the workgroup's cell j in A and in B
fn ab(j: u32) -> vec2<f32> {
    return vec2<f32>(f32(lum[j] & 0x7fffu), f32(lum[j] >> 16u)) / 128.0;
}
// whether the 3 x 3 samples `apart` frame pixels around a point of frame A are also where the world took them in B
fn went(at: vec2<f32>, d: vec2<f32>, apart: f32) -> bool {
    let size = vec2<f32>(f32(p.fw), f32(p.fh));
    var u: array<f32, 9>;
    var a = 0.0; var aa = 0.0;
    for (var k = 0; k < 9; k++) {
        let q = at + apart * vec2<f32>(f32(k % 3 - 1), f32(k / 3 - 1));
        u[k] = dot(textureSampleLevel(tex_a, samp, q / size, 0.0).rgb, LUMA);
        a += u[k]; aa += u[k] * u[k];
    }
    for (var s = 0; s < 4; s++) {
        let e = d * WENT[s];
        var b = 0.0; var bb = 0.0; var ab = 0.0;
        for (var k = 0; k < 9; k++) {
            let q = at + e + apart * vec2<f32>(f32(k % 3 - 1), f32(k / 3 - 1));
            let v = dot(textureSampleLevel(tex_b, samp, q / size, 0.0).rgb, LUMA);
            b += v; bb += v * v; ab += u[k] * v;
        }
        if ((9.0 * ab - a * b) / sqrt(max((9.0 * aa - a * a) * (9.0 * bb - b * b), 1.0)) > TAKEN) { return true; }
    }
    return false;
}
// the share of the plane changed in this pair within RADIUS of cell (x, y), from the tiles' shares; `band` holds the
// same sums along rows where the tiles around a workgroup are few enough
fn around(x: u32, y: u32) -> f32 {
    let r = RADIUS * p.k / f32(p.pscale);
    let lo = (vec2<f32>(f32(x), f32(y)) + 0.5) * f32(p.cell / p.pscale) - r;
    let hi = lo + 2.0 * r;
    let t0 = vec2<i32>(floor(lo / 8.0));
    let t1 = vec2<i32>(floor(hi / 8.0));
    let last = vec2<i32>(i32(p.tw) - 1, i32(p.th) - 1);
    var s = 0.0;
    for (var ty = t0.y; ty <= t1.y; ty++) {
        let wy = min(hi.y, f32(8 * ty + 8)) - max(lo.y, f32(8 * ty));
        let row = u32(clamp(ty, 0, last.y)) * p.tw;
        for (var tx = t0.x; tx <= t1.x; tx++) {
            let wx = min(hi.x, f32(8 * tx + 8)) - max(lo.x, f32(8 * tx));
            s += wx * wy * f32(changed[row + u32(clamp(tx, 0, last.x))]);
        }
    }
    return s / (4.0 * r * r);
}

@compute @workgroup_size(32, 8, 1)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>,
        @builtin(local_invocation_index) li: u32) {
    if (li < 8u) { atomicStore(&rows[li], 0u); }
    if (li == 0u) { atomicStore(&busy, 0u); atomicStore(&ask, 0u); }
    workgroupBarrier();
    // read before the workgroup knows it has work: the reads overlap those below
    let o = vec2<i32>(wg.xy * vec2<u32>(32u, 8u)) - vec2<i32>(3);
    let last = vec2<i32>(i32(p.w) - 1, i32(p.h) - 1);
    for (var i = li; i < LX * LY; i += 256u) {
        let q = clamp(o + vec2<i32>(i32(i % LX), i32(i / LX)), vec2<i32>(0), last);
        lum[i] = luma[u32(q.y) * p.wp + u32(q.x)];
    }
    let x = wg.x * 32u + l.x; let y = wg.y * 8u + l.y;
    let inside = x < p.w && y < p.h;
    let at = y * p.wp + x;
    var c = 0.0;
    var d = vec2<f32>(0.0);
    if (inside) {
        c = f32(count[at]);
        let cell = min(u32((f32(y) + 0.5) * p.uy), p.mh - 1u) * p.mw + min(u32((f32(x) + 0.5) * p.ux), p.mw - 1u);
        d = vec2<f32>(f32(motion[cell]), f32(motion[p.mw * p.mh + cell]));
    }
    if (c != 0.0) { atomicOr(&busy, 1u); }
    // across (below) is never more than the motion's length squared
    if (dot(d, d) >= ACROSS * ACROSS * p.k * p.k) { atomicOr(&busy, 2u); }
    // the tiles around() reads for any cell of the workgroup
    let r = RADIUS * p.k / f32(p.pscale);
    let m = f32(p.cell / p.pscale);
    let t0 = vec2<i32>(floor((vec2<f32>(wg.xy * vec2<u32>(32u, 8u)) * m - r) / 8.0));
    let t1 = vec2<i32>(floor((vec2<f32>(wg.xy * vec2<u32>(32u, 8u) + vec2<u32>(32u, 8u)) * m + r) / 8.0));
    let n = t1 - t0 + 1;
    for (var i = i32(li); i < n.x * n.y; i += 256) {
        let t = clamp(t0 + vec2<i32>(i % n.x, i / n.x), vec2<i32>(0), vec2<i32>(i32(p.tw) - 1, i32(p.th) - 1));
        if (f32(changed[u32(t.y) * p.tw + u32(t.x)]) > 0.0) { atomicOr(&busy, 4u); }
    }
    workgroupBarrier();
    // without a count and without a world going across a change around, no cell counts and none is held
    if (li == 0u) { let b = atomicLoad(&busy); go = select(0u, 1u, (b & 1u) != 0u || b == 6u); }
    let mw = (p.wp + 31u) / 32u;
    let row = wg.y * 8u + li;
    if (workgroupUniformLoad(&go) == 0u) {
        if (li < 8u && row < p.hp) { bits[row * mw + wg.x] = 0u; }
        return;
    }
    for (var i = li; i < GX * GY; i += 256u) {
        let j = (i / GX + 1u) * LX + i % GX + 1u;
        let gx = ab(j - LX + 1u) + 2.0 * ab(j + 1u) + ab(j + LX + 1u)
            - ab(j - LX - 1u) - 2.0 * ab(j - 1u) - ab(j + LX - 1u);
        let gy = ab(j + LX - 1u) + 2.0 * ab(j + LX) + ab(j + LX + 1u)
            - ab(j - LX - 1u) - 2.0 * ab(j - LX) - ab(j - LX + 1u);
        let e = ab(j).x - ab(j).y;
        prod[i] = vec4<f32>(gx.x * gx.y + gy.x * gy.y, gx.x * gx.x + gy.x * gy.x, gx.y * gx.y + gy.y * gy.y, e * e);
        prod2[i] = vec2<f32>(gx.x * gx.x + gx.y * gx.y, gx.x * gy.x + gx.y * gy.y);
    }
    workgroupBarrier();
    // the 3 x 3 window of the same, before the rows are summed in place
    var w3 = vec4<f32>(0.0);
    for (var j = 1u; j < 4u; j++) {
        let b = (l.y + j) * GX + l.x;
        w3 += prod[b + 1u] + prod[b + 2u] + prod[b + 3u];
    }
    var h: array<vec4<f32>, 2>;
    var h2: array<vec2<f32>, 2>;
    for (var k = 0u; k < 2u; k++) {
        let b = (li + 256u * k) / 32u * GX + li % 32u;
        if (b < GY * GX) {
            h[k] = prod[b] + prod[b + 1u] + prod[b + 2u] + prod[b + 3u] + prod[b + 4u];
            h2[k] = prod2[b] + prod2[b + 1u] + prod2[b + 2u] + prod2[b + 3u] + prod2[b + 4u];
        }
    }
    workgroupBarrier();
    for (var k = 0u; k < 2u; k++) {
        let b = (li + 256u * k) / 32u * GX + li % 32u;
        if (b < GY * GX) { prod[b] = h[k]; prod2[b] = h2[k]; }
    }
    workgroupBarrier();
    var same = 0.0; var textured = false; var calm = false; var pre = false; var small = false; var kept = false;
    if (inside) {
        let b = l.y * GX + l.x;
        let w = prod[b] + prod[b + GX] + prod[b + 2u * GX] + prod[b + 3u * GX] + prod[b + 4u * GX];
        let w2 = prod2[b] + prod2[b + GX] + prod2[b + 2u * GX] + prod2[b + 3u * GX] + prod2[b + 4u * GX];
        same = w.x / sqrt(max(w.y * w.z, 1.0));
        textured = min(w.y, w.z) >= 25.0 * TEXTURE * TEXTURE;
        calm = w.w <= CHANGE * CHANGE * min(w.y, w.z);
        let s = w.y + w.z;
        let across = (d.x * d.x * w2.x + 2.0 * d.x * d.y * w2.y + d.y * d.y * (s - w2.x)) / max(s, 1.0);
        let wide = textured && calm && same >= STAYED;
        // a structure of a few pixels (a crosshair, a dot) is outweighed by the world in the wide window
        let same3 = w3.x / sqrt(max(w3.y * w3.z, 1.0));
        let calm3 = w3.w <= CHANGE * CHANGE * min(w3.y, w3.z);
        small = !wide && min(w3.y, w3.z) >= 9.0 * TEXTURE * TEXTURE && calm3 && same3 >= STAYED;
        pre = (wide || small) && across >= ACROSS * ACROSS * p.k * p.k;
        kept = (same >= KEPT && calm) || (same3 >= KEPT && calm3);
        small = small || (!wide && !(same >= KEPT && calm) && kept);
    }
    if (pre) { atomicStore(&ask, 1u); }
    workgroupBarrier();
    if (li == 0u) { go = atomicLoad(&ask); }
    let ny = t1.y - t0.y + 1;
    let banded = workgroupUniformLoad(&go) != 0u && ny <= BAND;
    if (banded) {
        for (var e = i32(li); e < 32 * ny; e += 256) {
            let lo = (f32(wg.x * 32u + u32(e % 32)) + 0.5) * m - r;
            let hi = lo + 2.0 * r;
            let tr = u32(clamp(t0.y + e / 32, 0, i32(p.th) - 1)) * p.tw;
            var s = 0.0;
            for (var tx = i32(floor(lo / 8.0)); tx <= i32(floor(hi / 8.0)); tx++) {
                let wx = min(hi, f32(8 * tx + 8)) - max(lo, f32(8 * tx));
                s += wx * f32(changed[tr + u32(clamp(tx, 0, i32(p.tw) - 1))]);
            }
            band[e] = s;
        }
        workgroupBarrier();
    }
    if (inside) {
        var near = 0.0;
        if (pre && banded) {
            let lo = (f32(y) + 0.5) * m - r;
            let hi = lo + 2.0 * r;
            for (var ty = i32(floor(lo / 8.0)); ty <= i32(floor(hi / 8.0)); ty++) {
                near += (min(hi, f32(8 * ty + 8)) - max(lo, f32(8 * ty))) * band[(ty - t0.y) * 32 + i32(l.x)];
            }
            near /= 4.0 * r * r;
        } else if (pre) { near = around(x, y); }
        let moving = dot(d, d) >= MOVING * MOVING * p.k * p.k;
        let here = (vec2<f32>(f32(x), f32(y)) + 0.5) * f32(p.cell);
        if (textured && same < GONE && !small) { c = 0.0; }
        else {
            let stayed = pre && near >= AROUND;
            // a small structure is looked for by its own cells, not by the world around it
            let apart = select(APART * p.k, f32(p.cell), small);
            if (stayed || (c >= NEED && kept)) {
                if (moving && went(here, d, apart)) { c = max(min(c, 0.0) - AGAINST, -MOST); }
                else if (stayed) { c = min(c + 1.0, MOST); }
            }
        }
        count[at] = f16(c);
        if (c >= NEED && kept) { atomicOr(&rows[l.y], 1u << l.x); }
    }
    workgroupBarrier();
    if (li < 8u && row < p.hp) { bits[row * mw + wg.x] = atomicLoad(&rows[li]); }
}
