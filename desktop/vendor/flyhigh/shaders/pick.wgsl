enable f16;
// The decisive blend's coherent pick (FH_V1): the source a disagreeing pixel takes follows the visibility vote (A's
// share minus B's) averaged over a box of 2r + 1 quarter cells (r from PICK_RADIUS_PX, render.rs), not the pixel's
// own vote, which switches where the vote is close and leaves seams; the feather turns a close vote into a mix.
// rows: the vote, boxed along the row; cols: boxed along the column and feathered into the weight of A.
struct Par { hq: u32, wq: u32, v0: u32, r: u32, feather: f32, vs: f32, _a: u32, _b: u32 };
@group(0) @binding(0) var<storage, read> src: array<f16>;
@group(0) @binding(1) var<storage, read_write> dst: array<f16>;
@group(0) @binding(2) var<uniform> pp: Par;

fn vote(x: u32, y: u32) -> f32 {
    let plane = pp.hq * pp.wq; let i = pp.v0 * plane + y * pp.wq + x;
    let v0 = f32(src[i]) * pp.vs; let v1 = f32(src[i + plane]) * pp.vs; let v2 = f32(src[i + 2u * plane]) * pp.vs;
    let m = max(v0, max(v1, v2));
    let e0 = exp(v0 - m); let e1 = exp(v1 - m); let e2 = exp(v2 - m);
    return (e0 - e1) / (e0 + e1 + e2);
}

@compute @workgroup_size(8, 8, 1)
fn rows(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= pp.wq || gid.y >= pp.hq) { return; }
    let r = i32(pp.r); var s = 0.0;
    for (var d = -r; d <= r; d++) {
        s += vote(u32(clamp(i32(gid.x) + d, 0, i32(pp.wq) - 1)), gid.y);
    }
    dst[gid.y * pp.wq + gid.x] = f16(s / f32(2 * r + 1));
}

@compute @workgroup_size(8, 8, 1)
fn cols(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= pp.wq || gid.y >= pp.hq) { return; }
    let r = i32(pp.r); var s = 0.0;
    for (var d = -r; d <= r; d++) {
        s += f32(src[u32(clamp(i32(gid.y) + d, 0, i32(pp.hq) - 1)) * pp.wq + gid.x]);
    }
    dst[gid.y * pp.wq + gid.x] = f16(clamp(s / f32(2 * r + 1) / (2.0 * pp.feather) + 0.5, 0.0, 1.0));
}
