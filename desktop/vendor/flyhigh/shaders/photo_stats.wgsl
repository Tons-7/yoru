// The pair's change of light for the decisive blend (render_tex.wgsl bit 8), once a pair on a 64 x 64 sample grid:
// per channel the gain and offset of A onto B, whether a fade explains the change, how flat the flatter frame is.
struct Par { w: u32, h: u32, _a: u32, _b: u32 };
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
// g (3), o (3), explained, flat
@group(0) @binding(2) var<storage, read_write> photo: array<f32>;
@group(0) @binding(3) var<uniform> pp: Par;

// per thread two rows of a tile: sums and sums of squares of A and of B; a tile's totals land in its first thread's
var<workgroup> sa: array<vec3<f32>, 128>;
var<workgroup> sb: array<vec3<f32>, 128>;
var<workgroup> qa: array<vec3<f32>, 128>;
var<workgroup> qb: array<vec3<f32>, 128>;

@compute @workgroup_size(128)
fn main(@builtin(local_invocation_index) li: u32) {
    let tile = li / 8u;
    var a1 = vec3<f32>(0.0); var b1 = vec3<f32>(0.0); var a2 = vec3<f32>(0.0); var b2 = vec3<f32>(0.0);
    for (var r = 0u; r < 2u; r++) {
        let gy = (tile / 4u) * 16u + li % 8u + 8u * r;
        for (var j = 0u; j < 16u; j++) {
            let gx = (tile % 4u) * 16u + j;
            let q = vec2<i32>(i32((f32(gx) + 0.5) * f32(pp.w) / 64.0), i32((f32(gy) + 0.5) * f32(pp.h) / 64.0));
            let a = textureLoad(tex_a, q, 0).rgb; let b = textureLoad(tex_b, q, 0).rgb;
            a1 += a; b1 += b; a2 += a * a; b2 += b * b;
        }
    }
    sa[li] = a1; sb[li] = b1; qa[li] = a2; qb[li] = b2;
    workgroupBarrier();
    var t = array<vec3<f32>, 4>(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0));
    if (li % 8u == 0u) {
        for (var r = 0u; r < 8u; r++) { t[0] += sa[li + r]; t[1] += sb[li + r]; t[2] += qa[li + r]; t[3] += qb[li + r]; }
    }
    workgroupBarrier();
    if (li % 8u == 0u) { sa[li] = t[0]; sb[li] = t[1]; qa[li] = t[2]; qb[li] = t[3]; }
    workgroupBarrier();
    if (li != 0u) { return; }
    var ma = vec3<f32>(0.0); var mb = vec3<f32>(0.0); var va = vec3<f32>(0.0); var vb = vec3<f32>(0.0);
    for (var i = 0u; i < 16u; i++) { ma += sa[i * 8u]; mb += sb[i * 8u]; va += qa[i * 8u]; vb += qb[i * 8u]; }
    ma = ma / 4096.0; mb = mb / 4096.0;
    let da = sqrt(max(va / 4096.0 - ma * ma, vec3<f32>(0.0))); let db = sqrt(max(vb / 4096.0 - mb * mb, vec3<f32>(0.0)));
    // from whole-frame means and deviations, which motion leaves alone
    let g = select(vec3<f32>(1.0), clamp(db / max(da, vec3<f32>(1e-6)), vec3<f32>(0.25), vec3<f32>(4.0)), da > vec3<f32>(1e-3));
    let o = mb - g * ma;
    // one linear map explains the tile means' change under a fade; motion moves each tile's mean its own way
    var sxx = vec3<f32>(0.0); var sxy = vec3<f32>(0.0);
    for (var i = 0u; i < 16u; i++) {
        let dx = sa[i * 8u] / 256.0 - ma;
        sxx += dx * dx; sxy += dx * (sb[i * 8u] / 256.0 - mb);
    }
    let gl = select(vec3<f32>(1.0), clamp(sxy / max(sxx, vec3<f32>(1e-8)), vec3<f32>(0.25), vec3<f32>(4.0)), sxx > vec3<f32>(1e-5));
    let ol = mb - gl * ma;
    var res = 0.0; var shift = 0.0;
    for (var i = 0u; i < 16u; i++) {
        let x = sa[i * 8u] / 256.0; let y = sb[i * 8u] / 256.0;
        let e = y - gl * x - ol; let d = y - x;
        res += dot(e, e); shift += dot(d, d);
    }
    let share = 1.0 - res / max(shift, 1e-12);
    // a change of the tile means under about a percent per channel (RMS) is left to the pixels
    let m = sqrt(shift / 48.0);
    let explained = clamp((share - 0.7) / 0.2, 0.0, 1.0) * clamp((m - 0.005) / 0.01, 0.0, 1.0)
        * clamp((min(min(gl.x, gl.y), gl.z) - 0.25) / 0.1, 0.0, 1.0);
    photo[0] = g.x; photo[1] = g.y; photo[2] = g.z;
    photo[3] = o.x; photo[4] = o.y; photo[5] = o.z;
    photo[6] = explained;
    photo[7] = clamp((0.02 - min(dot(da, vec3<f32>(1.0 / 3.0)), dot(db, vec3<f32>(1.0 / 3.0)))) / 0.01, 0.0, 1.0);
}
