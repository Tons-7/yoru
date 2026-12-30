// FH_Pin's half that does not depend on the phase (render_tex.wgsl bit 7), once a pair: over the 5 x 5 patch around
// each pixel the sources' mean difference es and the pin's weight f, zero where they differ by 5 PIN_HI or more at
// the pixel itself. Packed as unorm16 (es * 16, f): es * 16 clips only where f is zero, which the render skips.
struct Par { w: u32, h: u32, _a: u32, _b: u32 };
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> pin: array<u32>;
@group(0) @binding(3) var<uniform> pp: Par;

// f is zero from a mean difference of PIN_HI over the patch, and up to a texture of PIN_TEX (the deviation of the
// sources' mean grey over the patch), 0..1
const PIN_HI: f32 = 0.02;
const PIN_TEX: f32 = 0.02;
// a 16 x 16 workgroup's pixels and the two around them
const T: u32 = 20u;
var<workgroup> dd: array<f32, 400>;
var<workgroup> gg: array<f32, 400>;

@compute @workgroup_size(16, 16)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let o = vec2<i32>(wg.xy * 16u) - vec2<i32>(2);
    let hi = vec2<i32>(i32(pp.w) - 1, i32(pp.h) - 1);
    for (var i = li; i < T * T; i += 256u) {
        let q = clamp(o + vec2<i32>(i32(i % T), i32(i / T)), vec2<i32>(0), hi);
        let qa = textureLoad(tex_a, q, 0).rgb; let qb = textureLoad(tex_b, q, 0).rgb;
        dd[i] = dot(abs(qa - qb), vec3<f32>(1.0 / 3.0));
        gg[i] = dot(qa + qb, vec3<f32>(1.0 / 6.0));
    }
    workgroupBarrier();
    let lx = li % 16u; let ly = li / 16u;
    let x = wg.x * 16u + lx; let y = wg.y * 16u + ly;
    if (x >= pp.w || y >= pp.h) { return; }
    var es = 0.0; var f = 0.0;
    if (dd[(ly + 2u) * T + lx + 2u] < 5.0 * PIN_HI) {
        var s1 = 0.0; var s2 = 0.0;
        for (var dy = 0u; dy < 5u; dy++) {
            for (var dx = 0u; dx < 5u; dx++) {
                let i = (ly + dy) * T + lx + dx;
                es += dd[i];
                let g = gg[i];
                s1 += g; s2 += g * g;
            }
        }
        es = es / 25.0;
        let sd = sqrt(max(s2 / 25.0 - (s1 / 25.0) * (s1 / 25.0), 0.0));
        f = clamp((PIN_HI - es) / (0.5 * PIN_HI), 0.0, 1.0) * clamp((sd - PIN_TEX) / PIN_TEX, 0.0, 1.0);
    }
    pin[y * pp.w + x] = pack2x16unorm(vec2<f32>(es * 16.0, f));
}
