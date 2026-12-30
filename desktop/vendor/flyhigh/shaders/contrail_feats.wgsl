enable f16;
// FH_Contrail learned: the inputs of the model's small network that predicts the curvature per 1/8 cell, in the
// order it takes them: the pair's motion fa, fb and the previous pair's motion d_prev where the point was then (/16),
// the change d - d_prev (/16), the curvature k of contrail_k.wgsl's formula (/4) and its mask, log(1 + |d|),
// log(1 + |d_prev|). With no previous pair the point counts as moving steadily (d_prev = d). `gain` scales the motions
// to pixels of the picture the network expects (CONTRAIL_LEARNED_LINES, contrail.rs).
struct Par { h: u32, w: u32, c0: u32, valid: u32, scale: f32, thr: f32, t: f32, gain: f32 };
@group(0) @binding(0) var<storage, read> flow: array<f16>;
@group(0) @binding(1) var<storage, read> prev: array<f16>;
@group(0) @binding(2) var<storage, read_write> dst: array<f16>;
@group(0) @binding(3) var<uniform> pp: Par;

fn cur(c: u32, i: u32) -> f32 { return f32(flow[(pp.c0 + c) * pp.h * pp.w + i]) * pp.scale; }

fn before(c: u32, q: vec2<f32>) -> f32 {
    let p = clamp(q, vec2<f32>(0.0), vec2<f32>(f32(pp.w - 1u), f32(pp.h - 1u)));
    let x0 = u32(floor(p.x)); let y0 = u32(floor(p.y));
    let x1 = min(x0 + 1u, pp.w - 1u); let y1 = min(y0 + 1u, pp.h - 1u);
    let f = p - vec2<f32>(f32(x0), f32(y0));
    let o = c * pp.h * pp.w;
    let a = mix(f32(prev[o + y0 * pp.w + x0]), f32(prev[o + y0 * pp.w + x1]), f.x);
    let b = mix(f32(prev[o + y1 * pp.w + x0]), f32(prev[o + y1 * pp.w + x1]), f.x);
    return mix(a, b, f.y);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= pp.w || gid.y >= pp.h) { return; }
    let n = pp.h * pp.w;
    let i = gid.y * pp.w + gid.x;
    let fa = vec2<f32>(cur(0u, i), cur(1u, i));
    let fb = vec2<f32>(cur(2u, i), cur(3u, i));
    let d = fb - fa;
    var dp = d;
    if (f32(prev[4u * n]) >= 0.5) {
        // flow is in pixels of the network's input, eight to a cell
        let xa = vec2<f32>(f32(gid.x), f32(gid.y)) + fa / 8.0;
        var q = xa;
        for (var it = 0; it < 3; it++) {
            q = xa - vec2<f32>(before(2u, q), before(3u, q)) / 8.0;
        }
        dp = vec2<f32>(before(2u, q) - before(0u, q), before(3u, q) - before(1u, q));
    }
    let acc = d - dp;
    let den = dot(d, d);
    let m = select(0.0, 1.0, den > pp.thr);
    let k = clamp(dot(acc, d) / max(den, 1e-3), -20.0, 20.0) * m;
    // the network's motion inputs end at +-64 px (c = 4 after /16); cuts and teleports move hundreds
    let c = 4.0;
    let u = pp.gain / 16.0;
    var v = array<f32, 12>(clamp(fa.x * u, -c, c), clamp(fa.y * u, -c, c), clamp(fb.x * u, -c, c),
                           clamp(fb.y * u, -c, c), clamp(dp.x * u, -c, c), clamp(dp.y * u, -c, c),
                           clamp(acc.x * u, -c, c), clamp(acc.y * u, -c, c), k / 4.0, m,
                           log(1.0 + sqrt(den) * pp.gain), log(1.0 + length(dp) * pp.gain));
    for (var c = 0u; c < 12u; c++) {
        dst[c * n + i] = f16(v[c]);
    }
}
