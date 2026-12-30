// GMHS separable box filter over f32 maps (entry `box_h` along x, `box_v` along y), radius r, edge replicate. A thread
// makes 4 neighbouring outputs from one pass over their joint window: 2r + 4 loads instead of 4 (2r + 1), and each
// output still adds its taps in order, so the sums are those of one window at a time.
struct Par { c: u32, h: u32, w: u32, r: u32 };
@group(0) @binding(0) var<storage, read> src: array<f32>;
@group(0) @binding(1) var<storage, read_write> dst: array<f32>;
@group(0) @binding(2) var<uniform> pp: Par;

fn add_tap(acc: vec4<f32>, v: f32, t: i32, r: i32) -> vec4<f32> {
    var a = acc;
    if (t <= r) { a.x = a.x + v; }
    if (t >= 1 - r && t <= r + 1) { a.y = a.y + v; }
    if (t >= 2 - r && t <= r + 2) { a.z = a.z + v; }
    if (t >= 3 - r) { a.w = a.w + v; }
    return a;
}

@compute @workgroup_size(8, 8, 1)
fn box_h(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x0 = gid.x * 4u; let y = gid.y; let c = gid.z;
    if (x0 >= pp.w || y >= pp.h || c >= pp.c) { return; }
    let row = (c * pp.h + y) * pp.w; let r = i32(pp.r); let wm = i32(pp.w) - 1;
    var acc = vec4<f32>(0.0);
    for (var t: i32 = -r; t <= r + 3; t = t + 1) { acc = add_tap(acc, src[row + u32(clamp(i32(x0) + t, 0, wm))], t, r); }
    let n = f32(2 * r + 1);
    for (var j: u32 = 0u; j < 4u && x0 + j < pp.w; j = j + 1u) { dst[row + x0 + j] = acc[j] / n; }
}

@compute @workgroup_size(8, 8, 1)
fn box_v(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x; let y0 = gid.y * 4u; let c = gid.z;
    if (x >= pp.w || y0 >= pp.h || c >= pp.c) { return; }
    let plane = c * pp.h * pp.w; let r = i32(pp.r); let hm = i32(pp.h) - 1;
    var acc = vec4<f32>(0.0);
    for (var t: i32 = -r; t <= r + 3; t = t + 1) {
        acc = add_tap(acc, src[plane + u32(clamp(i32(y0) + t, 0, hm)) * pp.w + x], t, r);
    }
    let n = f32(2 * r + 1);
    for (var j: u32 = 0u; j < 4u && y0 + j < pp.h; j = j + 1u) { dst[plane + (y0 + j) * pp.w + x] = acc[j] / n; }
}
