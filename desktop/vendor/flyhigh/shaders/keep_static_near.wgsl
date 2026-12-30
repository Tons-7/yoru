enable f16;
// Static protection: above 0 where a tile within REACH changed (keep_static_change*.wgsl). The age pass looks for
// motion at most 32 px around a pixel, within 4 tiles of its own, so a 0 here means it finds none
struct P { tw: u32, th: u32, _a: u32, _b: u32 };
@group(0) @binding(0) var<storage, read> changed: array<f16>;
@group(0) @binding(1) var<storage, read_write> outp: array<f16>;
@group(0) @binding(2) var<uniform> p: P;

const REACH: i32 = 4;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= p.tw || gid.y >= p.th) { return; }
    var any = 0.0;
    for (var dy = -REACH; dy <= REACH; dy++) {
        let row = u32(clamp(i32(gid.y) + dy, 0, i32(p.th) - 1)) * p.tw;
        for (var dx = -REACH; dx <= REACH; dx++) {
            any = max(any, f32(changed[row + u32(clamp(i32(gid.x) + dx, 0, i32(p.tw) - 1))]));
        }
    }
    outp[gid.y * p.tw + gid.x] = f16(any);
}
