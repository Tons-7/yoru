enable f16;
// FH_Contrail learned, gated: contrail.wgsl's plane of path positions from the model's curvature, the bend faded out
// where the pair's motion A -> B grows from `lo` to `hi` (pixels of the network's input). On a flick the motion before
// the pair says little about the path within it; on moderate motion it does.
struct Par { h: u32, w: u32, c0: u32, fc0: u32, scale: f32, fscale: f32, t: f32, gain: f32, lo: f32, hi: f32, _a: u32, _b: u32 };
@group(0) @binding(0) var<storage, read> src: array<f16>;
@group(0) @binding(1) var<storage, read> flow: array<f16>;
@group(0) @binding(2) var<storage, read_write> dst: array<f16>;
@group(0) @binding(3) var<uniform> pp: Par;

fn fl(c: u32, i: u32) -> f32 { return f32(flow[(pp.fc0 + c) * pp.h * pp.w + i]) * pp.fscale; }

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= pp.w || gid.y >= pp.h) { return; }
    var s = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let x = u32(clamp(i32(gid.x) + dx, 0, i32(pp.w) - 1));
            let y = u32(clamp(i32(gid.y) + dy, 0, i32(pp.h) - 1));
            s += f32(src[pp.c0 * pp.h * pp.w + y * pp.w + x]) * pp.scale;
        }
    }
    let i = gid.y * pp.w + gid.x;
    let d = length(vec2<f32>(fl(2u, i) - fl(0u, i), fl(3u, i) - fl(1u, i)));
    let g = clamp((pp.hi - d) / max(pp.hi - pp.lo, 1e-3), 0.0, 1.0);
    let t = pp.t;
    let p = clamp(t + (t * t - t) * 0.5 * pp.gain * g * s / 9.0, t - 0.3, t + 0.3);
    dst[i] = f16(clamp(p, 0.02, 0.98));
}
