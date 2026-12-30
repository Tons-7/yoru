enable f16;
// FH_Anchor, how dense the held contours are around each tile of 4 x 4 cells: a 5 x 5 Gaussian that, with the tiles'
// own extent and the interpolation between them (anchor_raise.wgsl), is about 10 pixels of a 1080-line frame wide. It
// joins an icon's contours into the whole icon and leaves a lone speck too thin to hold.
struct P { tw: u32, th: u32, _a: u32, _b: u32 };
@group(0) @binding(0) var<storage, read> tiles: array<f16>;
@group(0) @binding(1) var<storage, read_write> outp: array<f16>;
@group(0) @binding(2) var<uniform> p: P;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= p.tw || gid.y >= p.th) { return; }
    var w = array<f32, 5>(0.0778, 0.2438, 0.3568, 0.2438, 0.0778);
    var s = 0.0;
    for (var j = 0; j < 5; j++) {
        let y = i32(gid.y) + j - 2;
        if (y < 0 || y >= i32(p.th)) { continue; }
        for (var i = 0; i < 5; i++) {
            let x = i32(gid.x) + i - 2;
            if (x >= 0 && x < i32(p.tw)) { s += f32(tiles[u32(y) * p.tw + u32(x)]) * w[i] * w[j]; }
        }
    }
    outp[gid.y * p.tw + gid.x] = f16(s);
}
