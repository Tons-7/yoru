enable f16;
// FlyHighFG2's global matching: every cell of one frame against every cell of the other, a softmax over the cosine
// similarity times `s`, the expected displacement in cells and the peak probability. Workgroup y = 0: A against B
// (channels 0, 1 and 4); 1: B against A (2, 3 and 5). Features of at most 64 channels, a multiple of 4.
struct Par { c: u32, h: u32, w: u32, x0: u32, s: f32, _b: u32, _c: u32, _d: u32 };
@group(0) @binding(0) var<storage, read> fa: array<f16>;
@group(0) @binding(1) var<storage, read> fb: array<f16>;
@group(0) @binding(2) var<storage, read_write> outp: array<f16>;
@group(0) @binding(3) var<uniform> pp: Par;

// a workgroup takes QB queries, each over KL lanes with an online softmax per lane, merged at the end; the keys pass
// through workgroup memory TK at a time as rows of vec4 shared by all QB queries, RS = 17 vec4 apart: at 16 every
// lane would read the same bank. A key's cell coordinates come once per tile with its inverse norm, not from a u32
// division for every query and key, and a lane runs its two keys of a tile as independent dot chains.
// After the last tile the key memory holds the lanes' states for the merge.
const QB: u32 = 16u;
const KL: u32 = 16u;
const TK: u32 = 32u;
const RS: u32 = 17u;
var<workgroup> q: array<vec4<f32>, 272>;
var<workgroup> keys: array<vec4<f32>, 544>;
var<workgroup> kinv: array<f32, 32>;
var<workgroup> kxy: array<vec2<f32>, 32>;

fn query(dir: u32, i: u32) -> f32 {
    if (dir == 0u) { return f32(fa[i]); }
    return f32(fb[i]);
}
fn key(dir: u32, i: u32) -> f32 {
    if (dir == 0u) { return f32(fb[i]); }
    return f32(fa[i]);
}

@compute @workgroup_size(256, 1, 1)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let cells = pp.h * pp.w; let dir = wg.y; let c4 = pp.c / 4u;
    let qi = li / KL; let lane = li % KL;
    let wx = wg.x + pp.x0; let n = wx * QB + qi;
    {
        let a = li / 16u; let v4 = li % 16u; let nn = wx * QB + a;
        var v = vec4<f32>(0.0);
        if (nn < cells && v4 < c4) {
            let c = 4u * v4;
            v = vec4<f32>(query(dir, c * cells + nn), query(dir, (c + 1u) * cells + nn), query(dir, (c + 2u) * cells + nn),
                          query(dir, (c + 3u) * cells + nn));
        }
        q[a * RS + v4] = v;
    }
    workgroupBarrier();
    var qn = 0.0;
    for (var j = 0u; j < c4; j++) { let v = q[qi * RS + j]; qn += dot(v, v); }
    let qs = pp.s / max(sqrt(qn), 1e-12);
    var mx = -1e30; var sum = 0.0; var ex = 0.0; var ey = 0.0;
    for (var m0 = 0u; m0 < cells; m0 += TK) {
        let tn = min(TK, cells - m0);
        workgroupBarrier();
        for (var j = li; j < TK * 16u; j += 256u) {
            let v4 = j / TK; let k = j % TK;
            var v = vec4<f32>(0.0);
            if (k < tn && v4 < c4) {
                let c = 4u * v4; let m = m0 + k;
                v = vec4<f32>(key(dir, c * cells + m), key(dir, (c + 1u) * cells + m), key(dir, (c + 2u) * cells + m),
                              key(dir, (c + 3u) * cells + m));
            }
            keys[k * RS + v4] = v;
        }
        workgroupBarrier();
        if (li < TK) {
            var s2 = 0.0;
            for (var j = 0u; j < c4; j++) { let v = keys[li * RS + j]; s2 += dot(v, v); }
            kinv[li] = 1.0 / max(sqrt(s2), 1e-12);
            let m = m0 + li;
            kxy[li] = vec2<f32>(f32(m % pp.w), f32(m / pp.w));
        }
        workgroupBarrier();
        if (n < cells) {
            // a lane's two keys (lane, lane + 16) get independent accumulators: the dot chains overlap, the softmax
            // updates still run in key order.
            let k0 = lane; let k1 = lane + KL;
            var d0 = 0.0; var d1 = 0.0;
            for (var j = 0u; j < c4; j++) {
                let qv = q[qi * RS + j];
                d0 += dot(qv, keys[k0 * RS + j]);
                d1 += dot(qv, keys[k1 * RS + j]);
            }
            for (var t = 0u; t < 2u; t++) {
                let k = k0 + t * KL;
                if (k < tn) {
                    let l = select(d0, d1, t == 1u) * qs * kinv[k];
                    let xy = kxy[k];
                    let x = xy.x; let y = xy.y;
                    if (l > mx) {
                        let r = exp(mx - l); sum = sum * r + 1.0; ex = ex * r + x; ey = ey * r + y; mx = l;
                    } else {
                        let e = exp(l - mx); sum += e; ex += e * x; ey += e * y;
                    }
                }
            }
        }
    }
    workgroupBarrier();
    keys[li] = vec4<f32>(mx, sum, ex, ey);
    workgroupBarrier();
    if (lane != 0u || n >= cells) { return; }
    var top = -1e30;
    for (var k = 0u; k < KL; k++) { top = max(top, keys[qi * KL + k].x); }
    var s = 0.0; var sx = 0.0; var sy = 0.0;
    for (var k = 0u; k < KL; k++) {
        let p = keys[qi * KL + k];
        let r = exp(p.x - top);
        s += p.y * r; sx += p.z * r; sy += p.w * r;
    }
    let px = f32(n % pp.w); let py = f32(n / pp.w);
    let o = 2u * dir;
    outp[o * cells + n] = f16(sx / s - px);
    outp[(o + 1u) * cells + n] = f16(sy / s - py);
    outp[(4u + dir) * cells + n] = f16(1.0 / s);
}
