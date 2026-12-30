enable f16;
// FH_Contrail's curvature per 1/8 cell: k = (a . d) / |d|^2, d the pair's motion A->B of the point at the middle, a
// its change since the previous pair (d minus the previous pair's motion where the point was then, followed back
// from where it sits in A). Zero where the point barely moves or no previous pair leads into this one.
struct Par { h: u32, w: u32, c0: u32, valid: u32, scale: f32, thr: f32, t: f32, gain: f32 };
@group(0) @binding(0) var<storage, read> flow: array<f16>;
@group(0) @binding(1) var<storage, read> prev: array<f16>;
@group(0) @binding(2) var<storage, read_write> dst: array<f16>;
@group(0) @binding(3) var<uniform> pp: Par;

fn cur(c: u32, i: u32) -> f32 { return f32(flow[(pp.c0 + c) * pp.h * pp.w + i]) * pp.scale; }

// bilinear in cell units, clamped at the border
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
    let i = gid.y * pp.w + gid.x;
    let fa = vec2<f32>(cur(0u, i), cur(1u, i));
    let d = vec2<f32>(cur(2u, i), cur(3u, i)) - fa;
    let den = dot(d, d);
    if (f32(prev[4u * pp.h * pp.w]) < 0.5 || den <= pp.thr) { dst[i] = f16(0.0); return; }
    // flow is in pixels of the network's input, eight to a cell
    let xa = vec2<f32>(f32(gid.x), f32(gid.y)) + fa / 8.0;
    var q = xa;
    for (var it = 0; it < 3; it++) {
        q = xa - vec2<f32>(before(2u, q), before(3u, q)) / 8.0;
    }
    let dp = vec2<f32>(before(2u, q) - before(0u, q), before(3u, q) - before(1u, q));
    dst[i] = f16(clamp(dot(d - dp, d) / den, -1000.0, 1000.0));
}
