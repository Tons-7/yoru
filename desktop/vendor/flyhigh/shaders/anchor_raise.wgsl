enable f16;
// FH_Anchor into static protection (fast render): where held contours are dense (anchor_spread.wgsl), and where
// anchor_hold.wgsl holds, ages are raised to the protecting one, near it where the density is about to hold (the
// render's two-pair ramp), so the render keeps the shape in place and no pixel beside it takes its sample from it
struct P { w: u32, h: u32, wp: u32, hp: u32, tw: u32, th: u32, scale: u32, min_age: f32, hold: u32, hw: u32, hh: u32, hwp: u32, hhp: u32, reach: u32, tile: f32, _b: u32 };
@group(0) @binding(0) var<storage, read> dense: array<f16>;   // [th][tw], `tile` x `tile` frame pixels each
@group(0) @binding(1) var<storage, read_write> ages: array<f16>;
@group(0) @binding(2) var<uniform> p: P;
// per 8 x 8 tile of the plane, its largest age or more
@group(0) @binding(3) var<storage, read_write> own: array<f16>;
@group(0) @binding(4) var<storage, read_write> old: array<atomic<u32>>;   // keep_static_age_tex.wgsl's bits
// anchor_hold.wgsl's held bits, [hhp][hwp / 32], of its cells of `hold` x `hold` positions, and those cells' luma
// (keep_static_change_tex.wgsl) for whether they are nearly unchanged; none without `hold`
@group(0) @binding(5) var<storage, read> held: array<u32>;
@group(0) @binding(6) var<storage, read> luma: array<u32>;
const QUIET: u32 = 0x8000u;

// the density from which a pixel starts to be held, and from which it is
const LO: f32 = 0.08;
const HI: f32 = 0.25;

// per tile of the workgroup's four
var<workgroup> raised: array<atomic<u32>, 4>;
// whether a held position is within reach of the workgroup's, and whether the density is above LO at any of them
var<workgroup> near: atomic<u32>;
var<workgroup> dense_here: atomic<u32>;
// the held words of the rows within reach of the workgroup (RW from its first), and those widened by `reach` cells
const RW: u32 = 4u;
var<workgroup> raw: array<u32, 96>;
var<workgroup> wide: array<u32, 96>;

fn at(x: i32, y: i32) -> f32 {
    return f32(dense[u32(clamp(y, 0, i32(p.th) - 1)) * p.tw + u32(clamp(x, 0, i32(p.tw) - 1))]);
}
// 2 where the cell of position (x, y) is held, 1 where it is nearly unchanged with a held cell within `reach` (the
// hold reaches into a glyph's inside), else 0; `y0` and `w0` are the window's first row and word
fn kept(x: u32, y: u32, y0: i32, w0: u32) -> u32 {
    let hx = x / p.hold; let hy = y / p.hold;
    let j = u32(i32(hy) - y0) * RW + hx / 32u - w0;
    if (((raw[j] >> (hx % 32u)) & 1u) != 0u) { return 2u; }
    if ((luma[hy * p.hwp + hx] & QUIET) == 0u) { return 0u; }
    var w = 0u;
    for (var dy = -i32(p.reach); dy <= i32(p.reach); dy++) { w |= wide[u32(i32(j) + dy * i32(RW))]; }
    return (w >> (hx % 32u)) & 1u;
}

// a workgroup is four 8 x 8 tiles side by side: its rows are whole words of `old`
@compute @workgroup_size(32, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>,
        @builtin(local_invocation_id) lid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li < 4u) { atomicStore(&raised[li], 0u); }
    if (li == 0u) { atomicStore(&near, 0u); atomicStore(&dense_here, 0u); }
    workgroupBarrier();
    // the tiles the positions' density is interpolated from
    let q0 = vec2<i32>(floor((vec2<f32>(wid.xy * vec2<u32>(32u, 8u)) + 0.5) * f32(p.scale) / p.tile - 0.5));
    let q1 = vec2<i32>(floor((vec2<f32>(wid.xy * vec2<u32>(32u, 8u) + vec2<u32>(31u, 7u)) + 0.5) * f32(p.scale)
        / p.tile - 0.5)) + 1;
    let nq = q1 - q0 + 1;
    let t = i32(li);
    if (t < nq.x * nq.y && at(q0.x + t % nq.x, q0.y + t / nq.x) > LO) { atomicStore(&dense_here, 1u); }
    let mw = (p.wp + 31u) / 32u;
    // the words of held cells within reach of the workgroup's positions
    let r = i32(p.reach);
    let y0 = i32(wid.y * 8u / max(p.hold, 1u)) - r;
    let n = i32((wid.y * 8u + 7u) / max(p.hold, 1u)) + r - y0 + 1;
    let w0 = max(i32(wid.x * 32u / max(p.hold, 1u)) - r, 0) / 32;
    let nw = min(i32((wid.x * 32u + 31u) / max(p.hold, 1u)) + r, i32(p.hw) - 1) / 32 - w0 + 1;
    if (p.hold != 0u) {
        for (var e = i32(li); e < n * nw; e += 256) {
            let yy = y0 + e / nw;
            var v = 0u;
            if (yy >= 0 && yy < i32(p.hh)) { v = held[u32(yy) * (p.hwp / 32u) + u32(w0 + e % nw)]; }
            raw[u32(e / nw) * RW + u32(e % nw)] = v;
            if (v != 0u) { atomicStore(&near, 1u); }
        }
        workgroupBarrier();
        if (atomicLoad(&near) != 0u) {
            for (var e = i32(li); e < n * nw; e += 256) {
                let j = u32(e / nw) * RW + u32(e % nw);
                let c = raw[j];
                var l = 0u; var rr = 0u;
                if (e % nw > 0) { l = raw[j - 1u]; }
                if (e % nw < nw - 1) { rr = raw[j + 1u]; }
                var v = c;
                for (var s = 1u; s <= p.reach; s++) {
                    v |= (c << s) | (l >> (32u - s)) | (c >> s) | (rr << (32u - s));
                }
                wide[j] = v;
            }
        }
    }
    workgroupBarrier();
    if (gid.x < p.w && gid.y < p.h && atomicLoad(&near) + atomicLoad(&dense_here) != 0u) {
        let q = (vec2<f32>(gid.xy) + 0.5) * f32(p.scale) / p.tile - 0.5;
        let i = vec2<i32>(floor(q)); let f = q - floor(q);
        let d = mix(mix(at(i.x, i.y), at(i.x + 1, i.y), f.x), mix(at(i.x, i.y + 1), at(i.x + 1, i.y + 1), f.x), f.y);
        let o = gid.y * p.wp + gid.x;
        var kp = 0u;
        if (atomicLoad(&near) != 0u) { kp = kept(gid.x, gid.y, y0, u32(w0)); }
        if (kp != 0u) {
            ages[o] = max(ages[o], f16(p.min_age));
            // the reach takes in still background beside the contours too, where what moves past keeps its samples
            if (kp == 2u) { atomicOr(&old[gid.y * mw + gid.x / 32u], 1u << (gid.x % 32u)); }
            atomicStore(&raised[lid.x / 8u], 1u);
        } else if (d > LO) {
            let k = smoothstep(LO, HI, d);
            ages[o] = max(ages[o], f16(p.min_age - 2.0 + 2.0 * k));
            if (k >= 1.0) { atomicOr(&old[gid.y * mw + gid.x / 32u], 1u << (gid.x % 32u)); }
            atomicStore(&raised[lid.x / 8u], 1u);
        }
    }
    workgroupBarrier();
    let tw = (p.wp + 7u) / 8u;
    if (li < 4u && wid.x * 4u + li < tw && atomicLoad(&raised[li]) != 0u) {
        let tile = wid.y * tw + wid.x * 4u + li;
        own[tile] = max(own[tile], f16(p.min_age));
    }
}
