enable f16;
// Fast render (option fast_render): render.wgsl from the source textures straight to the output, static folded in
// sa / sb / sr: linear-t reuse of t = 0.5 maps (option linear_t), 1 / 1 / 1 = as computed; R_t is BGR
struct Par { w: u32, h: u32, wp: u32, hp: u32, hq: u32, wq: u32, f0: u32, v0: u32, fsx: f32, fsy: f32, vs: f32, min_age: f32, use_static: u32, sa: f32, sb: f32, sr: f32, cubic: u32, decisive: u32, tw: u32, mw: u32, ss: u32, sw: u32, sh: u32, swp: u32, t: f32, cx: f32, cy: f32, gx: f32, gy: f32, _a: u32, _b: u32, _c: u32 };
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
// pack_maps.wgsl: the quarter-cell maps, layer 0 flow (4), 1 visibility (3, the fourth class or 0), 2 residual (3,
// BGR, the coherent pick or 0)
@group(0) @binding(3) var maps: texture_2d_array<f32>;
@group(0) @binding(6) var<storage, read> age: array<f16>;
@group(0) @binding(7) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(8) var<uniform> pp: Par;
@group(0) @binding(9) var<storage, read> tiles: array<f16>;   // age_tiles.wgsl
@group(0) @binding(10) var<storage, read> smask: array<u32>;   // static_mask_bits.wgsl
@group(0) @binding(11) var<storage, read> pin: array<u32>;   // pin_stats.wgsl
@group(0) @binding(12) var<storage, read> photo: array<f32>;   // photo_stats.wgsl

// what the render compares and writes: SDR frames as they are; HDR frames get hdr_render.wgsl's (hdr.rs)
fn ana(c: vec3<f32>) -> vec3<f32> { return c; }
fn lim(c: vec3<f32>) -> vec3<f32> { return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)); }
fn add_res(c: vec3<f32>, r: vec3<f32>) -> vec3<f32> { return c + r; }
fn pix(c: vec3<f32>) -> vec4<f32> { return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0); }

// motion and visibility are read this many quarter cells in from the border, where the network's own are unreliable
const EDGE_Q: f32 = 4.0;
// FH_Pin: the margin the warped difference must clear on top of three times the sources' own (pin_stats.wgsl), in 0..1
const PIN_M: f32 = 0.01;
// the coherent pick off the middle: none of the nearer source within PICK_NEAR of the middle (in 1 - 2t), where the
// vote does better, all of it from a quarter of the interval out
const PICK_NEAR: f32 = 0.2;
// a map at quarter-cell position (x, y), bilinear and clamped at the border like the cells' own interpolation
fn mq(layer: i32, x: f32, y: f32) -> vec4<f32> {
    return textureSampleLevel(maps, samp, vec2<f32>((x + 0.5) / f32(pp.wq), (y + 0.5) / f32(pp.hq)), layer, 0.0);
}
// = grid_sample bilinear, align_corners=True, border padding, at pixel indices (x, y)
fn sample(t: texture_2d<f32>, gx: f32, gy: f32) -> vec3<f32> {
    if (pp.cubic != 0u) { return sample_cubic(t, gx, gy); }
    return textureSampleLevel(t, samp, vec2<f32>((gx + 0.5) / f32(pp.w), (gy + 0.5) / f32(pp.h)), 0.0).rgb;
}
// Keys cubic convolution, a = -0.75, border clamp (= grid_sample bicubic, align_corners=True, border padding), from 5
// bilinear samples instead of 16 texels: the two inner taps of each axis carry positive weights, so one bilinear
// sample between them gives both (3 x 3 samples), and the four corner samples, products of two negative lobes, weigh
// at most about 1 % each and are left out, the rest renormalized. Texture units, not arithmetic, limit the render on
// GPUs with few of them; the sampler's interpolation weights are coarser than f32 (8 fractional bits on NVIDIA).
fn cub1(x: f32) -> f32 { let a = -0.75; return ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0; }
fn cub2(x: f32) -> f32 { let a = -0.75; return ((a * x - 5.0 * a) * x + 8.0 * a) * x - 4.0 * a; }
fn cubw(t: f32) -> vec4<f32> { return vec4<f32>(cub2(t + 1.0), cub1(t), cub1(1.0 - t), cub2(2.0 - t)); }
fn bi(t: texture_2d<f32>, x: f32, y: f32) -> vec3<f32> {
    return textureSampleLevel(t, samp, vec2<f32>((x + 0.5) / f32(pp.w), (y + 0.5) / f32(pp.h)), 0.0).rgb;
}
fn sample_cubic(t: texture_2d<f32>, gx: f32, gy: f32) -> vec3<f32> {
    let px = floor(gx); let py = floor(gy);
    let cx = cubw(gx - px); let cy = cubw(gy - py);
    let x = vec3<f32>(px - 1.0, px + cx.z / (cx.y + cx.z), px + 2.0); let wx = vec3<f32>(cx.x, cx.y + cx.z, cx.w);
    let y = vec3<f32>(py - 1.0, py + cy.z / (cy.y + cy.z), py + 2.0); let wy = vec3<f32>(cy.x, cy.y + cy.z, cy.w);
    let mid = bi(t, x.x, y.y) * wx.x + bi(t, x.y, y.y) * wx.y + bi(t, x.z, y.y) * wx.z;
    let col = bi(t, x.y, y.x) * wy.x + bi(t, x.y, y.z) * wy.z;
    // the kept weights sum to wy.y (middle row) plus wx.y * (wy.x + wy.z) (middle column), as each axis sums to 1
    return (mid * wy.y + col * wx.y) / (wy.y + wx.y * (1.0 - wy.y));
}
// 1 on the frame (pixel centres 0 .. w - 1), down to 0 a pixel beyond it, where a sample repeats the edge
fn inside(gx: f32, gy: f32) -> f32 {
    return clamp(min(min(gx, f32(pp.w) - 1.0 - gx), min(gy, f32(pp.h) - 1.0 - gy)) + 1.0, 0.0, 1.0);
}
// the largest age within a pixel of (x, y), or more: every age read around a position inside the frame is covered
// the static plane is the frame's pixels or its 2 x 2 cells (ss = 1, the half-resolution protection): x, y in its cells
fn oldest(x: u32, y: u32) -> f32 { return f32(tiles[(y / 8u) * pp.tw + x / 8u]); }
fn on_static(gx: f32, gy: f32) -> bool {
    let cx = i32(round(gx)); let cy = i32(round(gy));
    let sx = cx >> pp.ss; let sy = cy >> pp.ss;
    // inside the frame the mask holds this test's answer; outside, the clamped neighbours are other cells' and it runs
    if (cx >= 0 && cx < i32(pp.w) && cy >= 0 && cy < i32(pp.h)) {
        return ((smask[u32(sy) * pp.mw + u32(sx) / 32u] >> (u32(sx) % 32u)) & 1u) != 0u;
    }
    if (oldest(u32(clamp(sx, 0, i32(pp.sw) - 1)), u32(clamp(sy, 0, i32(pp.sh) - 1))) < pp.min_age) { return false; }
    for (var dy = -1; dy <= 1; dy++) { for (var dx = -1; dx <= 1; dx++) {
        let xx = u32(clamp(sx + dx, 0, i32(pp.sw) - 1)); let yy = u32(clamp(sy + dy, 0, i32(pp.sh) - 1));
        if (f32(age[yy * pp.swp + xx]) >= pp.min_age) { return true; }
    } }
    return false;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x; let y = gid.y;
    if (x >= pp.w || y >= pp.h) { return; }
    var px = f32(x); var py = f32(y);
    // the camera warp's middles, in frame pixels: (cx, cy) the shift from the sources' blended camera to the camera
    // at this frame's moment, (gx, gy) the camera's motion A to B; what stands still on the screen while it turns stays
    if (pp.cx != 0.0 || pp.cy != 0.0) {
        let iy0 = (py + 0.5) * f32(pp.hq) / f32(pp.hp) - 0.5; let ix0 = (px + 0.5) * f32(pp.wq) / f32(pp.wp) - 0.5;
        let f0 = mq(0, clamp(ix0, EDGE_Q, f32(pp.wq) - 1.0 - EDGE_Q), clamp(iy0, EDGE_Q, f32(pp.hq) - 1.0 - EDGE_Q));
        // the maps hold the motion to A and to B from the same point, so their difference is A to B at any phase
        let d = vec2<f32>((f0.z - f0.x) * pp.fsx, (f0.w - f0.y) * pp.fsy);
        // world content moves on the screen with the turn, whatever its own motion; a weapon, a HUD or a target the
        // crosshair tracks stands still on it
        let lg = max(2.0, length(vec2<f32>(pp.gx, pp.gy)));
        let wc = clamp((length(d) - 0.25 * lg) / (0.5 * lg), 0.0, 1.0);
        px = px - pp.cx * wc; py = py - pp.cy * wc;
    }
    var iy = (py + 0.5) * f32(pp.hq) / f32(pp.hp) - 0.5; var ix = (px + 0.5) * f32(pp.wq) / f32(pp.wp) - 0.5;
    var my = clamp(iy, EDGE_Q, f32(pp.hq) - 1.0 - EDGE_Q); var mx = clamp(ix, EDGE_Q, f32(pp.wq) - 1.0 - EDGE_Q);
    // linear_t reuses the maps of the middle: what is at this pixel at phase t stood (0.5 - t) of its motion away from
    // it at the middle, and its maps are there (two fixed-point steps; sa = 2t)
    if (pp.sa != 1.0) {
        let k = 0.5 * (pp.sa - 1.0);
        var qx = px; var qy = py;
        for (var i = 0; i < 2; i++) {
            let f = mq(0, mx, my);
            qx = px - k * (f.z - f.x) * pp.fsx; qy = py - k * (f.w - f.y) * pp.fsy;
            iy = (qy + 0.5) * f32(pp.hq) / f32(pp.hp) - 0.5; ix = (qx + 0.5) * f32(pp.wq) / f32(pp.wp) - 0.5;
            my = clamp(iy, EDGE_Q, f32(pp.hq) - 1.0 - EDGE_Q); mx = clamp(ix, EDGE_Q, f32(pp.wq) - 1.0 - EDGE_Q);
        }
    }
    let fl = mq(0, mx, my);
    let gxa = px + fl.x * pp.fsx * pp.sa; let gya = py + fl.y * pp.fsy * pp.sa;
    let gxb = px + fl.z * pp.fsx * pp.sb; let gyb = py + fl.w * pp.fsy * pp.sb;
    let vv = mq(1, mx, my) * pp.vs;
    let v0 = vv.x; let v1 = vv.y; let v2 = vv.z;
    let m = max(v0, max(v1, v2));
    let e0 = exp(v0 - m); let e1 = exp(v1 - m); let e2 = exp(v2 - m); let s = e0 + e1 + e2;
    var wa = (e0 + 0.5 * e2) / s * (2.0 - pp.sa); var wb = (e1 + 0.5 * e2) / s * (2.0 - pp.sb);
    let wn = max(wa + wb, 1e-6); wa = wa / wn; wb = wb / wn;
    // the fourth class, in place: its share of the four goes from the warped blend to the unwarped sources mixed by t
    var wp = 0.0;
    if ((pp.decisive & 16u) != 0u) {
        let m4 = max(m, vv.w);
        let e3 = exp(vv.w - m4);
        wp = e3 / (s * exp(m - m4) + e3);
    }
    var r_k = pp.sr; var raw = 0.0;
    // at a panning edge one source looks beyond the frame; the other one shows what is there
    let ka = inside(gxa, gya); let kb = inside(gxb, gyb);
    if (min(ka, kb) < 1.0 && wa * ka + wb * kb > 1e-4) {
        let n = wa * ka + wb * kb; wa = wa * ka / n; wb = wb * kb / n; r_k = r_k * min(ka, kb);
    }
    var ca = sample(tex_a, gxa, gya); var cb = sample(tex_b, gxb, gyb);
    // bit 8: under a change of light over the whole picture (photo_stats.wgsl) both warped sources are relit to the
    // phase's light, so the pick and the mix follow the fade and the sources differ only by what moved
    var flat = 0.0;
    if ((pp.decisive & 256u) != 0u) {
        flat = photo[7];
        let e = photo[6];
        if (e > 0.0) {
            let g = vec3<f32>(photo[0], photo[1], photo[2]); let o = vec3<f32>(photo[3], photo[4], photo[5]);
            ca = lim(mix(ca, g * ca + o, pp.t * e));
            cb = lim(mix(cb, (cb - o) / g, (1.0 - pp.t) * e));
        }
    }
    let aa = ana(ca); let ab = ana(cb);
    var stillw = 0.0;
    if ((pp.decisive & 2u) != 0u) {
        var es = 0.0;
        // the weight is zero once es reaches 0.03 or the warped difference; es only grows, so the first row can decide
        var open = true;
        for (var dy = -1; dy <= 1 && open; dy++) {
            for (var dx = -1; dx <= 1; dx++) {
                let q = vec2<i32>(clamp(i32(x) + dx, 0, i32(pp.w) - 1), clamp(i32(y) + dy, 0, i32(pp.h) - 1));
                es += dot(abs(ana(textureLoad(tex_a, q, 0).rgb) - ana(textureLoad(tex_b, q, 0).rgb)), vec3<f32>(1.0 / 3.0));
            }
            if (dy == -1) { open = es / 9.0 < min(dot(abs(aa - ab), vec3<f32>(1.0 / 3.0)), 0.03); }
        }
        if (open) {
            es = es / 9.0;
            let ef = dot(abs(aa - ab), vec3<f32>(1.0 / 3.0));
            stillw = clamp((ef - es) / 0.04, 0.0, 1.0) * select(0.0, 1.0, es < 0.03);
        }
    }
    if ((pp.decisive & 1u) != 0u) {
        // a frame of one colour (a fade from or to black) has nothing to pick: the soft blend fades
        let k = clamp((dot(abs(aa - ab), vec3<f32>(1.0 / 3.0)) - 0.04) / 0.08, 0.0, 1.0) * (1.0 - flat);
        var pa = select(0.0, 1.0, wa >= wb);
        // bit 6: the coherent pick, packed in the residual layer's fourth channel (pack_maps_pick)
        // with linear_t the pick is voted at the middle; off it, the nearer source moves its pixels less and errs less
        if ((pp.decisive & 64u) != 0u) {
            pa = mq(2, mx, my).w;
            if (pp.sa != 1.0) {
                let u = 1.0 - 2.0 * pp.t;
                pa = mix(pa, select(0.0, 1.0, u > 0.0), clamp((abs(u) - PICK_NEAR) / (0.5 - PICK_NEAR), 0.0, 1.0));
            }
        }
        wa = mix(wa, pa, k); wb = mix(wb, 1.0 - pa, k); r_k = r_k * (1.0 - k);
    }
    if (pp.use_static != 0u) {
        let sa = on_static(gxa, gya); let sb = on_static(gxb, gyb);
        if (sa && sb) { r_k = 0.0; raw = 1.0; } else if (sa) { r_k = 0.0; wa = 0.0; wb = 1.0; } else if (sb) { r_k = 0.0; wa = 1.0; wb = 0.0; }
    }
    let rr = mq(2, ix, iy);
    let res = vec3<f32>(rr.z, rr.y, rr.x);   // BGR -> RGB
    var c = add_res(ca * wa + cb * wb, res * r_k);
    if (wp > 0.0) {
        let here = vec2<i32>(i32(x), i32(y));
        c = mix(c, mix(textureLoad(tex_a, here, 0).rgb, textureLoad(tex_b, here, 0).rgb, pp.t), wp);
    }
    if (stillw > 0.0) {
        let here = vec2<i32>(i32(x), i32(y));
        c = mix(c, 0.5 * (textureLoad(tex_a, here, 0).rgb + textureLoad(tex_b, here, 0).rgb), stillw);
    }
    // bit 7: FH_Pin (options.rs); the patch's statistics come from the pair stage (pin_stats.wgsl)
    if ((pp.decisive & 128u) != 0u) {
        let ef = dot(abs(aa - ab), vec3<f32>(1.0 / 3.0));
        // most pixels leave here: the warped sources agree, or the patch is no place for a pin
        if (ef > PIN_M) {
            let q = unpack2x16unorm(pin[y * pp.w + x]);
            if (q.y > 0.0) {
                let here = vec2<i32>(i32(x), i32(y));
                let w = clamp((ef - 3.0 * q.x / 16.0 - PIN_M) / PIN_M, 0.0, 1.0) * q.y;
                c = mix(c, 0.5 * (textureLoad(tex_a, here, 0).rgb + textureLoad(tex_b, here, 0).rgb), w);
            }
        }
    }
    // both weights below are zero unless a source stood on a protected pixel or this one is within two pairs of it
    let sx = x >> pp.ss; let sy = y >> pp.ss;
    if (pp.use_static != 0u && (raw > 0.0 || oldest(sx, sy) > pp.min_age - 2.0)) {
        // mixed by the phase: what FH_Anchor holds shows the world through, which goes on from one source to the other
        let own = mix(textureLoad(tex_a, vec2<i32>(i32(x), i32(y)), 0).rgb, textureLoad(tex_b, vec2<i32>(i32(x), i32(y)), 0).rgb, pp.t);
        c = mix(c, own, raw);
        // age 0 is a pixel that changed in this pair: no share of the mean even at the shortest ramp (frames 1)
        let ag = f32(age[sy * pp.swp + sx]);
        let k = select(0.0, clamp((ag - pp.min_age + 2.0) / 2.0, 0.0, 1.0), ag >= 1.0);
        c = mix(c, own, k);
    }
    textureStore(dst, vec2<i32>(i32(x), i32(y)), pix(c));
}
