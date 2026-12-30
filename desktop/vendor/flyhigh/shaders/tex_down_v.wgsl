// Fast render input past tex_down_sep.wgsl's range, first of two passes: along y from the frame into columns of the
// padded frame's width, RGB planes in f32. Along y first: a workgroup's threads read neighbouring texels of one row.
// The weights come from the host (`tab`): the encoder's quarter straight from the frame takes the two antialiased
// downscales it replaces (frame -> network size -> quarter) composed into one filter, so it sees the same input.
struct P { w: u32, h: u32, iw: u32, ih: u32, ow: u32, oh: u32, _a: u32, _b: u32 };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> tmp: array<f32>;
@group(0) @binding(2) var<uniform> p: P;
// per output row (start, count, offset of its weights), then per output column the same, then the weights (f32 bits)
@group(0) @binding(3) var<storage, read> tab: array<u32>;

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x; let oy = gid.y;
    if (x >= p.iw || oy >= p.oh) { return; }
    let start = tab[3u * oy]; let count = tab[3u * oy + 1u]; let off = tab[3u * oy + 2u];
    let tx = min(i32(x), i32(p.w) - 1);
    var acc = vec3<f32>(0.0);
    for (var k = 0u; k < count; k++) {
        let y = min(i32(start + k), i32(p.h) - 1);
        acc += textureLoad(src, vec2<i32>(tx, y), 0).rgb * bitcast<f32>(tab[off + k]);
    }
    let plane = p.oh * p.iw; let o = oy * p.iw + x;
    tmp[o] = acc.r; tmp[plane + o] = acc.g; tmp[2u * plane + o] = acc.b;
}
