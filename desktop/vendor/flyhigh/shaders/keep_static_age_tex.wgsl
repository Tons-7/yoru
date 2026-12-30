enable f16;
// Static protection, age pass on the fast path: keep_static_age.wgsl reading the two source textures
struct P { w: u32, h: u32, wp: u32, hp: u32, thr: f32, min_age: f32, use_mask: u32, _b: u32, fw: u32, fh: u32, scale: u32, _a: u32 };
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> outp: array<f16>;
@group(0) @binding(3) var<uniform> p: P;
// protection mask (option protection_mask): 1 = never interpolate, read as age 255; zeros when use_mask is 0
@group(0) @binding(4) var<storage, read> mask: array<f16>;
@group(0) @binding(5) var<storage, read_write> state: array<f16>;   // [2][hp][wp], then a lock per 8 x 8 tile
@group(0) @binding(6) var<storage, read> near: array<f16>;   // keep_static_near.wgsl
@group(0) @binding(7) var<storage, read> pix: array<f16>;   // keep_static_change_tex.wgsl, 1 = changed
@group(0) @binding(8) var<storage, read_write> own: array<f16>;   // per 8 x 8 tile, its largest age (age_tiles.wgsl)
@group(0) @binding(9) var lin: sampler;   // the half-resolution plane: a cell's mean is one bilinear sample
// bit x % 32 of word (y, x / 32): whether the age at (x, y) reaches min_age (static_mask_bits.wgsl)
@group(0) @binding(10) var<storage, read_write> old: array<u32>;

// state: [0] unchanged pairs + 256 x those with change around (up to VERIFIED, max 767, exact in f16), [1] the run
const R: i32 = 1;
const DIRS = array<vec2<i32>, 8>(vec2<i32>(1, 0), vec2<i32>(-1, 0), vec2<i32>(0, 1), vec2<i32>(0, -1),
                                 vec2<i32>(1, 1), vec2<i32>(-1, 1), vec2<i32>(1, -1), vec2<i32>(-1, -1));
const FAR = array<i32, 4>(4, 8, 16, 32);
const VERIFIED: f32 = 2.0;
// a flat 3 x 3 is no evidence of standing still (a panned flat fill); an overlay has an edge of its own
const FLAT: f32 = 0.03;
// the run goes out negated where unprotected: the still test only trusts several unchanged pairs
fn decide(o: u32, plane: u32, still: bool, moved: bool, same: bool) -> f16 {
    var raw = 0.0; var seen = 0.0; var run = 0.0;
    if (still) {
        let both = f32(state[o]);
        let before = floor(both / 256.0);
        raw = min(both - before * 256.0 + 1.0, 255.0);
        seen = min(before + select(0.0, 1.0, moved), VERIFIED);
    }
    if (same) { run = min(f32(state[plane + o]) + 1.0, 255.0); }
    state[o] = f16(raw + seen * 256.0);
    state[plane + o] = f16(run);
    return f16(select(-run, raw, seen >= VERIFIED));
}
// a screen-locked tile (a HUD): TILE_MIN pixels unchanged in this pair that stood while the picture moved for two pairs
// or more gain a step of lock, fewer lose LOCK_DROP; keep_static_lock.wgsl reads the locks
const TILE_MIN: u32 = 12u;
const LOCK_MAX: f32 = 7.0;
const LOCK_DROP: f32 = 2.0;
// per tile of the workgroup's four
var<workgroup> standing: array<atomic<u32>, 4>;
var<workgroup> amax: array<atomic<u32>, 4>;
// per row of the workgroup: one word of `old`
var<workgroup> row_old: array<atomic<u32>, 8>;
fn lock_tile(tile: u32, k: u32, planes: u32) {
    let at = planes * p.hp * p.wp + tile;
    let l = f32(state[at]);
    state[at] = f16(select(max(l - LOCK_DROP, 0.0), min(l + 1.0, LOCK_MAX), atomicLoad(&standing[k]) >= TILE_MIN));
}
// whether the 3 x 3 around t varies by FLAT or more in either frame; done at the first neighbour that does, which on
// the edges of an overlay is one of the first
// cell q of the plane in frame t: the pixel, or the mean of a 2 x 2 cell from the bilinear sample at its centre
fn cell(t: texture_2d<f32>, q: vec2<i32>) -> vec3<f32> {
    if (p.scale == 1u) { return textureLoad(t, q, 0).rgb; }
    let c = vec2<f32>(q * 2 + vec2<i32>(1)) / vec2<f32>(f32(p.fw), f32(p.fh));
    return textureSampleLevel(t, lin, c, 0.0).rgb;
}
fn textured(t: vec2<i32>, hi: vec2<i32>) -> bool {
    let ca = cell(tex_a, t);
    let cb = cell(tex_b, t);
    for (var k = 0; k < 9; k++) {
        let q = clamp(t + vec2<i32>(k % 3 - 1, k / 3 - 1), vec2<i32>(0), hi);
        let da = abs(cell(tex_a, q) - ca);
        let db = abs(cell(tex_b, q) - cb);
        if (max(max(da.r, max(da.g, da.b)), max(db.r, max(db.g, db.b))) >= FLAT) { return true; }
    }
    return false;
}
fn changed(t: vec2<i32>) -> bool {
    return f32(pix[u32(t.y) * p.w + u32(t.x)]) > 0.5;
}

// a workgroup is four 8 x 8 tiles side by side: its rows of 32 pixels read whole memory segments
@compute @workgroup_size(32, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>,
        @builtin(local_invocation_id) lid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li < 4u) {
        atomicStore(&standing[li], 0u);
        atomicStore(&amax[li], 0u);
    }
    if (li < 8u) { atomicStore(&row_old[li], 0u); }
    workgroupBarrier();
    if (gid.x < p.wp && gid.y < p.hp) { age(gid, lid); }
    workgroupBarrier();
    let tw = (p.wp + 7u) / 8u;
    let mw = (p.wp + 31u) / 32u;
    if (li < 8u && wid.y * 8u + li < p.hp && wid.x < mw) {
        old[(wid.y * 8u + li) * mw + wid.x] = atomicLoad(&row_old[li]);
    }
    if (li < 4u && wid.x * 4u + li < tw) {
        let tile = wid.y * tw + wid.x * 4u + li;
        lock_tile(tile, li, 2u);
        own[tile] = f16(f32(i32(atomicLoad(&amax[li]))) - 256.0);
    }
}

fn age(gid: vec3<u32>, lid: vec3<u32>) {
    let k = lid.x / 8u;
    let t = vec2<i32>(i32(min(gid.x, p.w - 1u)), i32(min(gid.y, p.h - 1u)));
    let hi = vec2<i32>(i32(p.w) - 1, i32(p.h) - 1);
    let o = gid.y * p.wp + gid.x;
    let same = !changed(t);
    var still = false;
    if (same) { still = textured(t, hi); }
    var moved = false;
    if (still && f32(near[u32(t.y / 8) * ((p.w + 7u) / 8u) + u32(t.x / 8)]) > 0.0) {
        for (var k = 0; k < 9 && !moved; k++) {
            moved = changed(clamp(t + vec2<i32>(k % 3 - 1, k / 3 - 1), vec2<i32>(0), hi));
        }
        for (var k = 0; k < 32 && !moved; k++) {
            moved = changed(clamp(t + DIRS[k / 4] * (FAR[k % 4] / i32(p.scale)), vec2<i32>(0), hi));
        }
    }
    let aged = decide(o, p.hp * p.wp, still, moved, same);
    let final_age = select(aged, f16(255.0), p.use_mask != 0u && f32(mask[o]) > 0.5);
    outp[o] = final_age;
    if (gid.x < p.w && f32(final_age) >= p.min_age) { atomicOr(&row_old[lid.y], 1u << lid.x); }
    // ages are whole numbers in [-255, 255]
    atomicMax(&amax[k], u32(i32(f32(final_age)) + 256));
    let both = f32(state[o]);
    let seen = floor(both / 256.0);
    if (both - seen * 256.0 >= 1.0 && seen >= 2.0) { atomicAdd(&standing[k], 1u); }
}
