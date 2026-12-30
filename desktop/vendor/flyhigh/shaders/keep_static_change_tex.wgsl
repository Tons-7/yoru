enable f16;
// Static protection on the fast path: keep_static_change.wgsl reading the two source textures, with each tile's share
// of changed pixels instead of whether any did; for FH_Anchor's hold (anchor_hold.wgsl), its cells' luma and change.
// Entry pinned, on the frame's own pixels, also makes FH_Pin's statistics as pin_stats.wgsl does, from the same reads.
struct P { w: u32, h: u32, wp: u32, hp: u32, thr: f32, min_age: f32, use_mask: u32, planes: u32, fw: u32, fh: u32, scale: u32, _a: u32, hold: u32, hwp: u32, _b: u32, _c: u32 };
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> outp: array<f16>;
@group(0) @binding(3) var<uniform> p: P;
@group(0) @binding(4) var<storage, read_write> pix: array<f16>;   // per pixel of the w x h plane
// per cell of `hold` x `hold` positions, [hp][hwp]: the luma (levels 0..255) of its mean in A and in B, 1/128 level a
// step, in bits 0..14 and 16..31, and in bit 15 whether no channel of the mean changed by more than QUIET; none
// without `hold`
@group(0) @binding(5) var<storage, read_write> luma: array<u32>;
@group(0) @binding(6) var samp: sampler;
@group(0) @binding(7) var<storage, read_write> pin: array<u32>;   // pin_stats.wgsl's

const QUIET: f32 = 8.5 / 255.0;
const LUMA: vec3<f32> = vec3<f32>(76.245, 149.685, 29.07);
const PIN_HI: f32 = 0.02;
const PIN_TEX: f32 = 0.02;

var<workgroup> changed: atomic<u32>;
// entry pinned: a workgroup is four tiles, and pin_stats.wgsl's staging of its pixels and the two around them
var<workgroup> counts: array<atomic<u32>, 4>;
var<workgroup> dd: array<f32, 400>;
var<workgroup> gg: array<f32, 400>;

// whether plane position q changed; its pixel of `pix`, and the luma of the hold cell it starts
fn position(q: vec2<u32>) -> bool {
    var c = false;
    // a cell of the half-resolution plane changed where any of its source pixels did
    for (var k = 0u; k < p.scale * p.scale; k++) {
        let t = vec2<i32>(i32(min(q.x * p.scale + k % p.scale, p.fw - 1u)), i32(min(q.y * p.scale + k / p.scale, p.fh - 1u)));
        let d = abs(textureLoad(tex_a, t, 0).rgb - textureLoad(tex_b, t, 0).rgb);
        c = c || max(d.r, max(d.g, d.b)) >= p.thr;
    }
    pix[q.y * p.w + q.x] = f16(select(0.0, 1.0, c));
    if (p.hold != 0u && q.x % p.hold == 0u && q.y % p.hold == 0u) {
        let n = p.hold * p.scale;
        var a = vec3<f32>(0.0); var b = vec3<f32>(0.0);
        if (n % 2u == 0u) {
            // a bilinear sample between 2 x 2 pixels is their mean
            let size = vec2<f32>(f32(p.fw), f32(p.fh));
            for (var k = 0u; k < n * n / 4u; k++) {
                let s = vec2<f32>(q * p.scale + 2u * vec2<u32>(k % (n / 2u), k / (n / 2u)) + 1u) / size;
                a += textureSampleLevel(tex_a, samp, s, 0.0).rgb; b += textureSampleLevel(tex_b, samp, s, 0.0).rgb;
            }
            a /= f32(n * n / 4u); b /= f32(n * n / 4u);
        } else {
            for (var k = 0u; k < n * n; k++) {
                let t = vec2<i32>(min(q * p.scale + vec2<u32>(k % n, k / n), vec2<u32>(p.fw - 1u, p.fh - 1u)));
                a += textureLoad(tex_a, t, 0).rgb; b += textureLoad(tex_b, t, 0).rgb;
            }
            a /= f32(n * n); b /= f32(n * n);
        }
        let d = abs(a - b);
        let quiet = select(0u, 0x8000u, max(d.r, max(d.g, d.b)) <= QUIET);
        luma[q.y / p.hold * p.hwp + q.x / p.hold] =
            u32(round(128.0 * dot(a, LUMA))) | quiet | (u32(round(128.0 * dot(b, LUMA))) << 16u);
    }
    return c;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>,
        @builtin(local_invocation_index) li: u32) {
    if (li == 0u) { atomicStore(&changed, 0u); }
    workgroupBarrier();
    if (gid.x < p.w && gid.y < p.h && position(gid.xy)) { atomicAdd(&changed, 1u); }
    workgroupBarrier();
    if (li == 0u) { outp[wid.y * ((p.w + 7u) / 8u) + wid.x] = f16(f32(atomicLoad(&changed)) / 64.0); }
}

@compute @workgroup_size(16, 16, 1)
fn pinned(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>,
          @builtin(local_invocation_id) lid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li < 4u) { atomicStore(&counts[li], 0u); }
    let o = vec2<i32>(wid.xy * 16u) - vec2<i32>(2);
    let hi = vec2<i32>(i32(p.fw) - 1, i32(p.fh) - 1);
    for (var i = li; i < 400u; i += 256u) {
        let q = clamp(o + vec2<i32>(i32(i % 20u), i32(i / 20u)), vec2<i32>(0), hi);
        let qa = textureLoad(tex_a, q, 0).rgb; let qb = textureLoad(tex_b, q, 0).rgb;
        dd[i] = dot(abs(qa - qb), vec3<f32>(1.0 / 3.0));
        gg[i] = dot(qa + qb, vec3<f32>(1.0 / 6.0));
    }
    workgroupBarrier();
    if (gid.x < p.w && gid.y < p.h) {
        if (position(gid.xy)) { atomicAdd(&counts[lid.y / 8u * 2u + lid.x / 8u], 1u); }
        var es = 0.0; var f = 0.0;
        if (dd[(lid.y + 2u) * 20u + lid.x + 2u] < 5.0 * PIN_HI) {
            var s1 = 0.0; var s2 = 0.0;
            for (var dy = 0u; dy < 5u; dy++) {
                for (var dx = 0u; dx < 5u; dx++) {
                    let i = (lid.y + dy) * 20u + lid.x + dx;
                    es += dd[i];
                    let g = gg[i];
                    s1 += g; s2 += g * g;
                }
            }
            es = es / 25.0;
            let sd = sqrt(max(s2 / 25.0 - (s1 / 25.0) * (s1 / 25.0), 0.0));
            f = clamp((PIN_HI - es) / (0.5 * PIN_HI), 0.0, 1.0) * clamp((sd - PIN_TEX) / PIN_TEX, 0.0, 1.0);
        }
        pin[gid.y * p.fw + gid.x] = pack2x16unorm(vec2<f32>(es * 16.0, f));
    }
    workgroupBarrier();
    let tw = (p.w + 7u) / 8u;
    let t = wid.xy * 2u + vec2<u32>(li % 2u, li / 2u);
    if (li < 4u && t.x < tw && t.y < (p.h + 7u) / 8u) {
        outp[t.y * tw + t.x] = f16(f32(atomicLoad(&counts[li])) / 64.0);
    }
}
