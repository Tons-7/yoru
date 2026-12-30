enable f16;
// FH_Anchor, the contours that stand on the screen: per cell of about 2 x 2 pixels of a 1080-line frame, the count of
// source pairs in which the world went across the contour there while the contour stayed, though the world shows
// through around it. Motion along a contour proves nothing, nor does a pattern the world moved by its own period (a
// fence): it stayed, but it is where the world went as well. Out: the share of held cells per 4 x 4 cells.
struct P { w: u32, h: u32, cw: u32, ch: u32, tw: u32, th: u32, mw: u32, mh: u32, ux: f32, uy: f32, cell: f32, k: f32 };
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<storage, read> motion: array<f16>;   // anchor_motion.wgsl
@group(0) @binding(4) var<storage, read_write> count: array<f16>;   // [ch][cw], kept between pairs
@group(0) @binding(5) var<storage, read_write> tiles: array<f16>;   // [th][tw]
@group(0) @binding(6) var<uniform> p: P;

// a contour: this many levels (0..255) of brightness a cell
const STRONG: f32 = 2.0;
// the share of the gradient the two frames have in common from which it stayed, and under which it is gone
const STAYED: f32 = 0.8;
const GONE: f32 = 0.5;
// the correlation from which a contour counts as taken along by the world
const TAKEN: f32 = 0.7;
// how far the world has to go across the contour in a pair; lengths are in pixels of a 1080-line frame, k (the frame's
// lines / 1080) of its own
const ACROSS: f32 = 2.5;
// the distance between the samples compared
const APART: f32 = 3.0;
const NEED: f32 = 5.0;
// a contour just found starts here, so a pair or two that hide it do not let it go
const KNOWN: f32 = 12.0;
const MOST: f32 = 24.0;
const LOSS: f32 = 4.0;

// a 16 x 16 workgroup's cells and the two around them
const T: u32 = 20u;
var<workgroup> lum: array<vec2<f32>, 400>;
var<workgroup> held: array<atomic<u32>, 16>;

const LUMA: vec3<f32> = vec3<f32>(76.245, 149.685, 29.07);

// the correlation of 3 x 3 samples around a pixel position of the first frame with those moved by d in the second
fn alike(at: vec2<f32>, d: vec2<f32>) -> f32 {
    let size = vec2<f32>(f32(p.w), f32(p.h));
    var a = 0.0; var b = 0.0; var aa = 0.0; var bb = 0.0; var ab = 0.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let q = at + APART * p.k * vec2<f32>(f32(i), f32(j));
            let u = dot(textureSampleLevel(tex_a, samp, q / size, 0.0).rgb, LUMA);
            let v = dot(textureSampleLevel(tex_b, samp, (q + d) / size, 0.0).rgb, LUMA);
            a += u; b += v; aa += u * u; bb += v * v; ab += u * v;
        }
    }
    return (9.0 * ab - a * b) / sqrt(max((9.0 * aa - a * a) * (9.0 * bb - b * b), 1.0));
}
// whether what is there is also where the world took it; the motion around is a mean and comes out a little short
fn went(at: vec2<f32>, d: vec2<f32>) -> bool {
    for (var k = 0; k < 4; k++) {
        if (alike(at, d * (0.9 + 0.1 * f32(k))) > TAKEN) { return true; }
    }
    return false;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li < 16u) { atomicStore(&held[li], 0u); }
    let o = vec2<i32>(wg.xy * 16u) - vec2<i32>(2);
    for (var i = li; i < T * T; i += 256u) {
        let q = clamp(o + vec2<i32>(i32(i % T), i32(i / T)), vec2<i32>(0), vec2<i32>(i32(p.cw) - 1, i32(p.ch) - 1));
        // the cell's centre: at 2 x 2 pixels their mean
        let uv = (vec2<f32>(q) + 0.5) * p.cell / vec2<f32>(f32(p.w), f32(p.h));
        lum[i] = vec2<f32>(dot(textureSampleLevel(tex_a, samp, uv, 0.0).rgb, LUMA),
                           dot(textureSampleLevel(tex_b, samp, uv, 0.0).rgb, LUMA));
    }
    workgroupBarrier();
    let lx = li % 16u; let ly = li / 16u;
    let x = wg.x * 16u + lx; let y = wg.y * 16u + ly;
    if (x < p.cw && y < p.ch) {
        // a Sobel of the 3 x 3 smoothed picture
        var edge = array<f32, 5>(-0.125, -0.25, 0.0, 0.25, 0.125);
        var soft = array<f32, 5>(0.0625, 0.25, 0.375, 0.25, 0.0625);
        var gx = vec2<f32>(0.0); var gy = vec2<f32>(0.0);
        for (var j = 0u; j < 5u; j++) {
            for (var i = 0u; i < 5u; i++) {
                let v = lum[(ly + j) * T + lx + i];
                gx += v * (edge[i] * soft[j]); gy += v * (soft[i] * edge[j]);
            }
        }
        let m = dot(gx, gx) + dot(gy, gy);
        let at = y * p.cw + x;
        var c = f32(count[at]);
        if (m > 2.0 * STRONG * STRONG) {
            let same = 2.0 * (gx.x * gx.y + gy.x * gy.y) / m;
            let g = vec2<f32>(gx.x + gx.y, gy.x + gy.y);
            let n = p.mw * p.mh;
            let cell = min(u32((f32(y) + 0.5) * p.uy), p.mh - 1u) * p.mw + min(u32((f32(x) + 0.5) * p.ux), p.mw - 1u);
            let d = vec2<f32>(f32(motion[cell]), f32(motion[n + cell]));
            if (same < GONE) { c = max(c - LOSS, 0.0); }
            else if (same > STAYED && abs(dot(g, d)) > ACROSS * p.k * length(g)) {
                let here = (vec2<f32>(f32(x), f32(y)) + 0.5) * p.cell;
                let there = here + 1.2 * d;
                if (went(here, d)) { c = max(c - 1.0, 0.0); }
                // taken out of the frame, it cannot be looked for there
                else if (all(there >= vec2<f32>(0.0)) && all(there <= vec2<f32>(f32(p.w), f32(p.h)))) {
                    c = min(select(c + 1.0, KNOWN, c + 1.0 == NEED), MOST);
                }
            }
            count[at] = f16(c);
            if (c >= NEED && same >= GONE) { atomicAdd(&held[(ly / 4u) * 4u + lx / 4u], 1u); }
        }
    }
    workgroupBarrier();
    let tx = wg.x * 4u + li % 4u; let ty = wg.y * 4u + li / 4u;
    if (li < 16u && tx < p.tw && ty < p.th) { tiles[ty * p.tw + tx] = f16(f32(atomicLoad(&held[li])) / 16.0); }
}
