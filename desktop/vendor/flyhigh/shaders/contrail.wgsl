enable f16;
// FH_Contrail: where on its path a point is at phase t when it moves with the acceleration seen across the previous
// pair, not on the straight A->B segment. The pair's motion is anchored at the middle of A and B, so at t = 0.5 its
// 1/8 grid is the output grid. save, run before the pair writes its motion: the last pair's motion becomes this
// pair's previous one (element 4n: 1 when this pair's A is the last pair's B, else 0). tau: the plane of path
// positions from the curvature k (at plane c0, times scale), boxed 3 x 3, times gain.
struct Par { h: u32, w: u32, c0: u32, valid: u32, scale: f32, thr: f32, t: f32, gain: f32 };
@group(0) @binding(0) var<storage, read> src: array<f16>;
@group(0) @binding(1) var<storage, read_write> dst: array<f16>;
@group(0) @binding(2) var<uniform> pp: Par;

@compute @workgroup_size(8, 8, 1)
fn save(@builtin(global_invocation_id) gid: vec3<u32>) {
    let n = pp.h * pp.w;
    if (gid.x == 0u && gid.y == 0u) {
        dst[4u * n] = f16(f32(pp.valid));
        if (pp.valid == 1u) {
            dst[4u * n + 4u] = dst[4u * n + 3u];
            dst[4u * n + 3u] = dst[4u * n + 2u];
            dst[4u * n + 2u] = dst[4u * n + 1u];
        } else {
            dst[4u * n + 2u] = f16(-1.0);
            dst[4u * n + 3u] = f16(-1.0);
            dst[4u * n + 4u] = f16(-1.0);
        }
    }
    if (pp.valid == 0u || gid.x >= pp.w || gid.y >= pp.h) { return; }
    let i = gid.y * pp.w + gid.x;
    for (var c = 0u; c < 4u; c++) {
        dst[c * n + i] = f16(f32(src[(pp.c0 + c) * n + i]) * pp.scale);
    }
}

// cadence: a previous step under ONE_OFF.x or over ONE_OFF.y times this pair's stands out when the two steps before it
// agree with this one within the square root of that ratio (ALIKE at most): a held or repeated frame or a doubled
// step of the source's cadence, no change of speed
const ONE_OFF = vec2<f32>(0.15, 1.4);
const ALIKE = 2.5;

var<workgroup> sums: array<vec2<f32>, 256>;

// cadence, run after the pair writes its motion: its step, the mean |d| of the points that move (|d|^2 over thr), goes
// to element 4n + 1 (save moves it on to 4n + 2 .. 4n + 4, or -1 where no pair leads in); after a step that stands
// out the previous pair leads into nothing
@compute @workgroup_size(256, 1, 1)
fn cadence(@builtin(local_invocation_index) li: u32) {
    let n = pp.h * pp.w;
    var s = vec2<f32>(0.0);
    for (var i = li; i < n; i += 256u) {
        let d = vec2<f32>(f32(src[(pp.c0 + 2u) * n + i]) - f32(src[pp.c0 * n + i]),
                          f32(src[(pp.c0 + 3u) * n + i]) - f32(src[(pp.c0 + 1u) * n + i])) * pp.scale;
        if (dot(d, d) > pp.thr) { s += vec2<f32>(length(d), 1.0); }
    }
    sums[li] = s;
    workgroupBarrier();
    for (var k = 128u; k > 0u; k >>= 1u) {
        if (li < k) { sums[li] += sums[li + k]; }
        workgroupBarrier();
    }
    if (li != 0u) { return; }
    let cur = sums[0].x / max(sums[0].y, 1.0);
    let before = vec3<f32>(f32(dst[4u * n + 2u]), f32(dst[4u * n + 3u]), f32(dst[4u * n + 4u]));
    dst[4u * n + 1u] = f16(cur);
    if (cur <= 0.0 || min(before.x, min(before.y, before.z)) < 0.0) { return; }
    let r = before / cur;
    let c = min(ALIKE, sqrt(max(r.x, 1.0 / max(r.x, 1e-3))));
    let alike = all(r.yz >= vec2<f32>(1.0 / c)) && all(r.yz <= vec2<f32>(c));
    if ((r.x < ONE_OFF.x || r.x > ONE_OFF.y) && alike) { dst[4u * n] = f16(0.0); }
}

@compute @workgroup_size(8, 8, 1)
fn tau(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= pp.w || gid.y >= pp.h) { return; }
    var s = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let x = u32(clamp(i32(gid.x) + dx, 0, i32(pp.w) - 1));
            let y = u32(clamp(i32(gid.y) + dy, 0, i32(pp.h) - 1));
            s += f32(src[pp.c0 * pp.h * pp.w + y * pp.w + x]) * pp.scale;
        }
    }
    let t = pp.t;
    let p = clamp(t + (t * t - t) * 0.5 * pp.gain * s / 9.0, t - 0.3, t + 0.3);
    dst[gid.y * pp.w + gid.x] = f16(clamp(p, 0.02, 0.98));
}
