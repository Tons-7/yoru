// Static protection on the fast path: bit x % 32 of word (y, x / 32) of the mask is whether an age within a pixel of
// (x, y), each neighbour clamped to the frame, reaches min_age. render_tex.wgsl's test for a warped position inside the
// frame is then one read of a mask that stays in cache instead of up to nine reads of the frame-sized ages. Made from
// the bits keep_static_age_tex.wgsl writes in the same layout (whether the age at (x, y) itself reaches min_age;
// keep_static_lock.wgsl adds the ages it raises): a word ORs three rows' words, then takes the neighbouring columns.
struct P { w: u32, h: u32, mw: u32, _a: u32 };
@group(0) @binding(0) var<storage, read> bits: array<u32>;   // [hp][mw]
@group(0) @binding(1) var<storage, read_write> mask: array<u32>;   // [h][mw]
@group(0) @binding(2) var<uniform> p: P;

fn rows(k: u32, y: u32) -> u32 {
    let up = u32(max(i32(y) - 1, 0)); let down = min(y + 1u, p.h - 1u);
    return bits[up * p.mw + k] | bits[y * p.mw + k] | bits[down * p.mw + k];
}

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let k = gid.x; let y = gid.y;
    if (k >= p.mw || y >= p.h) { return; }
    let a = rows(k, y);
    // the column left of the word (column 0 itself at the frame's edge) and right of it (none past the frame: the
    // last pixel's clamped neighbour is that pixel)
    var left = a & 1u;
    if (k > 0u) { left = rows(k - 1u, y) >> 31u; }
    var right = 0u;
    if (k + 1u < p.mw) { right = rows(k + 1u, y) & 1u; }
    mask[y * p.mw + k] = a | ((a << 1u) | left) | ((a >> 1u) | (right << 31u));
}
