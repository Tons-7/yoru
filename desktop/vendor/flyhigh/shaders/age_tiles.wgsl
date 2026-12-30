enable f16;
// Static protection: the largest age in every 8 x 8 tile and the pixel around it, so the render can skip age reads; from
// the tiles' own maxima 3 x 3 around (keep_static_age*.wgsl, keep_static_lock.wgsl), never below the exact value
struct P { w: u32, h: u32, wp: u32, tw: u32, th: u32, _a: u32, _b: u32, _c: u32 };
@group(0) @binding(0) var<storage, read> own: array<f16>;
@group(0) @binding(1) var<storage, read_write> outp: array<f16>;
@group(0) @binding(2) var<uniform> p: P;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= p.tw || gid.y >= p.th) { return; }
    var m = -65504.0;
    for (var dy = -1; dy <= 1; dy++) {
        let row = u32(clamp(i32(gid.y) + dy, 0, i32(p.th) - 1)) * p.tw;
        for (var dx = -1; dx <= 1; dx++) {
            m = max(m, f32(own[row + u32(clamp(i32(gid.x) + dx, 0, i32(p.tw) - 1))]));
        }
    }
    outp[gid.y * p.tw + gid.x] = f16(m);
}
